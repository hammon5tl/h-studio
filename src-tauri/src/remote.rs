//! Authenticated LAN and loopback SSH inference gateways.
use crate::CoreState;
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, State},
    http::{header, Method, Request, Response, StatusCode},
    routing::any,
    Router,
};
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, net::{IpAddr, SocketAddr}, path::{Path, PathBuf}, sync::OnceLock, time::Duration};
use tokio::sync::Mutex;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanStatus {
    pub running: bool,
    pub error: Option<String>,
    pub url: Option<String>,
    pub configured: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub preferred_address: Option<String>,
}
#[derive(Clone)]
struct Gateway {
    scope: Option<crate::api_keys::ApiKeyScope>,
    backend: String,
    data_dir: PathBuf,
    client: reqwest::Client,
}
struct Running {
    signature: String,
    handle: axum_server::Handle<SocketAddr>,
    task: tokio::task::JoinHandle<()>,
    url: Option<String>,
    #[cfg(test)]
    bind_address: String,
}
static SSH_GATEWAY: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
static LAN_GATEWAY: OnceLock<Mutex<Option<Running>>> = OnceLock::new();
static LAN_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
fn lan_gateway() -> &'static Mutex<Option<Running>> {
    LAN_GATEWAY.get_or_init(|| Mutex::new(None))
}
// Fixtures share gateway slots; settings tests serialize their network changes.
#[cfg(test)]
pub(crate) static TEST_GATEWAY_LOCK: Mutex<()> = Mutex::const_new(());
pub(crate) fn secure_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn private_peer(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|v| private_peer(IpAddr::V4(v)))
            .unwrap_or_else(|| {
                ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
            }),
    }
}
/// LAN HTTP stays on non-public addresses, including IPv6 ULA. A wildcard
/// setting means automatic interface selection, never an all-interface bind.
pub(crate) fn lan_bind_address_allowed(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_unspecified() || ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map(|v| lan_bind_address_allowed(IpAddr::V4(v)))
            .unwrap_or_else(|| ip.is_unspecified() || ip.is_loopback() || ip.is_unique_local() && !tailscale_v6(ip)),
    }
}
fn tailscale_v6(address: std::net::Ipv6Addr) -> bool {
    address.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]
}
fn advertised_lan_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local() && !tailscale_v6(ip),
    }
}
pub(crate) fn parse_lan_address(value: &str) -> Result<IpAddr, String> {
    let value = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(value);
    value.parse::<IpAddr>().ok().filter(|ip| lan_bind_address_allowed(*ip))
        .map(|ip| match ip { IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip), _ => ip })
        .ok_or_else(|| "LAN HTTP requires a private IPv4 or unique-local IPv6 address".into())
}
fn network_addresses() -> Vec<String> {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut addresses: Vec<_> = networks
        .values()
        .flat_map(|network| network.ip_networks())
        .map(|network| network.addr)
        .filter(|address| !address.is_loopback() && discovered_address(*address))
        .map(|address| address.to_string())
        .collect();
    addresses.sort();
    addresses.dedup();
    addresses
}
fn discovered_address(address: IpAddr) -> bool {
    private_peer(address)
        || matches!(address, IpAddr::V4(ip) if ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
}

pub(crate) fn route_address() -> Option<IpAddr> {
    // UDP connect asks the OS to select a local route and address. No datagram,
    // DNS query or application data is sent to this numeric route target.
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    socket.local_addr().ok().map(|address| address.ip())
}

pub(crate) fn preferred_network_address(
    addresses: &[String],
    route: Option<IpAddr>,
) -> Option<String> {
    let mut candidates = addresses.iter().filter_map(|value| value.parse::<IpAddr>().ok())
        .filter(|address| advertised_lan_address(*address)).collect::<Vec<_>>();
    candidates.sort_by_key(|ip| (ip.is_ipv6(), *ip));
    candidates.dedup();
    route.filter(|ip| candidates.contains(ip))
        .or_else(|| candidates.first().copied()).map(|ip| ip.to_string())
}
/// LAN HTTP serves inference on a private interface with the same API key.
pub async fn lan_status(state: &CoreState) -> LanStatus {
    let (addresses, preferred_address) = tokio::task::spawn_blocking(|| {
        // Public IPv6, link-local addresses without scope, and overlay endpoints
        // are not LAN HTTP advertisements. Anywhere remains a separate route.
        let addresses = network_addresses().into_iter().filter(|address| {
            address.parse::<IpAddr>().is_ok_and(advertised_lan_address)
        }).collect::<Vec<_>>();
        let preferred = preferred_network_address(&addresses, route_address());
        (addresses, preferred)
    })
    .await
    .unwrap_or_default();
    let current = lan_gateway().lock().await;
    let live = current.as_ref().filter(|r| !r.task.is_finished());
    LanStatus {
        running: live.is_some(),
        error: LAN_ERROR.lock().ok().and_then(|error| error.clone()),
        url: live.and_then(|r| r.url.clone()),
        configured: state
            .settings_snapshot()
            .map(|s| s.lan_access.enabled)
            .unwrap_or(false),
        addresses,
        preferred_address,
    }
}
pub async fn sync(state: &CoreState) -> Result<(), String> {
    let lan = sync_lan(state).await;
    if let Ok(mut error) = LAN_ERROR.lock() { *error = lan.as_ref().err().cloned(); }
    let ssh = sync_http(state, true).await;
    lan?;
    ssh
}
async fn lan_proxy(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    state: State<Gateway>,
    request: Request<Body>,
) -> Response<Body> {
    if !private_peer(peer.ip()) {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"LAN clients only"}}"#,
        );
    }
    proxy(state, request).await
}
async fn sync_lan(state: &CoreState) -> Result<(), String> {
    sync_http(state, false).await
}
async fn ssh_proxy(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    state: State<Gateway>,
    request: Request<Body>,
) -> Response<Body> {
    if !peer.ip().is_loopback() {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"SSH tunnel clients only"}}"#,
        );
    }
    proxy(state, request).await
}
async fn sync_http(state: &CoreState, ssh: bool) -> Result<(), String> {
    let settings = state.settings_snapshot()?;
    let endpoint = state.endpoint().ok();
    let addresses = if ssh { Vec::new() } else {
        tokio::task::spawn_blocking(network_addresses).await.unwrap_or_default()
    };
    if !ssh
        && settings.lan_access.enabled
        && endpoint.is_some()
        && !settings.lan_access.advertised_host.is_empty()
        && !addresses.iter().any(|address| address.parse::<IpAddr>().ok()
            == parse_lan_address(&settings.lan_access.advertised_host).ok())
    {
        return Err("The LAN address must belong to this computer".into());
    }
    let bind = if ssh {
        "127.0.0.1".to_string()
    } else if !settings.lan_access.advertised_host.is_empty() {
        settings.lan_access.advertised_host.clone()
    } else if matches!(settings.lan_access.bind_address.as_str(), "0.0.0.0" | "::") {
        let candidates = addresses.iter().filter(|address| settings.lan_access.bind_address != "::" || address.contains(':')).cloned().collect::<Vec<_>>();
        preferred_network_address(&candidates, route_address()).unwrap_or_default()
    } else {
        settings.lan_access.bind_address.clone()
    };
    let enabled = if ssh {
        settings.ssh_access.enabled
    } else {
        settings.lan_access.enabled
    };
    let port = if ssh {
        settings.ssh_access.port
    } else {
        settings.lan_access.port
    };
    let signature = serde_json::to_string(&(enabled, port, &endpoint, &bind, &state.data_dir))
        .map_err(|e| e.to_string())?;
    let desired = enabled && endpoint.is_some();
    let mut current = if ssh {
        SSH_GATEWAY.get_or_init(|| Mutex::new(None)).lock().await
    } else {
        lan_gateway().lock().await
    };
    if desired
        && current
            .as_ref()
            .is_some_and(|r| r.signature == signature && !r.task.is_finished())
    {
        return Ok(());
    }
    if let Some(previous) = current.take() {
        previous.handle.shutdown();
        let mut task = previous.task;
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
    }
    if !desired {
        return Ok(());
    }
    let ip = parse_lan_address(&bind)?;
    if ip.is_unspecified() {
        return Err("No private LAN interface is available".into());
    }
    let address = SocketAddr::new(ip, port);
    let listener = crate::model_api::bind_owned_listener(address).map_err(|e| {
        format!(
            "Cannot bind {} inference endpoint: {e}",
            if ssh { "SSH" } else { "LAN" }
        )
    })?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let app = Router::new()
        .fallback(if ssh { any(ssh_proxy) } else { any(lan_proxy) })
        .with_state(Gateway {
            scope: if ssh { None } else { Some(crate::api_keys::ApiKeyScope::Lan) },
            data_dir: state.data_dir.clone(),
            backend: endpoint.unwrap(),
            client: reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(5))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
        });
    let handle = axum_server::Handle::new();
    let server_handle = handle.clone();
    let server = axum_server::from_tcp(listener).map_err(|e| e.to_string())?;
    let task = tokio::spawn(async move {
        if let Err(error) = server
            .handle(server_handle)
            .serve(app.into_make_service_with_connect_info::<SocketAddr>())
            .await
        {
            if !ssh {
                if let Ok(mut stored) = LAN_ERROR.lock() {
                    *stored = Some(error.to_string());
                }
            }
        }
    });
    *current = Some(Running {
        signature,
        handle,
        task,
        url: Some(format!("http://{address}")),
        #[cfg(test)]
        bind_address: bind,
    });
    Ok(())
}

fn response(status: StatusCode, text: &'static str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(text))
        .unwrap()
}
fn allowed(method: &Method, path: &str) -> bool {
    (method == Method::GET && path == "/v1/models")
        || (method == Method::POST
            && [
                "/v1/chat/completions",
                crate::image_api::GENERATIONS_PATH,
                "/v1/chat/completions/input_tokens",
                "/v1/completions",
                "/v1/embeddings",
                "/v1/rerank",
            ]
            .contains(&path))
}
async fn proxy(State(state): State<Gateway>, request: Request<Body>) -> Response<Body> {
    // No browser origins are granted access to administration or inference.
    // Native harnesses use direct HTTP requests and do not send Origin.
    if request.headers().contains_key(header::ORIGIN) {
        return response(
            StatusCode::FORBIDDEN,
            r#"{"error":{"message":"Browser origins are not allowed","type":"access_denied"}}"#,
        );
    }
    // Only the loopback-only SSH handler uses this unauthenticated inference
    // gateway. SSH authenticates the OS account; LAN retains its API keys.
    if let Some(scope) = state.scope {
        let supplied = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        let supplied_owned = supplied.to_string();
        let data = state.data_dir.clone();
        let registered = tokio::task::spawn_blocking(move || {
            crate::api_keys::accepts(&data, &supplied_owned, scope)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(false);
        if !registered {
            return response(
                StatusCode::UNAUTHORIZED,
                r#"{"error":{"message":"Valid Bearer API key required","type":"authentication_error"}}"#,
            );
        }
    }
    if !allowed(request.method(), request.uri().path()) {
        return response(
            StatusCode::NOT_FOUND,
            r#"{"error":{"message":"Inference route not available","type":"not_found"}}"#,
        );
    }
    let target = format!(
        "{}{}",
        state.backend,
        request
            .uri()
            .path_and_query()
            .map(|p| p.as_str())
            .unwrap_or("/")
    );
    let method = request.method().clone();
    let content_type = request.headers().get(header::CONTENT_TYPE).cloned();
    let body = match tokio::time::timeout(
        Duration::from_secs(30),
        to_bytes(request.into_body(), 16 * 1024 * 1024),
    )
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            return response(
                StatusCode::PAYLOAD_TOO_LARGE,
                r#"{"error":{"message":"Request exceeds 16 MiB","type":"invalid_request_error"}}"#,
            )
        }
        Err(_) => {
            return response(
                StatusCode::REQUEST_TIMEOUT,
                r#"{"error":{"message":"Request body timed out","type":"invalid_request_error"}}"#,
            )
        }
    };
    let mut upstream = state.client.request(method, target).body(body);
    if let Some(value) = content_type {
        upstream = upstream.header(header::CONTENT_TYPE, value);
    }
    match upstream.send().await {
        Ok(upstream) => {
            let mut output = Response::builder()
                .status(upstream.status())
                .header(header::CACHE_CONTROL, "no-store");
            if let Some(value) = upstream.headers().get(header::CONTENT_TYPE) {
                output = output.header(header::CONTENT_TYPE, value);
            }
            output
                .body(Body::from_stream(upstream.bytes_stream()))
                .unwrap()
        }
        Err(_) => response(
            StatusCode::BAD_GATEWAY,
            r#"{"error":{"message":"Local runner unavailable","type":"server_error"}}"#,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    #[test]
    fn inference_allowlist_excludes_administration_and_encoded_routes() {
        assert!(allowed(&Method::POST, "/v1/chat/completions"));
        assert!(allowed(&Method::POST, crate::image_api::GENERATIONS_PATH));
        assert!(!allowed(&Method::GET, crate::image_api::GENERATIONS_PATH));
        for path in [
            "/models/load",
            "/models/unload",
            "/props",
            "/slots",
            "/metrics",
            "/v1/../models/load",
            "/v1/%2e%2e/models/load",
        ] {
            assert!(!allowed(&Method::POST, path));
        }
        for address in [
            "127.0.0.1",
            "192.168.1.2",
            "10.0.0.2",
            "172.16.1.2",
            "::1",
            "fd00::1",
            "::ffff:192.168.1.2",
        ] {
            assert!(private_peer(address.parse().unwrap()), "{address}");
        }
        for address in ["8.8.8.8", "172.32.0.1", "192.0.2.1", "2606:4700::1111"] {
            assert!(!private_peer(address.parse().unwrap()), "{address}");
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn image_profile_generates_in_chat_and_through_the_authenticated_gateway() {
        let _network = TEST_GATEWAY_LOCK.lock().await;
        use base64::{engine::general_purpose::STANDARD, Engine};
        use serde_json::{json, Value};

        let root = std::env::temp_dir().join(format!("hstudio-image-route-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let resources = root.join("resources");
        let (fixture, hash) = crate::image_generation::fake_engine(
            &resources,
            concat!(
                "#!/bin/sh\nset -eu\n",
                "while [ \"$#\" -gt 0 ]; do case \"$1\" in ",
                "'--width') width=$2;; '--height') height=$2;; '--output') out=$2; break;; esac; shift; done\n",
                "test \"$width:$height\" = '384:256'\n",
                "case $(cat prompt.txt) in 'cancel') echo $$ > \"$(dirname \"$0\")/cancel.pid\"; exec /bin/sleep 30;; esac\n",
                "cp \"$(dirname \"$0\")/fixture.png\" \"$out\"\n"
            ),
        );
        let pid_path = resources.join("image-runtime")
            .join(if cfg!(target_os = "macos") { "metal" } else { "cpu" }).join("cancel.pid");
        image::RgbImage::new(384, 256).save(pid_path.with_file_name("fixture.png")).unwrap();
        async fn wait_image_child(path: &std::path::Path) -> i32 {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Ok(pid) = std::fs::read_to_string(path) {
                        if let Ok(pid) = pid.trim().parse::<i32>() { break pid; }
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            }).await.unwrap()
        }
        let folder = root.join("models");
        let id = crate::downloads::images::test_image_install(&folder, &fixture.weights).await;
        let mut state = CoreState::new(root.join("data"), resources).unwrap();
        state.image_runtime_test_hash = Some(hash);
        let mut settings = state.settings_snapshot().unwrap();
        settings.api_port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        settings.model_directories = vec![folder.to_string_lossy().into_owned()];
        settings.download_directory = folder.to_string_lossy().into_owned();
        settings.memory_protection_mode = crate::settings::MemoryProtectionMode::Off;
        settings.runner_before_login = true;
        settings.image_profiles.push(crate::settings::ImageProfile {
            id: "image-id".into(),
            is_default: false,
            api_alias: "test-image".into(),
            name: "Test image profile".into(),
            image_model_id: id,
            enabled: true,
            image_size: None,
        });
        state.persist_settings(settings).unwrap();

        // Both hChat and client requests require the same running provider.
        let manager = std::sync::Arc::new(crate::agent::AgentManager::new(&state.data_dir).unwrap());
        let selection = "image-profile:test-image";
        let chat = manager.create(String::new(), selection.into()).unwrap();
        let mut config = chat.config;
        config.image_size = Some(crate::image_tasks::ImageSize { width: 384, height: 256 });
        manager.configure(&chat.id, selection.into(), config).unwrap();
        let error = crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "Coast at dawn".into(), None, None).await.unwrap_err();
        assert!(error.contains("Start the provider"), "{error}");
        assert!(!state.image_active.load(std::sync::atomic::Ordering::Acquire));
        state.start_runner().unwrap();
        crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "Coast at dawn".into(), None, None).await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let session = manager.get(&chat.id).unwrap();
                if session.status != "running" { break session; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        assert_eq!(result.status, "idle", "{:?}", result.last_error);
        assert_eq!(result.messages.last().unwrap().attachments[0].mime_type, "image/png");
        assert!(state.is_runner_running());

        // No text profiles or llama.cpp are needed to run the public image
        // API. Exercise the same LAN authentication and path forwarding.
        let key = crate::api_keys::issue(&state.data_dir, crate::api_keys::ApiKeyScope::Lan, "fixture".into(), None).unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let gateway = Gateway {
            scope: Some(crate::api_keys::ApiKeyScope::Lan),
            data_dir: state.data_dir.clone(),
            backend: state.endpoint().unwrap(),
            client: client.clone(),
        };
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().fallback(any(proxy)).with_state(gateway)).await.unwrap();
        });
        let models = client.get(format!("{endpoint}/v1/models")).bearer_auth(&key.secret)
            .send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(models["data"][0]["id"], "test-image");
        assert_eq!(models["data"][0]["architecture"]["output_modalities"], json!(["image"]));

        let url = format!("{endpoint}{}", crate::image_api::GENERATIONS_PATH);
        let request = json!({"model":"test-image","prompt":"Coast at dawn","size":"384x256"});
        assert_eq!(client.post(&url).json(&request).send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
        let output = client.post(&url).bearer_auth(&key.secret).json(&request)
            .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        let png = STANDARD.decode(output["data"][0]["b64_json"].as_str().unwrap()).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (384, 256));

        let cancel_request = client.post(&url).bearer_auth(&key.secret)
            .json(&json!({"model":"test-image","prompt":"cancel","size":"384x256"}));
        let pending = tokio::spawn(cancel_request.send());
        tokio::time::timeout(Duration::from_secs(3), async {
            while !state.image_active.load(std::sync::atomic::Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        let pid = wait_image_child(&pid_path).await;
        pending.abort();
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.image_active.load(std::sync::atomic::Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        std::fs::remove_file(&pid_path).unwrap();

        // Stop cancels a desktop/shared-chat image just as it cancels an API
        // image, waits for its child and admission, and permits a clean restart.
        crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "cancel".into(), None, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.image_jobs.snapshot().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        let pid = wait_image_child(&pid_path).await;
        let info = state.image_jobs.snapshot().unwrap();
        assert_eq!((info.profile_alias.as_str(), info.width, info.height), ("test-image", 384, 256));
        assert_eq!(crate::provider_control::models(&state).await.unwrap()["imageJob"]["profileAlias"], "test-image");
        let mut hidden_during_generation=state.settings_snapshot().unwrap();
        hidden_during_generation.image_profiles[0].enabled=false;
        hidden_during_generation.image_profiles[0].name="Image renamed while working".into();
        state.persist_settings(hidden_during_generation).unwrap();
        assert!(state.image_active.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(unsafe {libc::kill(pid,0)},0,"visibility/name changes must not stop the current private image job");
        assert_eq!(state.image_jobs.snapshot().unwrap().profile_alias,"test-image");
        let mut identity_change=state.settings_snapshot().unwrap();identity_change.image_profiles[0].api_alias="other-image-alias".into();
        assert!(state.persist_settings(identity_change).is_err(),"generic image identity changes retain their generation guard");
        assert_eq!(state.settings_snapshot().unwrap().image_profiles[0].api_alias,"test-image");
        assert_eq!(unsafe {libc::kill(pid,0)},0);
        assert_eq!(client.post(&url).bearer_auth(&key.secret).json(&request).send().await.unwrap().status(),StatusCode::NOT_FOUND,
            "new public image requests are denied immediately while the existing private job continues");
        let mut visible_again=state.settings_snapshot().unwrap();visible_again.image_profiles[0].enabled=true;
        state.persist_settings(visible_again).unwrap();
        assert!(state.image_active.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(unsafe {libc::kill(pid,0)},0);
        let control = crate::service::TestControlState::new(state.clone(), true);
        let command = |method: &str| crate::service::TestControlRequest {
            version: crate::service::TEST_IPC_VERSION, method: method.into(), params: json!({}),
        };
        tokio::time::timeout(Duration::from_secs(5), crate::service::test_dispatch(control.clone(), command("stop_runner"))).await.unwrap().unwrap();
        assert!(!control.desired.load(std::sync::atomic::Ordering::Acquire));
        assert!(!state.is_runner_running());
        assert!(!state.image_active.load(std::sync::atomic::Ordering::Acquire));
        assert!(state.image_jobs.snapshot().is_none());
        assert!(unsafe {libc::kill(pid, 0)} != 0, "Stop returned before the image child exited");
        std::fs::remove_file(&pid_path).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while manager.get(&chat.id).unwrap().status == "running" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        assert_eq!(manager.get(&chat.id).unwrap().status, "cancelled");
        crate::service::test_dispatch(control.clone(), command("start_runner")).await.unwrap();
        let output = client.post(&url).bearer_auth(&key.secret).json(&request)
            .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
        assert!(output["data"][0]["b64_json"].as_str().is_some());

        let pending = tokio::spawn(client.post(&url).bearer_auth(&key.secret)
            .json(&json!({"model":"test-image","prompt":"cancel","size":"384x256"})).send());
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.image_jobs.snapshot().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        let pid = wait_image_child(&pid_path).await;
        tokio::time::timeout(Duration::from_secs(5), crate::service::test_dispatch(control.clone(), command("stop_runner"))).await.unwrap().unwrap();
        assert!(unsafe {libc::kill(pid, 0)} != 0, "API image child survived provider Stop");
        std::fs::remove_file(&pid_path).unwrap();
        assert!(!state.image_active.load(std::sync::atomic::Ordering::Acquire));
        let response = tokio::time::timeout(Duration::from_secs(3), pending).await.unwrap().unwrap();
        assert!(response.is_err() || !response.unwrap().status().is_success());
        crate::service::test_dispatch(control, command("start_runner")).await.unwrap();

        // A native provider exit also cancels an image without any frontend
        // polling or an explicit CoreState Stop request.
        crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "cancel".into(), None, None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while state.image_jobs.snapshot().is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        let pid = wait_image_child(&pid_path).await;
        let failed = state.clone();
        tokio::task::spawn_blocking(move || failed.runner.lock().unwrap().stop()).await.unwrap().unwrap();
        tokio::time::timeout(Duration::from_secs(4), async {
            while state.image_active.load(std::sync::atomic::Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        assert!(state.image_jobs.snapshot().is_none());
        assert!(unsafe {libc::kill(pid, 0)} != 0, "Image child survived native provider exit");
        state.start_runner().unwrap();

        let mut settings = state.settings_snapshot().unwrap();
        settings.image_profiles[0].enabled = false;
        state.persist_settings(settings).unwrap();
        assert_eq!(client.post(&url).bearer_auth(&key.secret).json(&request).send().await.unwrap().status(), StatusCode::NOT_FOUND);
        let owner_endpoint = state.endpoint().unwrap();
        let mut private_headers = state.runner.lock().unwrap().model_control().unwrap().0.internal_headers();
        private_headers.insert(crate::model_api::PRIVATE_PROFILE_HEADER, "image-id".parse().unwrap());
        let public_models: Value = client.get(format!("{owner_endpoint}/v1/models")).send().await.unwrap().json().await.unwrap();
        assert!(public_models["data"].as_array().unwrap().is_empty());
        let private_models: Value = client.get(format!("{owner_endpoint}/v1/models")).headers(private_headers.clone())
            .send().await.unwrap().json().await.unwrap();
        assert_eq!(private_models["data"][0]["id"], "test-image");
        // Even a valid owner credential supplied to LAN is stripped by the
        // public proxy, rather than granting access to a hidden image model.
        assert_eq!(client.post(&url).bearer_auth(&key.secret).headers(private_headers.clone()).json(&request)
            .send().await.unwrap().status(), StatusCode::NOT_FOUND);
        let remote_models: Value = client.get(format!("{endpoint}/v1/models")).bearer_auth(&key.secret).headers(private_headers.clone())
            .send().await.unwrap().json().await.unwrap();
        assert!(remote_models["data"].as_array().unwrap().is_empty());
        let private_output: Value = client.post(format!("{owner_endpoint}{}", crate::image_api::GENERATIONS_PATH))
            .headers(private_headers.clone()).json(&request).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert!(private_output["data"][0]["b64_json"].as_str().is_some());
        let upload = serde_json::from_value(json!({"fileName":"reference.png","dataBase64":STANDARD.encode(&png)})).unwrap();
        crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "Edit this coast".into(), Some(vec![upload]), None).await.unwrap();
        let edited = tokio::time::timeout(Duration::from_secs(5), async {
            loop { let session = manager.get(&chat.id).unwrap(); if session.status != "running" { break session; }
                tokio::time::sleep(Duration::from_millis(20)).await; }
        }).await.unwrap();
        assert_eq!(edited.status, "idle", "hidden local image editing failed: {:?}", edited.last_error);
        assert_eq!(edited.messages.last().unwrap().attachments[0].mime_type, "image/png");
        assert_eq!(edited.profile_id.as_deref(), Some("image-id"));

        let mut renamed = state.settings_snapshot().unwrap();
        renamed.image_profiles[0].api_alias = "renamed-image".into();
        let mut replacement = renamed.image_profiles[0].clone();
        replacement.id = "replacement-image-id".into(); replacement.is_default = false; replacement.api_alias = "test-image".into();
        renamed.image_profiles.push(replacement);
        state.persist_settings(renamed).unwrap();
        assert_eq!(client.post(format!("{owner_endpoint}{}", crate::image_api::GENERATIONS_PATH))
            .headers(private_headers).json(&request).send().await.unwrap().status(), StatusCode::NOT_FOUND,
            "a stale image alias must not select a replacement configuration");
        crate::agent_commands::send_from_client(None, &state, &manager, chat.id.clone(), "After rename".into(), None, None).await.unwrap();
        let renamed_chat = tokio::time::timeout(Duration::from_secs(5), async {
            loop { let session = manager.get(&chat.id).unwrap(); if session.status != "running" { break session; }
                tokio::time::sleep(Duration::from_millis(20)).await; }
        }).await.unwrap();
        assert_eq!(renamed_chat.status, "idle", "{:?}", renamed_chat.last_error);
        assert_eq!(renamed_chat.profile_id.as_deref(), Some("image-id"));
        assert_eq!(renamed_chat.profile_alias, "image-profile:renamed-image");
        server.abort();
        state.stop_runner().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn remote_tunnel_is_loopback_only_without_api_keys_and_switchable() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!("h-studio-ssh-live-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().fallback(any(|request: Request<Body>| async move {
                    assert!(!request.headers().contains_key(header::AUTHORIZATION));
                    if request.uri().path() == "/v1/chat/completions" {
                        let stream = futures_util::stream::once(async {
                            Ok::<_, std::convert::Infallible>("data: first\n\n")
                        }).chain(futures_util::stream::pending());
                        return Response::new(Body::from_stream(stream));
                    }
                    Response::new(Body::from(r#"{"data":[]}"#))
                })),
            )
            .await
            .unwrap();
        });
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "remote::tests::owned_gateway_probe_child",
                "--nocapture",
            ])
            .env("H_STUDIO_REMOTE_PROBE_CHILD", "owned-gateway-probe")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        {
            let mut runner = state.runner.lock().unwrap();
            runner.child = Some(command.spawn().unwrap());
            runner.endpoint = Some(format!("http://{backend}"));
        }
        state.settings.lock().unwrap().ssh_access.port = port;
        sync_http(&state, true).await.unwrap();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = true;
        sync_http(&state, true).await.unwrap();
        assert_eq!(
            SSH_GATEWAY
                .get()
                .unwrap()
                .lock()
                .await
                .as_ref()
                .unwrap()
                .bind_address,
            "127.0.0.1"
        );
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}");
        // A normal OpenAI-compatible client may omit Authorization or send
        // a dummy key. Neither is forwarded to the private inference engine.
        for key in [None, Some("local")] {
            let mut request = client.get(format!("{url}/v1/models"));
            if let Some(key) = key { request = request.bearer_auth(key); }
            assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
        }
        assert_eq!(client.post(format!("{url}/admin")).send().await.unwrap().status(), StatusCode::NOT_FOUND);
        assert_eq!(client.get(format!("{url}/v1/models")).header("Origin", "http://example.com").send().await.unwrap().status(), StatusCode::FORBIDDEN);
        let mut stream = client.post(format!("{url}/v1/chat/completions"))
            .send().await.unwrap().bytes_stream();
        assert!(stream.next().await.unwrap().is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = false;
        sync_http(&state, true).await.unwrap();
        let stopped = tokio::time::timeout(Duration::from_secs(2), stream.next()).await.unwrap();
        assert!(stopped.is_none() || stopped.unwrap().is_err());
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        state.settings.lock().unwrap().ssh_access.enabled = true;
        sync_http(&state, true).await.unwrap();
        state.stop_runner().unwrap();
        sync_http(&state, true).await.unwrap();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        backend_task.abort();
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn lan_http_authenticates_streams_rotates_and_stops_with_runner() {
        for bind in ["127.0.0.1", "::1"] {
            lan_http_case(bind).await;
        }
    }
    async fn lan_http_case(bind: &str) {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        assert!(!private_peer("8.8.8.8".parse().unwrap()));
        let root = std::env::temp_dir().join(format!("h-studio-lan-live-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let backend = listener.local_addr().unwrap();
        let backend_task = tokio::spawn(async move {
            let app = Router::new().fallback(any(|request: Request<Body>| async move {
                assert!(!request.headers().contains_key(header::AUTHORIZATION));
                if request.uri().path() == "/v1/models" {
                    Response::new(Body::from(r#"{"data":[{"id":"test"}]}"#))
                } else {
                    Response::builder()
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from("data: {\"choices\":[]}\n\ndata: [DONE]\n\n"))
                        .unwrap()
                }
            }));
            axum::serve(listener, app).await.unwrap();
        });
        let port = std::net::TcpListener::bind((bind, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        {
            let mut settings = state.settings.lock().unwrap();
            settings.lan_access.enabled = true;
            settings.lan_access.bind_address = bind.into();
            settings.lan_access.port = port;
        }
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "remote::tests::owned_gateway_probe_child",
                "--nocapture",
            ])
            .env("H_STUDIO_REMOTE_PROBE_CHILD", "owned-gateway-probe")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = command.spawn().unwrap();
        {
            let mut runner = state.runner.lock().unwrap();
            runner.child = Some(child);
            runner.endpoint = Some(format!("http://{backend}"));
        }
        sync(&state).await.unwrap();
        assert!(lan_status(&state).await.running);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{}", SocketAddr::new(bind.parse().unwrap(), port));
        let issued_key = crate::api_keys::issue(&state.data_dir, crate::api_keys::ApiKeyScope::Lan, "Client".into(), None).unwrap();
        let key = issued_key.secret;
        let issued = crate::api_keys::issue(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            "Harness".into(),
            None,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&issued.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        let rotated = crate::api_keys::issue(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            "Harness".into(),
            Some(issued.key.id.clone()),
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&issued.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&rotated.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        crate::api_keys::revoke(
            &state.data_dir,
            crate::api_keys::ApiKeyScope::Lan,
            &rotated.key.id,
        )
        .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&rotated.secret)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            client
                .get(format!("{url}/slots"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .header(header::ORIGIN, "https://example.org")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        let streamed = client
            .post(format!("{url}/v1/chat/completions"))
            .bearer_auth(&key)
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(
            streamed.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        assert!(streamed.text().await.unwrap().contains("[DONE]"));
        let next = crate::api_keys::issue(&state.data_dir, crate::api_keys::ApiKeyScope::Lan, "Client".into(), Some(issued_key.key.id)).unwrap().secret;
        assert_ne!(key, next);
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            client
                .get(format!("{url}/v1/models"))
                .bearer_auth(&next)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        state.settings.lock().unwrap().lan_access.enabled = false;
        sync(&state).await.unwrap();
        assert!(!lan_status(&state).await.running);
        state.settings.lock().unwrap().lan_access.enabled = true;
        sync(&state).await.unwrap();
        assert!(lan_status(&state).await.running);
        let restarted = client.get(format!("{url}/v1/models")).bearer_auth(&next).send().await.unwrap();
        assert_eq!(restarted.status(), StatusCode::OK);
        assert!(restarted.json::<serde_json::Value>().await.unwrap()["data"].is_array());
        state.stop_runner().unwrap();
        sync(&state).await.unwrap();
        assert!(!lan_status(&state).await.running);
        backend_task.abort();
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn lan_listener_stays_closed_without_a_runner() {
        let _isolation = TEST_GATEWAY_LOCK.lock().await;
        let directory = std::env::temp_dir().join(format!("h-studio-no-http-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(directory.clone(), directory.join("resources")).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        {
            let mut settings = state.settings.lock().unwrap();
            settings.lan_access.enabled = true;
            settings.lan_access.bind_address = "127.0.0.1".into();
            settings.lan_access.port = port;
        }
        sync(&state).await.unwrap();
        let status = lan_status(&state).await;
        assert!(!status.running && status.configured);
        assert!(status.url.is_none());
        let proof =
            std::net::TcpListener::bind(("127.0.0.1", port)).expect("HTTP port was opened without an inference provider");
        drop(proof);
        drop(state);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn preferred_network_address_uses_the_route_but_keeps_lan_ahead_of_overlay_vpn() {
        for address in ["fd00::1", "FD12:3456::1", "::1", "::", "192.168.1.42"] {
            assert!(parse_lan_address(address).is_ok(), "{address}");
        }
        for address in ["2001:db8::1", "fd7a:115c:a1e0::1", "::ffff:8.8.8.8", "fe80::1%en0", "fe80::1"] {
            assert!(parse_lan_address(address).is_err(), "{address}");
        }
        assert_eq!(preferred_network_address(&["fd00::1".into(), "fd7a:115c:a1e0::1".into(), "fe80::1".into()], None).as_deref(), Some("fd00::1"));
        let addresses = vec![
            "100.64.12.5".into(),
            "192.168.1.42".into(),
            "10.0.0.9".into(),
        ];
        assert_eq!(
            preferred_network_address(&addresses, Some("192.168.1.42".parse().unwrap())).as_deref(),
            Some("192.168.1.42")
        );
        assert_eq!(
            preferred_network_address(&addresses, Some("100.64.12.5".parse().unwrap())).as_deref(),
            Some("10.0.0.9")
        );
        assert_eq!(
            preferred_network_address(&addresses, None).as_deref(),
            Some("10.0.0.9")
        );
        assert_eq!(
            preferred_network_address(&addresses, Some("192.168.50.1".parse().unwrap())).as_deref(),
            Some("10.0.0.9"),
            "An unlisted route source is never advertised"
        );
        assert_eq!(
            preferred_network_address(
                &["100.64.12.5".into()],
                Some("100.64.12.5".parse().unwrap())
            )
            .as_deref(),
            None,
            "Overlay-only hosts use the separate Anywhere connection"
        );
        assert_eq!(
            preferred_network_address(&["169.254.74.9".into()], Some("169.254.74.9".parse().unwrap())),
            None,
            "An unconfigured link-local adapter is never advertised as the LAN"
        );
        assert_eq!(
            preferred_network_address(&["169.254.74.9".into(), "192.168.1.42".into()], Some("169.254.74.9".parse().unwrap())).as_deref(),
            Some("192.168.1.42")
        );
        assert!(private_peer("169.254.74.9".parse().unwrap()), "Advertisement does not alter peer authorization");
        assert_eq!(
            preferred_network_address(&[], Some("192.168.1.42".parse().unwrap())),
            None
        );
        assert_eq!(
            preferred_network_address(&["8.8.8.8".into(), "127.0.0.1".into(), "bad".into()], None),
            None
        );
    }

    // A portable child owned exclusively by the test runner. Normal test runs
    // return immediately; a spawned fixture blocks on its private stdin pipe.
    #[test]
    fn owned_gateway_probe_child() {
        if std::env::var_os("H_STUDIO_REMOTE_PROBE_CHILD").as_deref()
            != Some(std::ffi::OsStr::new("owned-gateway-probe"))
        {
            return;
        }
        use std::io::Read;
        let _ = std::io::stdin().read_to_end(&mut vec![]);
    }

}
