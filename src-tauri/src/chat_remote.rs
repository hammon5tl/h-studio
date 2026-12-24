//! Paired browsers use the active desktop or before-login provider owner.
//! This listener is deliberately independent of inference/LAN/public gateways.
use crate::{
    agent::{self, AgentConfig, AgentManager, AgentSession},
    agent_commands,
    agent_providers::{self, ExternalModelInput},
    settings, CoreState,
};
use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path as RoutePath, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tauri::{AppHandle, State as TauriState};
use tokio::{
    sync::{oneshot, Mutex as AsyncMutex},
    task::JoinHandle,
};

const COOKIE: &str = "h_studio_chat";
const PAIR_LIFETIME: Duration = Duration::from_secs(5 * 60);
const SESSION_LIFETIME_DAYS: i64 = 90;
const MAX_DEVICES: usize = 32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatTransport {
    #[default]
    Lan,
    Tailscale,
}
impl ChatTransport {
    fn from_peer(ip: IpAddr) -> Self {
        if crate::connection_setup::is_tail_ip(&ip.to_string()) {
            Self::Tailscale
        } else {
            Self::Lan
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    #[serde(default)]
    pub transport: ChatTransport,
    pub id: String,
    pub label: String,
    pub paired_at: String,
    pub last_seen_at: String,
    #[serde(skip)]
    token_hash: String,
}
// Persist hashes separately: the public Device serialization never contains credentials.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedDevice {
    #[serde(default)]
    transport: Option<ChatTransport>,
    id: String,
    label: String,
    paired_at: String,
    last_seen_at: String,
    token_hash: String,
}
impl From<&Device> for SavedDevice {
    fn from(d: &Device) -> Self {
        Self {
            transport: Some(d.transport),
            id: d.id.clone(),
            label: d.label.clone(),
            paired_at: d.paired_at.clone(),
            last_seen_at: d.last_seen_at.clone(),
            token_hash: d.token_hash.clone(),
        }
    }
}
impl From<SavedDevice> for Device {
    fn from(d: SavedDevice) -> Self {
        Self {
            transport: d.transport.unwrap_or_default(),
            id: d.id,
            label: d.label,
            paired_at: d.paired_at,
            last_seen_at: d.last_seen_at,
            token_hash: d.token_hash,
        }
    }
}
struct Pairing {
    hash: String,
    expires: Instant,
    failed: u8,
}
struct Credentials {
    directory: PathBuf,
    devices: Vec<Device>,
    pairing: Option<Pairing>,
    tailscale_pairing: Option<Pairing>,
}
impl Credentials {
    fn load(data: &Path) -> Result<Self, String> {
        let directory = data.join("agent/remote-chat");
        agent_providers::private_directory(&directory)?;
        let path = directory.join("devices.json");
        let devices = if path.exists() {
            let metadata =
                std::fs::symlink_metadata(&path).map_err(|_| "Cannot inspect paired devices")?;
            if !metadata.is_file()
                || metadata.file_type().is_symlink()
                || metadata.len() > 64 * 1024
            {
                return Err("Invalid paired device storage".into());
            }
            agent_providers::protect_path(&path, false)?;
            let stored: Vec<SavedDevice> = serde_json::from_slice(
                &std::fs::read(&path).map_err(|_| "Cannot read paired devices")?,
            )
            .map_err(|_| "Cannot read paired devices")?;
            if stored.len() > MAX_DEVICES {
                return Err("Too many paired devices".into());
            }
            stored
                .into_iter()
                .filter(|d| {
                    d.transport.is_some()
                        && uuid::Uuid::parse_str(&d.id).is_ok()
                        && d.token_hash.len() == 64
                        && d.token_hash.bytes().all(|v| v.is_ascii_hexdigit())
                        && !expired(&d.paired_at)
                })
                .map(Device::from)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            directory,
            devices,
            pairing: None,
            tailscale_pairing: None,
        })
    }
    fn save(&self) -> Result<(), String> {
        use std::io::Write;
        let temp = self.directory.join(format!("{}.tmp", uuid::Uuid::new_v4()));
        let saved: Vec<_> = self.devices.iter().map(SavedDevice::from).collect();
        let result = (|| {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temp)
                .map_err(|_| "Cannot save paired devices")?;
            agent_providers::protect_path(&temp, false)?;
            file.write_all(&serde_json::to_vec(&saved).map_err(|_| "Cannot save paired devices")?)
                .and_then(|_| file.sync_all())
                .map_err(|_| "Cannot save paired devices")?;
            std::fs::rename(&temp, self.directory.join("devices.json"))
                .map_err(|_| "Cannot replace paired devices".to_string())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
    fn authenticate(&mut self, token: &str, transport: ChatTransport) -> Option<String> {
        if token.len() != 43 {
            return None;
        }
        let hash = hash(token);
        let device = self.devices.iter_mut().find(|d| {
            d.transport == transport && bool::from(d.token_hash.as_bytes().ct_eq(hash.as_bytes()))
        })?;
        if expired(&device.paired_at) {
            return None;
        }
        device.last_seen_at = chrono::Utc::now().to_rfc3339();
        Some(device.id.clone())
    }
    fn pair(
        &mut self,
        code: &str,
        label: &str,
        transport: ChatTransport,
    ) -> Result<String, String> {
        let pending = if transport == ChatTransport::Lan {
            &mut self.pairing
        } else {
            &mut self.tailscale_pairing
        };
        let pairing = pending
            .as_mut()
            .ok_or("Create a new pairing link in hStudio on the host computer")?;
        if pairing.expires <= Instant::now() || pairing.failed >= 10 {
            *pending = None;
            return Err(
                "This pairing link has expired. Create another on the host computer.".into(),
            );
        }
        let code = code
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .flat_map(char::to_uppercase)
            .collect::<String>();
        if code.len() != 10 || !bool::from(pairing.hash.as_bytes().ct_eq(hash(&code).as_bytes())) {
            pairing.failed += 1;
            return Err("The pairing code is invalid".into());
        }
        if self.devices.len() >= MAX_DEVICES {
            return Err("Remove a paired device in hStudio before pairing another".into());
        }
        let token = secret()?;
        let now = chrono::Utc::now().to_rfc3339();
        let label = label
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect::<String>();
        self.devices.push(Device {
            transport,
            id: uuid::Uuid::new_v4().to_string(),
            label: if label.is_empty() {
                "Browser".into()
            } else {
                label
            },
            paired_at: now.clone(),
            last_seen_at: now,
            token_hash: hash(&token),
        });
        if let Err(error) = self.save() {
            self.devices.pop();
            return Err(error);
        }
        if transport == ChatTransport::Lan {
            self.pairing = None;
        } else {
            self.tailscale_pairing = None;
        } // One browser per link.
        Ok(token)
    }
}
fn expired(paired_at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(paired_at).map_or(true, |time| {
        chrono::Utc::now().signed_duration_since(time).num_days() >= SESSION_LIFETIME_DAYS
    })
}
fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot create a secure pairing code")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn pairing_code() -> Result<String, String> {
    const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot create a secure pairing code")?;
    Ok(bytes
        .iter()
        .map(|b| LETTERS[usize::from(b & 31)] as char)
        .collect())
}
fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[derive(Clone, Default)]
struct NetworkPolicy {
    addresses: Vec<(Ipv4Addr, u8)>,
}
impl NetworkPolicy {
    fn discover() -> Self {
        let networks = sysinfo::Networks::new_with_refreshed_list();
        let mut addresses = networks
            .values()
            .flat_map(|n| n.ip_networks())
            .filter_map(|n| match n.addr {
                IpAddr::V4(ip)
                    if ip.is_private()
                        || ip.is_link_local()
                        || crate::connection_setup::is_tail_ip(&ip.to_string()) =>
                {
                    Some((ip, n.prefix))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        addresses.sort();
        addresses.dedup();
        Self { addresses }
    }
    fn accepts_peer(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(ip) if ip.is_loopback() => true,
            IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() => {
                self.addresses.iter().any(|(local, prefix)| {
                    let mask = u32::MAX
                        .checked_shl(32 - u32::from((*prefix).min(32)))
                        .unwrap_or(0);
                    u32::from(ip) & mask == u32::from(*local) & mask
                })
            }
            _ => false,
        }
    }
    fn accepts_host(&self, host: &str, port: u16) -> bool {
        if host.contains('@') {
            return false;
        }
        let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
            return false;
        };
        if authority.port_u16() != Some(port) {
            return false;
        }
        authority.host() == "localhost"
            || authority.host() == "127.0.0.1"
            || authority
                .host()
                .parse::<Ipv4Addr>()
                .is_ok_and(|ip| self.addresses.iter().any(|(local, _)| *local == ip))
    }
    fn permits(
        &self,
        peer: IpAddr,
        host: &str,
        port: u16,
        lan_enabled: bool,
        tailscale_enabled: bool,
    ) -> bool {
        let overlay = crate::connection_setup::is_tail_ip(&peer.to_string())
            && self
                .addresses
                .iter()
                .any(|(ip, _)| crate::connection_setup::is_tail_ip(&ip.to_string()));
        let tail_host = host
            .split(':')
            .next()
            .is_some_and(crate::connection_setup::is_tail_ip);
        ((lan_enabled && self.accepts_peer(peer))
            || peer.is_loopback()
            || (tailscale_enabled && overlay))
            && self.accepts_host(host, port)
            && (tailscale_enabled || !tail_host)
    }
    fn tailscale_url(&self, address: Option<&str>, port: u16) -> Option<String> {
        let address = address?.parse::<Ipv4Addr>().ok()?;
        (crate::connection_setup::is_tail_ip(&address.to_string())
            && self.addresses.iter().any(|(ip, _)| *ip == address))
        .then(|| format!("http://{address}:{port}/chat/"))
    }
    fn urls(&self, port: u16) -> Vec<String> {
        // Advertise routable private LAN addresses only. Link-local adapters
        // remain in the network policy but are not useful client setup links.
        let mut addresses = self
            .addresses
            .iter()
            .filter(|(ip, _)| ip.is_private())
            .map(|(ip, _)| ip.to_string())
            .collect::<Vec<_>>();
        addresses.sort();
        addresses.dedup();
        let preferred =
            crate::remote::preferred_network_address(&addresses, crate::remote::route_address());
        let mut urls = addresses
            .iter()
            .map(|ip| format!("http://{ip}:{port}/chat/"))
            .collect::<Vec<_>>();
        if let Some(preferred) = preferred {
            let preferred = format!("http://{preferred}:{port}/chat/");
            if let Some(position) = urls.iter().position(|u| *u == preferred) {
                urls.swap(0, position);
            }
        }
        urls.push(format!("http://127.0.0.1:{port}/chat/"));
        urls
    }
}
struct Running {
    port: u16,
    lan_enabled: bool,
    tailscale_enabled: bool,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    network_task: JoinHandle<()>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRemoteStatus {
    enabled: bool,
    running: bool,
    port: u16,
    urls: Vec<String>,
    error: Option<String>,
    devices: Vec<Device>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingLink {
    code: String,
    url: String,
    qr_svg: String,
    expires_at: String,
}

pub struct ChatRemote {
    core: CoreState,
    manager: Arc<AgentManager>,
    app: Option<AppHandle>,
    credentials: Mutex<Credentials>,
    credential_error: Option<String>,
    server_epoch: AtomicU64,
    network: Mutex<NetworkPolicy>,
    running: AsyncMutex<Option<Running>>,
    operation: AsyncMutex<()>,
    error: Mutex<Option<String>>,
}
impl ChatRemote {
    pub fn new(
        core: CoreState,
        manager: Arc<AgentManager>,
        app: AppHandle,
    ) -> Result<Arc<Self>, String> {
        Self::new_with_app(core, manager, Some(app))
    }
    pub(crate) fn new_headless(core: CoreState, manager: Arc<AgentManager>) -> Result<Arc<Self>, String> {
        Self::new_with_app(core, manager, None)
    }
    fn new_with_app(core: CoreState, manager: Arc<AgentManager>, app: Option<AppHandle>) -> Result<Arc<Self>, String> {
        let (credentials, credential_error) = match Credentials::load(&core.data_dir) {
            Ok(credentials) => (credentials, None),
            Err(error) => (
                Credentials {
                    directory: core.data_dir.join("agent/remote-chat"),
                    devices: Vec::new(),
                    pairing: None,
                    tailscale_pairing: None,
                },
                Some(error),
            ),
        };
        // A damaged optional pairing store must not prevent local chat or
        // inference from opening. Refuse sharing until its storage is repaired.
        Ok(Arc::new(Self {
            credentials: Mutex::new(credentials),
            error: Mutex::new(credential_error.clone()),
            credential_error,
            server_epoch: AtomicU64::new(0),
            core,
            manager,
            app,
            network: Mutex::new(NetworkPolicy::default()),
            running: AsyncMutex::new(None),
            operation: AsyncMutex::new(()),
        }))
    }
    pub(crate) fn manager(&self) -> &Arc<AgentManager> { &self.manager }
    pub(crate) async fn stop_local(&self) { self.shutdown().await; }
    async fn forward<T: serde::de::DeserializeOwned>(&self, command: &str, params: Value) -> Option<Result<T, String>> {
        self.app.as_ref()?;
        if let Some(result) = crate::service::forward(&self.core.data_dir, command, params).await {
            self.manager.mark_service_owned();
            return Some(result);
        }
        if self.manager.handoff_pending() { return Some(Err("Provider ownership is changing. Wait for setup to finish.".into())); }
        if self.core.settings_snapshot().is_ok_and(|settings| settings.runner_before_login) {
            return Some(Err("The provider service is unavailable. Start it or turn off startup before login in Settings.".into()));
        }
        None
    }
    pub async fn refresh_network(&self) -> Result<(), String> {
        let policy = tokio::task::spawn_blocking(NetworkPolicy::discover)
            .await
            .map_err(|e| e.to_string())?;
        *self
            .network
            .lock()
            .map_err(|_| "Chat network unavailable")? = policy;
        Ok(())
    }
    pub async fn status(&self) -> Result<ChatRemoteStatus, String> {
        let settings = self.core.settings_snapshot()?;
        let running = self.running.lock().await;
        let live = running.as_ref().filter(|r| !r.task.is_finished());
        let port = live.map(|r| r.port).unwrap_or(settings.remote_chat.port);
        Ok(ChatRemoteStatus {
            enabled: settings.remote_chat.enabled,
            running: live.is_some(),
            port,
            urls: if live.is_some() {
                self.network
                    .lock()
                    .map_err(|_| "Chat network unavailable")?
                    .urls(port)
            } else {
                vec![]
            },
            error: self.error.lock().ok().and_then(|e| e.clone()),
            devices: self
                .credentials
                .lock()
                .map_err(|_| "Paired devices unavailable")?
                .devices
                .clone(),
        })
    }
    /// The service owns chat before login; a connected GUI never opens a second listener.
    pub async fn reconcile(self: &Arc<Self>) -> Result<(), String> {
        let _operation = self.operation.lock().await;
        let settings = self.core.settings_snapshot()?;
        let mut running = self.running.lock().await;
        if self.app.is_some() && (self.manager.handoff_pending() || settings.runner_before_login || crate::service::daemon_available(&self.core.data_dir)) {
            self.manager.mark_service_owned();
            if running.is_some() {
                self.server_epoch.fetch_add(1, Ordering::AcqRel);
                stop_running(&mut running).await;
                if let Ok(mut credentials) = self.credentials.lock() {
                    credentials.pairing = None;
                    credentials.tailscale_pairing = None;
                }
            }
            return Ok(());
        }
        if self.app.is_some() { self.manager.refresh_after_service()?; }
        let config = settings.remote_chat;
        if config.enabled
            && running.as_ref().is_some_and(|r| {
                r.port == config.port
                    && r.lan_enabled == config.enabled
                    && r.tailscale_enabled == config.enabled
                    && !r.task.is_finished()
            })
        {
            return Ok(());
        }
        self.server_epoch.fetch_add(1, Ordering::AcqRel);
        stop_running(&mut running).await;
        if let Ok(mut credentials) = self.credentials.lock() {
            credentials.pairing = None;
            credentials.tailscale_pairing = None;
        }
        if !config.enabled {
            return Ok(());
        }
        if let Some(error) = &self.credential_error {
            return Err(error.clone());
        }
        // Reload paired devices saved while a before-login owner was active.
        if self.app.is_some() {
            *self.credentials.lock().map_err(|_| "Paired devices unavailable")? = Credentials::load(&self.core.data_dir)?;
        }
        let result = self
            .start(config.port, config.enabled, config.enabled)
            .await;
        match result {
            Ok(next) => {
                *running = Some(next);
                *self.error.lock().map_err(|_| "Chat status unavailable")? = None;
                Ok(())
            }
            Err(error) => {
                *self.error.lock().map_err(|_| "Chat status unavailable")? = Some(error.clone());
                Err(error)
            }
        }
    }
    async fn start(
        self: &Arc<Self>,
        port: u16,
        lan_enabled: bool,
        tailscale_enabled: bool,
    ) -> Result<Running, String> {
        let assets = assets_root(&self.core.resources)?;
        let policy = tokio::task::spawn_blocking(NetworkPolicy::discover)
            .await
            .map_err(|e| e.to_string())?;
        let addresses = std::iter::once(Ipv4Addr::LOCALHOST)
            .chain(policy.addresses.iter().map(|(ip, _)| *ip))
            .collect::<Vec<_>>();
        let connections =
            futures_util::future::join_all(addresses.into_iter().map(|ip| async move {
                tokio::time::timeout(
                    Duration::from_millis(150),
                    tokio::net::TcpStream::connect((ip, port)),
                )
                .await
            }))
            .await;
        if connections
            .into_iter()
            .any(|result| matches!(result, Ok(Ok(_))))
        {
            return Err(format!("Cannot open remote chat on port {port}: another app is using this port. Close it, then try again."));
        }
        *self
            .network
            .lock()
            .map_err(|_| "Chat network unavailable")? = policy;
        // Keep OS restart semantics (SO_REUSEADDR on Unix). The probes above
        // catch specific-address listeners a wildcard bind could coexist with.
        let listener=tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED,port)).await
            .map_err(|error|format!("Cannot open remote chat on port {port}: {error}. Close the other app using this port, then try again."))?;
        let server = HttpState {
            controller: self.clone(),
            port,
            assets,
            epoch: self.server_epoch.fetch_add(1, Ordering::AcqRel) + 1,
        };
        let router = router(server);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await;
        });
        let controller = Arc::downgrade(self);
        let network_task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                let Some(owner) = controller.upgrade() else {
                    break;
                };
                if let Ok(policy) = tokio::task::spawn_blocking(NetworkPolicy::discover).await {
                    if let Ok(mut stored) = owner.network.lock() {
                        *stored = policy;
                    }
                }
            }
        });
        Ok(Running {
            port,
            lan_enabled,
            tailscale_enabled,
            stop: Some(stop),
            task,
            network_task,
        })
    }
    pub async fn shutdown(&self) {
        let _operation = self.operation.lock().await;
        self.server_epoch.fetch_add(1, Ordering::AcqRel);
        stop_running(&mut *self.running.lock().await).await;
        if let Ok(mut credentials) = self.credentials.lock() {
            credentials.pairing = None;
            credentials.tailscale_pairing = None;
        }
    }
    pub(crate) async fn enable(self: &Arc<Self>, enabled: bool) -> Result<ChatRemoteStatus, String> {
        let _save = self.core.gui_save_gate.lock().await;
        let existing = if self.app.is_some() { crate::service::forward::<Value>(&self.core.data_dir, "get_settings", json!({})).await } else { None };
        let mut next = match existing {
                Some(result) => crate::service::settings_for_write(result?)?,
                None => self.core.settings_snapshot()?,
            };
        let previous = next.remote_chat.clone();
        next.remote_chat.enabled = enabled;
        // Missing web assets are a build error, not a working sharing preference.
        if enabled {
            if let Some(error) = &self.credential_error {
                return Err(error.clone());
            }
            assets_root(&self.core.resources)?;
            next.validate()?;
        }
        self.persist(next).await?;
        if let Err(error) = self.reconcile().await {
            // A busy port must leave the switch in its previous state. Do not
            // roll back another setting or leave a partly enabled listener.
            let mut rollback = self.core.settings_snapshot()?;
            rollback.remote_chat = previous;
            if let Err(rollback_error) = self.persist(rollback).await {
                return Err(format!(
                    "{error} Could not restore chat sharing settings: {rollback_error}"
                ));
            }
            return Err(error);
        }
        self.status().await
    }
    async fn persist(&self, next: settings::Settings) -> Result<(), String> {
        let forwarded = if self.app.is_some() { crate::service::forward::<settings::Settings>(&self.core.data_dir, "save_settings", json!({"settings":next,"preserveModelConfigurations":true})).await } else { None };
        let saved = if let Some(result) = forwarded {
            result?
        } else {
            let core = self.core.clone();
            tokio::task::spawn_blocking(move || core.persist_settings_with_intent(next, true, None))
                .await
                .map_err(|e| e.to_string())??
        };
        self.core.adopt_settings(saved)?;
        Ok(())
    }
    #[cfg(test)]
    async fn pairing(&self) -> Result<PairingLink, String> {
        self.pairing_for(false).await
    }
    pub(crate) async fn pairing_for(&self, remote: bool) -> Result<PairingLink, String> {
        let status = self.status().await?;
        if !status.running {
            return Err("Enable remote chat before pairing a device".into());
        }
        if !remote && !status.enabled {
            return Err("Enable LAN chat first".into());
        }
        let remote_address = if remote {
            if !status.enabled {
                return Err("Enable Tailscale chat first".into());
            }
            self.refresh_network().await?;
            // The OS can retain an old adapter after a daemon/profile change.
            // Only advertise the node reported by the current live daemon,
            // corroborated by its assigned system interface.
            let (_, state, address, _, error) = crate::connection_setup::tailscale_status().await;
            if state != "Running" {
                return Err(
                    error.unwrap_or_else(|| "Connect this computer to Tailscale first".into())
                );
            }
            Some(self.network.lock().map_err(|_| "Chat network unavailable")?
                .tailscale_url(address.as_deref(), status.port)
                .ok_or("Tailscale's current address is not active on this computer. Reconnect Tailscale first.")?)
        } else {
            None
        };
        let code = pairing_code()?;
        let url = format!(
            "{}#pair={code}",
            remote_address
                .as_ref()
                .or(status.urls.first())
                .ok_or("No chat address available")?
        );
        let qr =
            qrcode::QrCode::new(url.as_bytes()).map_err(|_| "Cannot create the pairing QR code")?;
        let qr_svg = qr
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(220, 220)
            .dark_color(qrcode::render::svg::Color("#111111"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build();
        let mut credentials = self
            .credentials
            .lock()
            .map_err(|_| "Paired devices unavailable")?;
        let pending = Some(Pairing {
            hash: hash(&code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        if remote {
            credentials.tailscale_pairing = pending;
        } else {
            credentials.pairing = pending;
        }
        Ok(PairingLink {
            code,
            url,
            qr_svg,
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        })
    }
    pub(crate) fn revoke(&self, id: &str) -> Result<(), String> {
        let mut credentials = self
            .credentials
            .lock()
            .map_err(|_| "Paired devices unavailable")?;
        let previous = credentials.devices.clone();
        credentials.devices.retain(|d| d.id != id);
        if let Err(error) = credentials.save() {
            credentials.devices = previous;
            return Err(error);
        }
        Ok(())
    }
}
async fn stop_running(running: &mut Option<Running>) {
    if let Some(mut running) = running.take() {
        if let Some(stop) = running.stop.take() {
            let _ = stop.send(());
        }
        running.task.abort();
        running.network_task.abort();
        // abort() only requests cancellation. Joining ensures the listening
        // socket has actually been dropped before reporting disabled or
        // binding a replacement; do not wait for graceful SSE completion.
        let _ = tokio::join!(running.task, running.network_task);
    }
}
pub(crate) fn assets_root(resources: &Path) -> Result<PathBuf, String> {
    // Tauri copies resources when dev starts. A source executable should serve
    // the current web build, rather than that launch-time copy. Installed apps
    // and isolated test resources continue to use their own bundled assets.
    #[cfg(debug_assertions)]
    if std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf))
        .is_some_and(|directory| directory.canonicalize().ok() == resources.canonicalize().ok())
    {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist-chat");
        if source.join("index.html").is_file() {
            return Ok(source);
        }
    }
    let bundled = resources.join("chat");
    if bundled.join("index.html").is_file() {
        return Ok(bundled);
    }
    if cfg!(debug_assertions) {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dist-chat");
        if source.join("index.html").is_file() {
            return Ok(source);
        }
    }
    Err("The remote chat interface is missing from this build. Rebuild the app with its chat assets.".into())
}

#[tauri::command]
pub async fn chat_remote_status(
    remote: TauriState<'_, Arc<ChatRemote>>,
) -> Result<ChatRemoteStatus, String> {
    if let Some(result) = remote.forward("chat_remote_status", json!({})).await { return result; }
    remote.status().await
}
#[tauri::command]
pub async fn set_chat_remote_enabled(
    remote: TauriState<'_, Arc<ChatRemote>>,
    enabled: bool,
) -> Result<ChatRemoteStatus, String> {
    if let Some(result) = remote.forward("set_chat_remote_enabled", json!({"enabled":enabled})).await { return result; }
    remote.inner().enable(enabled).await
}
#[tauri::command]
pub async fn chat_remote_pairing(
    remote: TauriState<'_, Arc<ChatRemote>>,
    transport: Option<String>,
) -> Result<PairingLink, String> {
    if let Some(result) = remote.forward("chat_remote_pairing", json!({"transport":transport})).await { return result; }
    remote
        .pairing_for(transport.as_deref() == Some("tailscale"))
        .await
}
#[tauri::command]
pub async fn chat_remote_revoke(
    remote: TauriState<'_, Arc<ChatRemote>>,
    device_id: String,
) -> Result<ChatRemoteStatus, String> {
    if let Some(result) = remote.forward("chat_remote_revoke", json!({"deviceId":device_id})).await { return result; }
    remote.revoke(&device_id)?;
    remote.status().await
}

#[derive(Clone)]
struct HttpState {
    controller: Arc<ChatRemote>,
    port: u16,
    assets: PathBuf,
    epoch: u64,
}
fn router(server: HttpState) -> Router {
    Router::new()
        .route(
            "/chat",
            get(|| async { axum::response::Redirect::temporary("/chat/") }),
        )
        .route("/chat/", get(index))
        .route("/chat/assets/{*path}", get(asset))
        .route("/chat/artifacts/{id}", get(chat_artifact))
        .route("/chat/pair", post(pair))
        .route("/chat/api/bootstrap", get(bootstrap))
        .route("/chat/api/{command}", post(rpc))
        .route("/chat/events", get(events))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(server.clone(), guard))
        .with_state(server)
}
type HttpResult = Result<Json<Value>, ApiError>;
struct ApiError(StatusCode, String);
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1}))).into_response()
    }
}
impl From<String> for ApiError {
    fn from(error: String) -> Self {
        Self(StatusCode::BAD_REQUEST, error)
    }
}
fn unauthorized() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "Pair this browser with hStudio on the host computer".into(),
    )
}
fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|part| part.trim().strip_prefix(&format!("{COOKIE}=")))

}
fn authenticate(
    server: &HttpState,
    headers: &HeaderMap,
    transport: ChatTransport,
) -> Result<String, ApiError> {
    check_listener(server)?;
    let token = cookie(headers).ok_or_else(unauthorized)?;
    server
        .controller
        .credentials
        .lock()
        .map_err(|_| {
            ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "Paired devices unavailable".into(),
            )
        })?
        .authenticate(token, transport)
        .ok_or_else(unauthorized)
}
#[derive(Deserialize)]
struct ArtifactQuery {
    download: Option<bool>,
}

async fn chat_artifact(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RoutePath(id): RoutePath<String>,
    Query(query): Query<ArtifactQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let transport = ChatTransport::from_peer(peer.ip());
    authenticate(&server, &headers, transport)?;
    let unavailable = || ApiError(StatusCode::NOT_FOUND, "Attachment unavailable".into());
    if uuid::Uuid::parse_str(&id).is_err() {
        return Err(unavailable());
    }
    let manager = server.controller.manager.clone();
    let _operation = manager.begin_local_operation()?;
    let data = manager.data_dir().to_owned();
    let (attachment, bytes) = blocking(move || crate::agent_images::read_shared_artifact_bytes(&data, &id))
        .await
        .map_err(|_| unavailable())?;
    authenticate(&server, &headers, transport)?;
    let mime = attachment.mime_type.as_str();
    let image = ["image/png", "image/jpeg", "image/webp", "image/gif"].contains(&mime);
    let mime = if image { mime } else { "application/octet-stream" };
    let mut response = (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        Body::from(bytes),
    ).into_response();
    // Fetching clients use metadata to build a safe local preview. Downloads
    // remain octet-stream/nosniff, so an HTML upload never becomes an app page.
    let encoded_name = url::form_urlencoded::byte_serialize(attachment.file_name.as_bytes()).collect::<String>().replace('+', "%20");
    response.headers_mut().insert("x-hstudio-file-name", HeaderValue::from_str(&encoded_name).map_err(|_| unavailable())?);
    response.headers_mut().insert("x-hstudio-file-type", HeaderValue::from_str(&attachment.mime_type).map_err(|_| unavailable())?);
    if !image || query.download.unwrap_or(false) {
        let encoded = url::form_urlencoded::byte_serialize(attachment.file_name.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let disposition = HeaderValue::from_str(&format!("attachment; filename=\"attachment\"; filename*=UTF-8''{encoded}"))
            .map_err(|_| unavailable())?;
        response.headers_mut().insert(header::CONTENT_DISPOSITION, disposition);
    }
    Ok(response)
}
fn check_listener(server: &HttpState) -> Result<(), ApiError> {
    if server.controller.server_epoch.load(Ordering::Acquire) != server.epoch {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Chat sharing is turned off".into(),
        ));
    }
    Ok(())
}
async fn guard(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if server.controller.server_epoch.load(Ordering::Acquire) != server.epoch {
        return ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Chat sharing is turned off".into(),
        )
        .into_response();
    }
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let lan_enabled = server
        .controller
        .core
        .settings_snapshot()
        .map(|s| s.remote_chat.enabled)
        .unwrap_or(false);
    let tail_enabled = server
        .controller
        .core
        .settings_snapshot()
        .map(|s| s.remote_chat.enabled)
        .unwrap_or(false);
    let allowed = server
        .controller
        .network
        .lock()
        .map(|p| p.permits(peer.ip(), host, server.port, lan_enabled, tail_enabled))
        .unwrap_or(false);
    if !allowed {
        return ApiError(
            StatusCode::FORBIDDEN,
            "This connection is not allowed by chat sharing settings".into(),
        )
        .into_response();
    }
    let expected = format!("http://{host}");
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok());
    let fetch_site = request
        .headers()
        .get("sec-fetch-site")
        .and_then(|h| h.to_str().ok());
    if origin.is_some_and(|value| value != expected)
        || (request.method() != Method::GET && origin != Some(expected.as_str()))
        || fetch_site == Some("cross-site")
    {
        return ApiError(
            StatusCode::FORBIDDEN,
            "Open remote chat directly in this browser".into(),
        )
        .into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; worker-src 'self'; font-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'"));
    response
}
async fn index(State(server): State<HttpState>) -> Response {
    serve_asset(&server.assets, "index.html").await
}
async fn asset(State(server): State<HttpState>, RoutePath(path): RoutePath<String>) -> Response {
    serve_asset(&server.assets, &format!("assets/{path}")).await
}
async fn serve_asset(root: &Path, path: &str) -> Response {
    if path
        .split('/')
        .any(|p| p == ".." || p == "." || p.contains('\\'))
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let target = root.join(path);
    let Ok(canonical) = tokio::fs::canonicalize(&target).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(root) = tokio::fs::canonicalize(root).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !canonical.starts_with(root) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(bytes) = tokio::fs::read(&canonical).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match canonical.extension().and_then(|s| s.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "png" => "image/png",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, mime)], Body::from(bytes)).into_response()
}
#[derive(Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    label: String,
}
async fn pair(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(input): Json<PairRequest>,
) -> Result<Response, ApiError> {
    check_listener(&server)?;
    let owner = server.controller.clone();
    let epoch = server.epoch;
    let token = blocking(move || {
        if owner.server_epoch.load(Ordering::Acquire) != epoch {
            return Err("Chat sharing is turned off".into());
        }
        owner
            .credentials
            .lock()
            .map_err(|_| "Paired devices unavailable".to_string())?
            .pair(
                &input.code,
                &input.label,
                ChatTransport::from_peer(peer.ip()),
            )
    })
    .await?;
    let mut response = Json(json!({"paired":true})).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!(
            "{COOKIE}={token}; Path=/chat; HttpOnly; SameSite=Strict; Max-Age={}",
            SESSION_LIFETIME_DAYS * 24 * 60 * 60
        ))
        .map_err(|_| {
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Cannot pair this browser".into(),
            )
        })?,
    );
    Ok(response)
}
async fn unavailable(owner: &Arc<ChatRemote>) -> Result<Option<Value>, String> {
    let data = owner.core.data_dir.clone();
    let settings = owner.core.settings_snapshot()?;
    blocking(move || {
        let report = crate::boot_diagnostics::current_access(&data, &settings, Some(""), vec![]);
        Ok(report.issues.into_iter().find(|issue| issue.blocks_now).map(|issue| {
            let guide = issue.guide_url.or_else(|| issue.action.filter(|action| action.kind == crate::boot_diagnostics::BootActionKind::Guide).map(|action| action.url));
            json!({"unavailable":{"title":issue.title,"message":issue.message,"guideUrl":guide,"hostName":report.host_name}})
        }))
    }).await
}
async fn bootstrap(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> HttpResult {
    authenticate(&server, &headers, ChatTransport::from_peer(peer.ip()))?;
    let result = async {
    if let Some(blocked) = unavailable(&server.controller).await? { return Ok(Json(blocked)); }
    let core = &server.controller.core;
    let mut settings = core.settings_snapshot()?;
    // The browser needs model capabilities; it gets no connection secrets or admin configuration.
    settings.runner_path.clear();
    settings.model_directories.clear();
    settings.download_directory.clear();
    settings.lan_access = settings::LanAccessSettings::default();
    settings.boot_desktop_startup = None;
    let forwarded = if server.controller.app.is_some() { crate::service::forward(&core.data_dir, "get_snapshot", json!({})).await } else { None };
    let mut snapshot: Value = if let Some(result) = forwarded {
        result?
    } else {
        core.snapshot().await?
    };
    core.merge_desktop_files(&mut snapshot)?;
    snapshot["downloads"] = json!([]);
    snapshot["logs"] = json!([]);
    snapshot["slots"] = json!([]);
    snapshot["runner"]["pid"] = Value::Null;
    snapshot["runner"]["runtimePath"] = Value::Null;
    let external = server.controller.manager.providers.list()?;
    let host = snapshot["system"]["hostname"].clone();
    Ok::<_, String>(Json(
        json!({"settings":settings,"snapshot":snapshot,"externalModels":external,"hostName":host}),
    ))
    }.await;
    match result {
        Ok(value) => Ok(value),
        Err(error) => {
            let host = sysinfo::System::host_name().unwrap_or_else(|| "the provider computer".into());
            Ok(Json(json!({"unavailable":{"title":"Chat is unavailable","message":format!("{host} could not open chat: {error}. Open hStudio on {host} to review its configuration and resource access."),"hostName":host}})))
        }
    }
}
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|error| error.to_string())?
}
fn field<T: serde::de::DeserializeOwned>(value: &Value, key: &str) -> Result<T, String> {
    serde_json::from_value(value.get(key).cloned().unwrap_or(Value::Null))
        .map_err(|_| format!("Invalid {key}"))
}
fn optional<T: serde::de::DeserializeOwned>(value: &Value, key: &str) -> Result<Option<T>, String> {
    field(value, key)
}
fn json_value<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}
async fn rpc(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    RoutePath(command): RoutePath<String>,
    request: Request,
) -> HttpResult {
    let transport = ChatTransport::from_peer(peer.ip());
    let (parts, body) = request.into_parts();
    authenticate(&server, &parts.headers, transport)?;
    if !parts.headers.get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(ApiError(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Expected JSON command arguments".into()));
    }
    let limit = if command == "agent_send" { crate::agent_attachments::ATTACHMENT_REQUEST_LIMIT } else { 2 * 1024 * 1024 };
    let body = axum::body::to_bytes(body, limit).await
        .map_err(|_| ApiError(StatusCode::PAYLOAD_TOO_LARGE, "Chat request exceeds its size limit".into()))?;
    // Pairing or the listener can be revoked while a client uploads a file.
    authenticate(&server, &parts.headers, transport)?;
    let args: Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "Invalid JSON command arguments".into()))?;
    if !args.is_object() {
        return Err("Expected command arguments".to_string().into());
    }
    if matches!(command.as_str(), "agent_send" | "agent_create" | "agent_configure" | "agent_set_project" | "agent_rename" | "agent_delete" | "agent_save_external_model" | "agent_delete_external_model") {
        if let Some(blocked) = unavailable(&server.controller).await? { return Ok(Json(blocked)); }
    }
    let value = dispatch(&server.controller, &command, args).await?;
    Ok(Json(value))
}

/// Explicit chat-only surface. Never dispatch arbitrary Tauri commands.
async fn dispatch(owner: &Arc<ChatRemote>, command: &str, args: Value) -> Result<Value, String> {
    dispatch_command(owner, command, args, false).await
}
pub(crate) async fn dispatch_control(owner: &Arc<ChatRemote>, command: &str, args: Value) -> Result<Value, String> {
    match command {
        "agent_command" => {
            let method: String = field(&args, "command")?;
            let params = args.get("args").cloned().ok_or("Missing agent arguments")?;
            dispatch_command(owner, &method, params, true).await
        }
        "agent_events" => json_value(agent::events_since(args["after"].as_u64().unwrap_or(0))),
        "chat_remote_status" => json_value(owner.status().await?),
        "set_chat_remote_enabled" => json_value(owner.enable(field(&args, "enabled")?).await?),
        "chat_remote_pairing" => json_value(owner.pairing_for(args["transport"].as_str() == Some("tailscale")).await?),
        "chat_remote_revoke" => { owner.revoke(&field::<String>(&args, "deviceId")?)?; json_value(owner.status().await?) },
        _ => Err("This operation is unavailable in the provider service".into()),
    }
}
async fn dispatch_command(owner: &Arc<ChatRemote>, command: &str, args: Value, desktop: bool) -> Result<Value, String> {
    // Remote and service commands can outlive their HTTP/IPC request while a
    // blocking file write or metadata fetch completes. Drain them before exit
    // or desktop/service ownership changes, just like native GUI commands.
    let _operation = owner.manager.begin_local_operation()?;
    let changed_id = args["id"].as_str().unwrap_or_default().to_owned();
    let value = dispatch_inner(owner, command, args, desktop).await?;
    if ["agent_create", "agent_configure", "agent_set_project", "agent_save_project", "agent_delete_project", "agent_rename", "agent_delete", "agent_save_external_model", "agent_delete_external_model"].contains(&command) {
        let id = value["id"].as_str().unwrap_or(&changed_id);
        agent::session_changed(owner.app.as_ref(), id, command == "agent_delete");
    }
    Ok(value)
}
async fn dispatch_inner(owner: &Arc<ChatRemote>, command: &str, args: Value, desktop: bool) -> Result<Value, String> {
    let manager = owner.manager.clone();
    if command=="agent_read_artifact" {
        let id:String=field(&args,"id")?;
        return blocking(move||json_value(if desktop { crate::agent_images::read_artifact(manager.data_dir(),&id)? }
            else { crate::agent_images::read_shared_artifact(manager.data_dir(),&id)? })).await;
    }
    if desktop { if let Some(result)=crate::marketplace_commands::dispatch(manager.clone(),command,args.clone()).await{return result;} }
    match command {
        "agent_open_reference" if desktop => {
            let session_id: String = field(&args, "sessionId")?;
            let path: String = field(&args, "path")?;
            blocking(move || json_value(manager.open_reference(&session_id, &path)?)).await
        }
        "agent_reference_path" if desktop => {
            let session_id: String = field(&args, "sessionId")?;
            let path: String = field(&args, "path")?;
            blocking(move || json_value(manager.reference_path(&session_id, &path)?)).await
        }
        "integration_catalog_entry" if desktop => {
            let id:String=field(&args,"id")?;manager.integrations.catalog_entry(&id)
        }
        "image_generation_skill_get" if desktop => blocking(move || json_value(crate::image_skill::get(manager.data_dir())?)).await,
        "image_generation_skill_save" if desktop => {
            let input = field(&args, "config")?;
            blocking(move || json_value(crate::agent_commands::save_image_skill(&manager, input)?)).await
        }
        "integration_skills" if desktop => blocking(move || crate::integration_skills::list(&manager)).await,
        "integration_import_skill" if desktop => {
            let path:String=field(&args,"path")?;
            blocking(move || {crate::integration_skills::import(manager.data_dir(),Path::new(&path))?;crate::integration_skills::list(&manager)}).await
        }
        "integration_delete_skill" if desktop => {
            let id:String=field(&args,"id")?;
            blocking(move || {crate::integration_skills::delete(&manager,&id)?;Ok(Value::Null)}).await
        }
        "integrations_authenticate" if desktop => {
            let id=field(&args,"id")?;let client_id=optional(&args,"clientId")?;
            crate::integration_auth::start(manager,id,client_id).await
        }
        "integrations_search_catalog" if desktop => {
            let query=field::<String>(&args,"query")?;let cursor=optional::<String>(&args,"cursor")?;
            let (_tx,mut cancel)=tokio::sync::watch::channel(false);
            let page=crate::integration_catalog::search(&query,cursor.as_deref(),&mut cancel).await?;
            if let Some(entries)=page["entries"].as_array(){manager.integrations.remember_catalog(entries)?;}
            Ok(page)
        }
        "integrations_list" if desktop => blocking(move || json_value(manager.integrations.list()?)).await,
        "integrations_save" if desktop => {
            let input=field(&args,"integration")?;
            blocking(move || json_value(manager.integrations.save(input)?)).await
        }
        "integrations_save_credentials" if desktop => {
            let input=field(&args,"credentials")?;
            blocking(move || json_value(manager.integrations.save_credentials(input)?)).await
        }
        "integrations_delete" if desktop => {
            let id:String=field(&args,"id")?;
            blocking(move || {manager.integrations.delete(&id)?;Ok(Value::Null)}).await
        }
        "integrations_check" if desktop => {
            let id:String=field(&args,"id")?;
            let (_tx,mut cancel)=tokio::sync::watch::channel(false);
            if args["reconnect"] == false { json_value(manager.interruptible_read(manager.integrations.probe(&id,&mut cancel), "Integration check cancelled").await?) }
            else { json_value(manager.integrations.check(&id,&mut cancel).await?) }
        }
        "agent_projects" => blocking(move || json_value(manager.projects()?)).await,
        "agent_save_project" if desktop => {
            let project = field(&args, "project")?;
            blocking(move || json_value(manager.save_project(project)?)).await
        }
        "agent_delete_project" if desktop => {
            let id: String = field(&args, "id")?;
            blocking(move || manager.delete_project(&id)).await?;
            Ok(Value::Null)
        }
        "agent_set_project" => {
            let session_id: String = field(&args, "sessionId")?;
            let project_id: Option<String> = optional(&args, "projectId")?;
            blocking(move || json_value(manager.set_project(&session_id, project_id.as_deref())?)).await
        }
        "agent_draft" => {
            let mut draft = AgentSession::draft();
            owner.core.settings_snapshot()?.chat.apply(&mut draft.config);
            json_value(draft)
        }
        "agent_sessions" => blocking(move || json_value(manager.list_summaries()?)).await,
        "agent_sessions_page" if desktop => {
            let offset = args["offset"].as_u64().unwrap_or(0) as usize;
            blocking(move || json_value(manager.list_summaries_page(offset)?)).await
        }
        "agent_session_ids" if desktop => blocking(move || json_value(manager.list_ids()?)).await,
        "agent_session" => {
            let id = field::<String>(&args, "id")?;
            let from_message = optional::<String>(&args, "fromMessage")?;
            blocking(move || json_value(manager.get_for_chat(&id, from_message.as_deref())?)).await
        }
        "agent_create" => {
            let project = field::<String>(&args, "projectDirectory")?;
            if !desktop && !project.is_empty() {
                return Err("Projects can only be added or changed in the desktop app".into());
            }
            let alias = field(&args, "profileAlias")?;
            let external = optional(&args, "externalModelId")?;
            let profile_id = optional(&args, "profileId")?;
            blocking(move || json_value(manager.create_selection_with_profile(project, alias, external, profile_id)?)).await
        }
        "agent_configure" => {
            let id = field::<String>(&args, "id")?;
            let alias = field(&args, "profileAlias")?;
            let mut config: AgentConfig = field(&args, "config")?;
            owner.core.settings_snapshot()?.chat.apply(&mut config);
            let project = optional::<String>(&args, "projectDirectory")?;
            let external = optional(&args, "externalModelId")?;
            let profile_id = optional(&args, "profileId")?;
            blocking(move || {
                let current = manager.get(&id)?;
                if !desktop && project
                    .as_ref()
                    .is_some_and(|path| *path != current.project_directory)
                {
                    return Err("Projects can only be added or changed in the desktop app".into());
                }
                json_value(manager.configure_selection_with_profile(&id, alias, config, if desktop { project } else { None }, external, profile_id)?)
            })
            .await
        }
        "agent_delete" => {
            let id = field::<String>(&args, "id")?;
            blocking(move || manager.delete(&id)).await?;
            Ok(Value::Null)
        }
        "agent_rename" => {
            let id = field::<String>(&args, "id")?;
            let title = field(&args, "title")?;
            blocking(move || json_value(manager.rename(&id, title)?)).await
        }
        "agent_external_models" => blocking(move || json_value(manager.providers.list()?)).await,
        "agent_refresh_external_model" => json_value(manager.providers.refresh_metadata_if_stale(&field::<String>(&args, "id")?).await?),
        "agent_save_external_model" => {
            let model: ExternalModelInput = field(&args, "model")?;
            let for_save = manager.clone();
            let saved = blocking(move || for_save.providers.save(model)).await?;
            json_value(manager.providers.refresh_metadata(&saved.id).await?)
        }
        "agent_delete_external_model" => {
            let id = field::<String>(&args, "id")?;
            blocking(move || manager.delete_external_model(&id)).await?;
            Ok(Value::Null)
        }
        "agent_estimate" => json_value(
            agent_commands::estimate_for_client(
                &owner.core,
                &manager,
                optional(&args, "id")?,
                optional(&args, "draft")?,
            )
            .await?,
        ),
        "agent_skills" => {
            let id = optional::<String>(&args, "id")?;
            let draft = optional::<AgentSession>(&args, "draft")?;
            blocking(move || {
                let session = if let Some(id) = id {
                    manager.get(&id)?
                } else {
                    draft.ok_or("No chat to inspect")?
                };
                json_value(manager.skills_for_session(&session))
            })
            .await
        }
        "agent_pending_approval" => {
            json_value(manager.pending_approval(&field::<String>(&args, "id")?)?)
        }
        "agent_cancel" => {
            manager.cancel(&field::<String>(&args, "id")?)?;
            Ok(Value::Null)
        }
        "agent_approve" => {
            if !desktop && args["allow"]==true && manager.pending_approval(&field::<String>(&args,"id")?)?.is_some_and(|approval|approval.desktop_only) {
                return Err("Review this installation in hStudio on the host computer.".into());
            }
            manager.approve(
                &field::<String>(&args, "id")?,
                &field::<String>(&args, "approvalId")?,
                field(&args, "allow")?,
            )?;
            Ok(Value::Null)
        }
        "agent_send" => json_value(
            agent_commands::send_from_client(
                owner.app.clone(),
                &owner.core,
                &manager,
                field(&args, "id")?,
                field(&args, "text")?,
                optional(&args, "attachments")?,
                optional(&args, "replace")?,
            )
            .await?,
        ),
        // Paired devices can start/stop inference, never install services,
        // authorize elevation or change startup.
        "provider_models" => {
            if let Some(result)=owner.forward("provider_models",json!({})).await { return result; }
            crate::provider_control::models(&owner.core).await
        }
        "load_provider_model" | "unload_provider_model" => {
            let alias:String=field(&args,"alias")?;
            if let Some(result)=owner.forward::<()>(command,json!({"alias":alias})).await { result?; }
            else {crate::provider_control::change(owner.core.clone(),alias,command=="load_provider_model").await?;}
            Ok(Value::Null)
        }
        "start_runner" => {
            crate::change_runner(owner.core.clone(), true).await?;
            Ok(Value::Null)
        }
        "stop_runner" => {
            // A stale paired client must not turn inference Stop into owner
            // shutdown by forwarding an already-stopped service to itself.
            if owner.core.is_runner_running() {
                crate::change_runner(owner.core.clone(), false).await?;
            }
            Ok(Value::Null)
        }
        _ => Err("This operation is unavailable in remote chat".into()),
    }
}
async fn events(
    State(server): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let device = authenticate(&server, &headers, ChatTransport::from_peer(peer.ip()))?;
    let receiver = agent::subscribe_events();
    let initial = Event::default()
        .event("resync")
        .data(json!({"sequence":agent::event_sequence()}).to_string());
    let owner = server.controller.clone();
    let stream = futures_util::stream::unfold(
        (
            receiver,
            Some(initial),
            owner,
            device,
            tokio::time::interval(Duration::from_secs(5)),
            server.epoch,
        ),
        |(mut rx, initial, owner, device, mut tick, epoch)| async move {
            if !device_live(&owner, &device, epoch) {
                return None;
            }
            if let Some(initial) = initial {
                return Some((
                    Ok::<_, Infallible>(initial),
                    (rx, None, owner, device, tick, epoch),
                ));
            }
            loop {
                if !device_live(&owner, &device, epoch) {
                    return None;
                }
                let next = tokio::select! {
                    event=rx.recv()=>match event {
                        Ok(event)=>Event::default().event("agent-event").id(event.sequence.to_string()).data(serde_json::to_string(&event.event).unwrap_or_default()),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>{rx=agent::subscribe_events();Event::default().event("resync").data(json!({"sequence":agent::event_sequence()}).to_string())},
                        Err(_)=>return None,
                    },
                    _=tick.tick()=>continue,
                };
                // The device may have been revoked while waiting for a token.
                if !device_live(&owner, &device, epoch) {
                    return None;
                }
                return Some((Ok(next), (rx, None, owner, device, tick, epoch)));
            }
        },
    );
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}
fn device_live(owner: &ChatRemote, device: &str, epoch: u64) -> bool {
    owner.server_epoch.load(Ordering::Acquire) == epoch
        && owner
            .credentials
            .lock()
            .map(|credentials| {
                credentials
                    .devices
                    .iter()
                    .any(|d| d.id == device && !expired(&d.paired_at))
            })
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temporary() -> PathBuf {
        std::env::temp_dir().join(format!("h-studio-chat-test-{}", uuid::Uuid::new_v4()))
    }
    #[tokio::test]
    async fn remote_chat_serves_module_workers_without_opening_other_asset_types() {
        let directory = temporary();
        std::fs::create_dir_all(directory.join("assets")).unwrap();
        let root = directory.canonicalize().unwrap();
        std::fs::write(root.join("assets/pdf.worker.mjs"), "export const ready = true;").unwrap();
        std::fs::write(root.join("assets/unsupported.txt"), "not a public asset").unwrap();
        let response = serve_asset(&root, "assets/pdf.worker.mjs").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript; charset=utf-8");
        assert_eq!(axum::body::to_bytes(response.into_body(), 1024).await.unwrap().as_ref(), b"export const ready = true;");
        assert_eq!(serve_asset(&root, "assets/unsupported.txt").await.status(), StatusCode::NOT_FOUND);
        assert_eq!(serve_asset(&root, "assets/../pdf.worker.mjs").await.status(), StatusCode::NOT_FOUND);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[tokio::test]
    async fn paired_full_access_chat_cannot_manage_integrations_credentials_or_skill_packages() {
        let directory=temporary();
        let core=CoreState::new(directory.join("data"),directory.join("resources")).unwrap();
        let mut settings=core.settings_snapshot().unwrap();settings.runner_before_login=true;core.persist_settings(settings).unwrap();
        let manager=Arc::new(AgentManager::new(&core.data_dir).unwrap());
        let owner=ChatRemote::new_headless(core.clone(),manager.clone()).unwrap();
        let chat=manager.create(String::new(),"fixture".into()).unwrap();
        let mut config=chat.config.clone();config.permission_mode=agent::AgentPermissionMode::FullAccess;
        manager.configure(&chat.id,"fixture".into(),config).unwrap();
        {
            let mut credentials=owner.credentials.lock().unwrap();let code=pairing_code().unwrap();
            credentials.pairing=Some(Pairing{hash:hash(&code),expires:Instant::now()+PAIR_LIFETIME,failed:0});
            let token=credentials.pair(&code,"Paired full-access browser",ChatTransport::Lan).unwrap();
            assert!(credentials.authenticate(&token,ChatTransport::Lan).is_some());
        }
        // The protected desktop control surface can save a disabled connection,
        // without connecting to a server or downloading any package.
        let input=json!({"name":"Local review","description":"Fixture","transport":"http","url":"https://example.invalid/mcp","enabled":false,"secret":"private-fixture-credential"});
        let connection=dispatch_control(&owner,"agent_command",json!({"command":"integrations_save","args":{"integration":input}})).await.unwrap();
        assert!(!connection.to_string().contains("private-fixture-credential"));
        let kept=core.data_dir.join("agent/skills/kept-skill");std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("SKILL.md"),"---\nname: kept-skill\ndescription: Keep this reviewed fixture\n---\nInstructions remain.").unwrap();
        let skill=manager.skills_for_session(&agent::AgentSession::draft()).into_iter().find(|skill|skill.name=="kept-skill").unwrap();
        let source=directory.join("not-imported");std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("SKILL.md"),"---\nname: not-imported\ndescription: Must not be imported remotely\n---\n").unwrap();
        let store=core.data_dir.join("integrations/connections.json");let before=std::fs::read(&store).unwrap();
        let kept_before=std::fs::read(kept.join("SKILL.md")).unwrap();
        for (command,args) in [
            ("agent_open_reference",json!({"sessionId":chat.id,"path":source.to_string_lossy()})),
            ("agent_reference_path",json!({"sessionId":chat.id,"path":source.to_string_lossy()})),
            ("agent_reveal_reference",json!({"sessionId":chat.id,"path":source.to_string_lossy()})),
            ("integrations_save_credentials",json!({"credentials":{"id":connection["id"],"secret":"must-not-be-saved"}})),
            ("integrations_save",json!({"integration":input})),
            ("integrations_delete",json!({"id":connection["id"]})),
            ("integrations_check",json!({"id":"not-configured-no-network"})),
            ("integrations_authenticate",json!({"id":"not-configured-no-network"})),
            ("integrations_search_catalog",json!({"query":"x".repeat(513)})),
            ("integrations_list",json!({})),
            ("integration_skills",json!({})),
            ("integration_import_skill",json!({"path":source.to_string_lossy()})),
            ("integration_delete_skill",json!({"id":skill.id})),
            ("integration_skill_detail",json!({"id":skill.id})),
            ("integration_set_skill_enabled",json!({"id":skill.id,"enabled":false})),
            ("integration_set_enabled",json!({"id":connection["id"],"enabled":false})),
            ("marketplaces_list",json!({})),
            ("marketplaces_save",json!({"marketplace":{"name":"Blocked","kind":"plugins","location":"https://example.com/catalog.json","enabled":true}})),
            ("marketplaces_remove",json!({"id":"blocked"})),
            ("marketplaces_reorder",json!({"kind":"plugins","sourceIds":[]})),
            ("marketplaces_sync",json!({"kind":"plugins"})),
            ("marketplaces_refresh",json!({"id":"blocked"})),
            ("marketplace_entries",json!({"kind":"plugins","query":"test"})),
            ("marketplace_install",json!({"sourceId":"blocked","entryId":"blocked","revision":"blocked"})),
            ("marketplace_installed",json!({})),
            ("marketplace_uninstall",json!({"sourceId":"blocked","entryId":"blocked"})),
            ("marketplace_detail",json!({"sourceId":"blocked","entryId":"blocked"})),
            ("marketplace_set_enabled",json!({"sourceId":"blocked","entryId":"blocked","enabled":false})),
        ] {
            let error=dispatch_command(&owner,command,args,false).await.unwrap_err();
            assert_eq!(error,"This operation is unavailable in remote chat","{command}");
        }
        assert_eq!(std::fs::read(&store).unwrap(),before);
        assert_eq!(std::fs::read(kept.join("SKILL.md")).unwrap(),kept_before);
        assert!(!core.data_dir.join("agent/skills/not-imported").exists());
        assert!(!core.data_dir.join("agent/skill-settings.json").exists());
        assert!(dispatch_control(&owner,"agent_command",json!({"command":"integrations_list","args":{}})).await.is_ok());
        assert!(dispatch_control(&owner,"agent_command",json!({"command":"integration_skills","args":{}})).await.is_ok());
        let opened=dispatch_control(&owner,"agent_command",json!({"command":"agent_open_reference","args":{"sessionId":chat.id,"path":source.join("SKILL.md").to_string_lossy()}})).await.unwrap();
        assert_eq!(opened["kind"],"file");assert_eq!(opened["artifact"]["fileName"],"SKILL.md");
        let preview_id=opened["artifact"]["id"].as_str().unwrap();
        assert_eq!(dispatch_command(&owner,"agent_read_artifact",json!({"id":preview_id}),false).await.unwrap_err(),"Attachment unavailable in remote chat");
        assert!(dispatch_control(&owner,"agent_command",json!({"command":"agent_read_artifact","args":{"id":preview_id}})).await.is_ok());
        assert_eq!(dispatch_control(&owner,"agent_command",json!({"command":"agent_reference_path","args":{"sessionId":chat.id,"path":source.to_string_lossy()}})).await.unwrap(),json!(source.canonicalize().unwrap()));
        assert_eq!(manager.get(&chat.id).unwrap().config.permission_mode,agent::AgentPermissionMode::FullAccess);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[tokio::test]
    async fn paired_devices_name_the_turn_to_replace_and_never_an_image_prompt() {
        let directory = temporary();
        let core = CoreState::new(directory.join("data"), directory.join("resources")).unwrap();
        core.settings.lock().unwrap().image_profiles.push(settings::ImageProfile {
            id: "painter".into(), is_default: false, api_alias: "painter".into(), name: "Painter".into(),
            image_model_id: "a".repeat(64), enabled: true, image_size: None,
        });
        let manager = Arc::new(AgentManager::new(&core.data_dir).unwrap());
        let owner = ChatRemote::new_headless(core, manager.clone()).unwrap();
        let chat = manager.create(String::new(), "image-profile:painter".into()).unwrap();
        for (replace, refusal) in [
            (json!(7), "Invalid replace"),
            (json!("prompt"), "Image prompts cannot be replaced"),
            (Value::Null, "Start the provider"), // An ordinary prompt gets past both.
        ] {
            let error = dispatch_command(&owner, "agent_send", json!({"id": chat.id, "text": "Again", "replace": replace}), false).await.unwrap_err();
            assert!(error.starts_with(refusal), "{error}");
        }
        assert!(manager.get(&chat.id).unwrap().messages.is_empty());
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn pairing_is_one_use_revocable_and_never_serializes_credentials() {
        let dir = temporary();
        let mut credentials = Credentials::load(&dir).unwrap();
        let code = pairing_code().unwrap();
        credentials.pairing = Some(Pairing {
            hash: hash(&code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        let token = credentials
            .pair(&code, "Phone", ChatTransport::Lan)
            .unwrap();
        assert!(credentials
            .pair(&code, "Other", ChatTransport::Lan)
            .is_err());
        assert!(credentials
            .authenticate(&token, ChatTransport::Lan)
            .is_some());
        assert!(credentials
            .authenticate(&secret().unwrap(), ChatTransport::Lan)
            .is_none());
        assert!(!serde_json::to_string(&credentials.devices)
            .unwrap()
            .contains("token"));
        let mut reloaded = Credentials::load(&dir).unwrap();
        assert!(reloaded.authenticate(&token, ChatTransport::Lan).is_some());
        reloaded.devices.clear();
        reloaded.save().unwrap();
        assert!(Credentials::load(&dir)
            .unwrap()
            .authenticate(&token, ChatTransport::Lan)
            .is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn pairings_and_devices_are_bound_to_their_transport() {
        let dir = temporary();
        let mut credentials = Credentials::load(&dir).unwrap();
        let lan = pairing_code().unwrap();
        let tail = pairing_code().unwrap();
        credentials.pairing = Some(Pairing {
            hash: hash(&lan),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        credentials.tailscale_pairing = Some(Pairing {
            hash: hash(&tail),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        assert!(credentials
            .pair(&lan, "wrong route", ChatTransport::Tailscale)
            .is_err());
        let lan_token = credentials
            .pair(&lan, "LAN phone", ChatTransport::Lan)
            .unwrap();
        assert!(credentials.tailscale_pairing.is_some());
        let tail_token = credentials
            .pair(&tail, "Remote phone", ChatTransport::Tailscale)
            .unwrap();
        assert!(credentials
            .authenticate(&lan_token, ChatTransport::Lan)
            .is_some());
        assert!(credentials
            .authenticate(&lan_token, ChatTransport::Tailscale)
            .is_none());
        assert!(credentials
            .authenticate(&tail_token, ChatTransport::Tailscale)
            .is_some());
        assert!(credentials
            .authenticate(&tail_token, ChatTransport::Lan)
            .is_none());
        let mut reloaded = Credentials::load(&dir).unwrap();
        assert_eq!(reloaded.devices[0].transport, ChatTransport::Lan);
        assert_eq!(reloaded.devices[1].transport, ChatTransport::Tailscale);
        assert!(reloaded
            .authenticate(&tail_token, ChatTransport::Tailscale)
            .is_some());
        // Earlier registrations did not record a route: do not guess one.
        let path = dir.join("agent/remote-chat/devices.json");
        let mut old: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for device in old.as_array_mut().unwrap() {
            device.as_object_mut().unwrap().remove("transport");
        }
        std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        assert!(Credentials::load(&dir).unwrap().devices.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn expired_and_repeated_invalid_pairing_codes_cannot_pair() {
        let dir = temporary();
        let mut credentials = Credentials::load(&dir).unwrap();
        let code = pairing_code().unwrap();
        credentials.pairing = Some(Pairing {
            hash: hash(&code),
            expires: Instant::now() - Duration::from_secs(1),
            failed: 0,
        });
        assert!(credentials
            .pair(&code, "Phone", ChatTransport::Lan)
            .is_err());
        credentials.pairing = Some(Pairing {
            hash: hash(&code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        for _ in 0..10 {
            assert!(credentials
                .pair("wrong", "Phone", ChatTransport::Lan)
                .is_err());
        }
        assert!(credentials
            .pair(&code, "Phone", ChatTransport::Lan)
            .is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn network_policy_rejects_public_peers_dns_hosts_and_foreign_subnets() {
        let policy = NetworkPolicy {
            addresses: vec![(Ipv4Addr::new(192, 168, 1, 42), 24)],
        };
        for ip in ["127.0.0.1", "192.168.1.29"] {
            assert!(policy.accepts_peer(ip.parse().unwrap()));
        }
        for ip in ["8.8.8.8", "192.168.2.29", "100.64.1.1", "::1"] {
            assert!(!policy.accepts_peer(ip.parse().unwrap()));
        }
        for host in ["localhost:8084", "127.0.0.1:8084", "192.168.1.42:8084"] {
            assert!(policy.accepts_host(host, 8084));
        }
        for host in [
            "attacker.example:8084",
            "192.168.1.42:8082",
            "192.168.1.18:8084",
            "192.168.1.42",
            "user@192.168.1.42:8084",
        ] {
            assert!(!policy.accepts_host(host, 8084));
        }
    }
    #[test]
    fn pairing_uses_the_current_daemon_address_instead_of_the_first_old_adapter() {
        let policy = NetworkPolicy {
            addresses: vec![
                (Ipv4Addr::new(100, 80, 0, 1), 32),
                (Ipv4Addr::new(100, 90, 0, 17), 32),
            ],
        };
        assert_eq!(
            policy.tailscale_url(Some("100.90.0.17"), 8084).as_deref(),
            Some("http://100.90.0.17:8084/chat/")
        );
        assert!(policy.tailscale_url(None, 8084).is_none());
        assert!(policy.tailscale_url(Some("100.100.0.9"), 8084).is_none());
        assert!(policy.tailscale_url(Some("192.168.1.42"), 8084).is_none());
    }
    #[test]
    fn tailnet_chat_requires_opt_in_assigned_host_and_an_allowed_peer() {
        let policy = NetworkPolicy {
            addresses: vec![
                (Ipv4Addr::new(192, 168, 1, 42), 24),
                (Ipv4Addr::new(100, 80, 0, 1), 32),
            ],
        };
        assert!(!policy.permits(
            "100.90.0.2".parse().unwrap(),
            "100.80.0.1:8084",
            8084,
            true,
            false
        ));
        assert!(policy.permits(
            "100.90.0.2".parse().unwrap(),
            "100.80.0.1:8084",
            8084,
            false,
            true
        ));
        assert!(!policy.permits(
            "192.168.1.20".parse().unwrap(),
            "192.168.1.42:8084",
            8084,
            false,
            true
        ));
        assert!(!policy.permits(
            "8.8.8.8".parse().unwrap(),
            "100.80.0.1:8084",
            8084,
            true,
            true
        ));
        assert!(!policy.permits(
            "100.90.0.2".parse().unwrap(),
            "100.90.0.99:8084",
            8084,
            true,
            true
        ));
        assert!(!policy.permits(
            "100.90.0.2".parse().unwrap(),
            "100.80.0.1:8085",
            8084,
            true,
            true
        ));
        assert!(policy
            .urls(8084)
            .iter()
            .all(|url| !url.contains("100.80.0.1")));
    }
    #[test]
    fn chat_links_exclude_link_local_and_overlay_addresses() {
        let policy = NetworkPolicy {
            addresses: vec![
                ("169.254.74.9".parse().unwrap(), 16),
                ("192.168.1.42".parse().unwrap(), 24),
                ("192.168.1.42".parse().unwrap(), 32),
                ("100.80.0.1".parse().unwrap(), 32),
            ],
        };
        assert_eq!(policy.urls(8084), vec![
            "http://192.168.1.42:8084/chat/",
            "http://127.0.0.1:8084/chat/",
        ]);
        let link_local_only = NetworkPolicy {
            addresses: vec![("169.254.74.9".parse().unwrap(), 16)],
        };
        assert_eq!(link_local_only.urls(8084), vec!["http://127.0.0.1:8084/chat/"]);
    }

    /// Exercise the actual network stack and middleware, not only auth helpers.
    #[tokio::test]
    async fn unavailable_page_is_reserved_for_chat_storage_and_recovers_after_repair() {
        let directory = temporary();
        let core = CoreState::new(directory.join("data"), directory.join("resources")).unwrap();
        let mut configuration = core.settings_snapshot().unwrap();
        configuration.model_profiles.push(settings::ModelProfile {
            id: "missing".into(), api_alias: "missing".into(), name: "Missing".into(),
            model_path: directory.join("not-mounted/model.gguf").display().to_string(), ..Default::default()
        });
        core.persist_settings(configuration).unwrap();
        let manager = Arc::new(AgentManager::new(&core.data_dir).unwrap());
        let owner = ChatRemote::new_headless(core.clone(), manager).unwrap();
        // A broken individual model leaves the picker and external chat usable.
        assert!(unavailable(&owner).await.unwrap().is_none());
        let sessions = core.data_dir.join("agent/sessions");
        let saved = core.data_dir.join("agent/sessions-saved");
        std::fs::rename(&sessions, &saved).unwrap();
        std::fs::write(&sessions, "An unavailable storage mount").unwrap();
        let blocked = unavailable(&owner).await.unwrap().unwrap();
        assert_eq!(blocked["unavailable"]["title"], "Chat storage is unavailable");
        assert!(blocked["unavailable"]["message"].as_str().unwrap().contains("sessions"));
        assert!(!core.is_runner_running());
        std::fs::remove_file(&sessions).unwrap();
        std::fs::rename(saved, sessions).unwrap();
        assert!(unavailable(&owner).await.unwrap().is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn stopping_joins_cancelled_tasks_and_releases_listener_before_returning() {
        struct Dropped(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Dropped {
            fn drop(&mut self) { self.0.store(true,Ordering::SeqCst); }
        }
        let listener=tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST,0)).await.unwrap();
        let port=listener.local_addr().unwrap().port();
        let server_dropped=Arc::new(std::sync::atomic::AtomicBool::new(false));
        let network_dropped=Arc::new(std::sync::atomic::AtomicBool::new(false));
        let server_guard=Dropped(server_dropped.clone());
        let network_guard=Dropped(network_dropped.clone());
        let (server_ready,server_started)=oneshot::channel();
        let (network_ready,network_started)=oneshot::channel();
        let task=tokio::spawn(async move {
            let _guard=server_guard;
            let _=server_ready.send(());
            std::future::pending::<()>().await;
            drop(listener);
        });
        let network_task=tokio::spawn(async move {
            let _guard=network_guard;
            let _=network_ready.send(());
            std::future::pending::<()>().await;
        });
        server_started.await.unwrap();
        network_started.await.unwrap();
        let mut running=Some(Running{port,lan_enabled:true,tailscale_enabled:true,stop:None,task,network_task});
        tokio::time::timeout(Duration::from_secs(2),stop_running(&mut running)).await.unwrap();
        assert!(running.is_none());
        assert!(server_dropped.load(Ordering::SeqCst));
        assert!(network_dropped.load(Ordering::SeqCst));
        let rebound=tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST,port)).await.unwrap();
        drop(rebound);
    }
    #[tokio::test]
    async fn sharing_is_independent_of_provider_and_busy_port_does_not_enable_it() {
        let directory = temporary();
        let resources = directory.join("resources");
        std::fs::create_dir_all(resources.join("chat")).unwrap();
        std::fs::write(
            resources.join("chat/index.html"),
            "<!doctype html><title>Chat</title>",
        )
        .unwrap();
        let core = CoreState::new(directory.join("data"), resources).unwrap();
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = occupied.local_addr().unwrap().port();
        let mut settings = core.settings_snapshot().unwrap();
        settings.remote_chat.port = port;
        core.persist_settings(settings.clone()).unwrap();
        let owner = Arc::new(ChatRemote {
            credentials: Mutex::new(Credentials::load(&core.data_dir).unwrap()),
            credential_error: None,
            server_epoch: AtomicU64::new(0),
            manager: Arc::new(AgentManager::new(&core.data_dir).unwrap()),
            core,
            app: None,
            network: Mutex::new(NetworkPolicy::default()),
            running: AsyncMutex::new(None),
            operation: AsyncMutex::new(()),
            error: Mutex::new(None),
        });
        assert!(owner
            .enable(true)
            .await
            .err()
            .unwrap()
            .contains("Cannot open remote chat"));
        assert_eq!(owner.core.settings_snapshot().unwrap(), settings);
        assert!(!owner.status().await.unwrap().running);
        drop(occupied);
        let status = owner.enable(true).await.unwrap();
        assert!(status.enabled && status.running);
        assert!(!owner.core.is_runner_running());
        let pairing = owner.pairing().await.unwrap();
        assert_eq!(pairing.code.len(), 10);
        assert!(pairing.url.contains("#pair="));
        assert!(pairing.qr_svg.contains("<svg"));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap();
        let origin = format!("http://127.0.0.1:{port}");
        let paired = client
            .post(format!("{origin}/chat/pair"))
            .header(header::ORIGIN, &origin)
            .json(&json!({"code":pairing.code,"label":"Phone"}))
            .send()
            .await
            .unwrap();
        assert_eq!(paired.status(), 200);
        let cookie = paired
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let mut events = client
            .get(format!("{origin}/chat/events"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&events.chunk().await.unwrap().unwrap()).contains("resync")
        );
        let off = owner.enable(false).await.unwrap();
        assert!(!off.enabled);
        assert!(!off.enabled && !off.running);
        assert!(owner.credentials.lock().unwrap().pairing.is_none());
        let restarted = owner.enable(true).await.unwrap();
        assert!(restarted.running);
        assert_eq!(
            client
                .get(format!("{origin}/chat/api/bootstrap"))
                .header(header::COOKIE, &cookie)
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        // The transport can still deliver a chunk buffered before shutdown.
        // Require the old stream to close, including after a quick restart.
        tokio::time::timeout(Duration::from_secs(7), async {
            while events.chunk().await.unwrap().is_some() {}
        })
        .await
        .unwrap();
        owner.enable(false).await.unwrap();
        assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .is_err());
        drop(owner);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[tokio::test]
    async fn before_login_owner_restores_paired_devices_and_runs_chat_without_desktop() {
        let directory = temporary();
        let resources = directory.join("resources");
        std::fs::create_dir_all(resources.join("chat/assets")).unwrap();
        std::fs::write(resources.join("chat/index.html"), "<!doctype html><title>Boot chat</title>").unwrap();
        let data = directory.join("data");
        let core = CoreState::new(data.clone(), resources.clone()).unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let mut settings = core.settings_snapshot().unwrap();
        settings.runner_before_login = true;
        settings.remote_chat.enabled = true;
        settings.remote_chat.enabled = true;
        settings.remote_chat.port = port;
        core.persist_settings(settings).unwrap();
        let manager = Arc::new(AgentManager::new(&data).unwrap());
        let first = ChatRemote::new_headless(core, manager).unwrap();
        let (cookie, tail_token) = {
            let mut credentials = first.credentials.lock().unwrap();
            let code = pairing_code().unwrap();
            credentials.pairing = Some(Pairing {hash: hash(&code), expires: Instant::now() + PAIR_LIFETIME, failed: 0});
            let token = credentials.pair(&code, "Existing phone", ChatTransport::Lan).unwrap();
            let tail_code = pairing_code().unwrap();
            credentials.tailscale_pairing = Some(Pairing {hash: hash(&tail_code), expires: Instant::now() + PAIR_LIFETIME, failed: 0});
            let tail_token = credentials.pair(&tail_code, "Existing Tailscale phone", ChatTransport::Tailscale).unwrap();
            (format!("{COOKIE}={token}"), tail_token)
        };
        first.reconcile().await.unwrap();
        first.shutdown().await;
        drop(first);
        let core = CoreState::new(data.clone(), resources).unwrap();
        let manager = Arc::new(AgentManager::new(&data).unwrap());
        let owner = ChatRemote::new_headless(core, manager.clone()).unwrap();
        assert!(owner.app.is_none());
        assert!(owner.credentials.lock().unwrap().authenticate(&tail_token, ChatTransport::Tailscale).is_some());
        owner.reconcile().await.unwrap();
        assert_eq!(owner.status().await.unwrap().devices.len(), 2);
        // IPC status must round-trip public device fields without requiring
        // the private credential hash omitted from its serialization.
        let public_status = serde_json::to_value(owner.status().await.unwrap()).unwrap();
        let decoded: ChatRemoteStatus = serde_json::from_value(public_status).unwrap();
        assert_eq!(decoded.devices.len(), 2);
        assert!(decoded.devices.iter().all(|device| device.token_hash.is_empty()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let mock = Router::new().route("/v1/chat/completions", post(|Json(request): Json<Value>| async move {
            let content = request["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap();
            assert!(content.contains("snapshot.png") && content.contains("source path on host"));
            ([(header::CONTENT_TYPE, "text/event-stream")], concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hello from boot\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":50,\"completion_tokens\":4}}\n\n",
                "data: [DONE]\n\n"
            ))
        }));
        let mock_task = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap(); });
        let external = manager.providers.save(serde_json::from_value(json!({
            "providerId":"boot-fixture", "providerName":"Boot fixture", "baseUrl":endpoint,
            "modelId":"fixture", "displayName":"Fixture", "contextTokens":4096
        })).unwrap()).unwrap();
        let session = manager.create_selection(String::new(), String::new(), Some(external.id)).unwrap();
        let client = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().unwrap();
        let origin = format!("http://127.0.0.1:{port}");
        let bootstrap = client.get(format!("{origin}/chat/api/bootstrap")).header(header::COOKIE, &cookie).send().await.unwrap();
        assert_eq!(bootstrap.status(), 200);
        let cursor = agent::event_sequence();
        let mut photo = b"\x89PNG\r\n\x1a\n".to_vec();
        photo.resize(2 * 1024 * 1024 + 1, 0);
        let upload = base64::engine::general_purpose::STANDARD.encode(&photo);
        let sent = client.post(format!("{origin}/chat/api/agent_send")).header(header::COOKIE, &cookie)
            .header(header::ORIGIN, &origin).json(&json!({"id":session.id,"text":"Say hello",
                "attachments":[{"fileName":"snapshot.png","dataBase64":upload}]})).send().await.unwrap();
        assert_eq!(sent.status(), 200, "{}", sent.text().await.unwrap());
        tokio::time::timeout(Duration::from_secs(6), async {
            while manager.get(&session.id).unwrap().status == "running" { tokio::time::sleep(Duration::from_millis(20)).await; }
        }).await.unwrap();
        let completed = manager.get(&session.id).unwrap();
        assert_eq!(completed.status, "idle", "{:?}", completed.last_error);
        assert!(completed.messages.iter().any(|message| message.content == "Hello from boot"));
        let attachment = &completed.messages[0].attachments[0];
        let returned = client.get(format!("{origin}/chat/artifacts/{}?download=true", attachment.id))
            .header(header::COOKIE, &cookie).send().await.unwrap();
        assert_eq!(returned.status(), 200);
        assert_eq!(&returned.bytes().await.unwrap()[..], photo.as_slice());
        let batch = dispatch_control(&owner, "agent_events", json!({"after":cursor})).await.unwrap();
        assert!(batch["events"].as_array().unwrap().iter().any(|event| event["event"]["sessionId"] == session.id && event["event"]["kind"] == "delta"));
        owner.shutdown().await;
        mock_task.abort();
        drop(owner);
        drop(manager);
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[tokio::test]
    async fn http_pairing_csrf_rpc_allowlist_reconnect_and_revocation() {
        use futures_util::StreamExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let directory = temporary();
        let assets = directory.join("resources/chat");
        std::fs::create_dir_all(assets.join("assets")).unwrap();
        std::fs::write(
            assets.join("index.html"),
            "<!doctype html><title>Chat only</title>",
        )
        .unwrap();
        std::fs::write(assets.join("assets/chat.js"), "console.log('chat');").unwrap();
        let core = CoreState::new(directory.join("data"), directory.join("resources")).unwrap();
        let manager = Arc::new(AgentManager::new(&core.data_dir).unwrap());
        let owner = Arc::new(ChatRemote {
            credentials: Mutex::new(Credentials::load(&core.data_dir).unwrap()),
            credential_error: None,
            server_epoch: AtomicU64::new(0),
            core,
            manager,
            app: None,
            network: Mutex::new(NetworkPolicy::default()),
            running: AsyncMutex::new(None),
            operation: AsyncMutex::new(()),
            error: Mutex::new(None),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = HttpState {
            controller: owner.clone(),
            port,
            assets,
            epoch: 0,
        };
        let service = router(server).into_make_service_with_connect_info::<SocketAddr>();
        let task = tokio::spawn(async move {
            axum::serve(listener, service).await.unwrap();
        });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap();
        let origin = format!("http://127.0.0.1:{port}");
        let base = format!("{origin}/chat");
        let page = client.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(page.status(), 200);
        assert!(page
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'"));
        assert_eq!(
            client
                .get(format!("{base}/api/bootstrap"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            client
                .get(format!("{base}/assets/chat.js"))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(
            client
                .get(format!("{base}/assets/missing.js"))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        assert_eq!(
            client
                .get(format!("{base}/"))
                .header(header::HOST, format!("attacker.example:{port}"))
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        let code = pairing_code().unwrap();
        owner.credentials.lock().unwrap().pairing = Some(Pairing {
            hash: hash(&code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        for wrong_origin in [None, Some("http://attacker.example")] {
            let request = client
                .post(format!("{base}/pair"))
                .json(&json!({"code":code,"label":"Phone"}));
            let request = if let Some(value) = wrong_origin {
                request.header(header::ORIGIN, value)
            } else {
                request
            };
            assert_eq!(request.send().await.unwrap().status(), 403);
        }
        assert_eq!(
            client
                .post(format!("{base}/pair"))
                .header(header::ORIGIN, &origin)
                .header("sec-fetch-site", "cross-site")
                .json(&json!({"code":code}))
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        let paired = client
            .post(format!("{base}/pair"))
            .header(header::ORIGIN, &origin)
            .json(&json!({"code":code.to_lowercase(),"label":"Phone"}))
            .send()
            .await
            .unwrap();
        assert_eq!(paired.status(), 200);
        let set_cookie = paired
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(
            set_cookie.contains("HttpOnly")
                && set_cookie.contains("SameSite=Strict")
                && set_cookie.contains("Path=/chat")
        );
        let cookie = set_cookie.split(';').next().unwrap().to_string();
        let image_id=uuid::Uuid::new_v4().to_string();
        let image_directory=owner.core.data_dir.join("agent/artifacts");
        std::fs::create_dir_all(&image_directory).unwrap();
        let image=base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=").unwrap();
        std::fs::write(image_directory.join(format!("{image_id}.png")),&image).unwrap();
        std::fs::write(image_directory.join(format!("{image_id}.json")),json!({"sessionId":"fixture","extension":"png"}).to_string()).unwrap();
        let image_url=format!("{base}/artifacts/{image_id}");
        assert_eq!(client.get(&image_url).send().await.unwrap().status(),401);
        let response=client.get(&image_url).header(header::COOKIE,&cookie).send().await.unwrap();
        assert_eq!(response.status(),200);
        assert_eq!(response.headers()[header::CONTENT_TYPE],"image/png");
        assert!(response.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("no-store"));
        assert_eq!(response.bytes().await.unwrap().as_ref(),image.as_slice());
        let attachment = crate::agent_images::store_artifact(
            &owner.core.data_dir, &uuid::Uuid::new_v4().to_string(), "summary example.pdf", b"%PDF-1.7",
        ).unwrap();
        let file_url = format!("{base}/artifacts/{}", attachment.id);
        assert_eq!(client.get(&file_url).send().await.unwrap().status(), 401);
        let response = client.get(&file_url).header(header::COOKIE, &cookie).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/octet-stream");
        assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(response.headers()["x-hstudio-file-name"], "summary%20example.pdf");
        assert_eq!(response.headers()["x-hstudio-file-type"], "application/pdf");
        assert!(response.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().contains("summary%20example.pdf"));
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"%PDF-1.7");
        let reference = crate::agent_images::store_reference_artifact(
            &owner.core.data_dir, &uuid::Uuid::new_v4().to_string(), &owner.core.data_dir.join("host-preview.txt"), "host-preview.txt", b"Host-only preview",
        ).unwrap();
        assert!(crate::agent_images::read_artifact(&owner.core.data_dir,&reference.id).is_ok());
        for suffix in ["", "?download=true"] {
            assert_eq!(client.get(format!("{base}/artifacts/{}{suffix}",reference.id)).header(header::COOKIE,&cookie).send().await.unwrap().status(),404);
        }
        let blocked = client.post(format!("{base}/api/agent_read_artifact"))
            .header(header::ORIGIN,&origin).header(header::COOKIE,&cookie).json(&json!({"id":reference.id})).send().await.unwrap();
        assert_eq!(blocked.status(),400);
        assert!(blocked.text().await.unwrap().contains("Attachment unavailable in remote chat"));
        let shared = client.post(format!("{base}/api/agent_read_artifact"))
            .header(header::ORIGIN,&origin).header(header::COOKIE,&cookie).json(&json!({"id":attachment.id})).send().await.unwrap();
        assert_eq!(shared.status(),200);
        assert_eq!(shared.json::<Value>().await.unwrap()["fileName"],"summary example.pdf");
        let response = client.get(format!("{image_url}?download=true")).header(header::COOKIE, &cookie).send().await.unwrap();
        assert!(response.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment"));

        assert_eq!(
            client
                .post(format!("{base}/pair"))
                .header(header::ORIGIN, &origin)
                .json(&json!({"code":code}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
        let bootstrap = client
            .get(format!("{base}/api/bootstrap"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(bootstrap.status(), 200);
        let bootstrap: Value = bootstrap.json().await.unwrap();
        assert!(bootstrap["settings"].get("remoteAccess").is_none());
        assert_eq!(bootstrap["snapshot"]["logs"], json!([]));
        for command in [
            "save_settings",
            "start_download",
            "delete_model",
            "install_system_service",
            "set_power_access",
            "chat_remote_pairing",
            "choose_agent_directory",
            "chat_pick_attachments",
            "chat_read_attachments",
            "chat_reveal_attachment",
            "agent_reveal_artifact",
            "agent_open_reference",
            "agent_reveal_reference",
            "agent_reference_path",
            "show_system_context_menu",
            "agent_save_project",
            "agent_delete_project",
        ] {
            let response = client
                .post(format!("{base}/api/{command}"))
                .header(header::ORIGIN, &origin)
                .header(header::COOKIE, &cookie)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 400, "command {command}");
            assert!(response
                .text()
                .await
                .unwrap()
                .contains("unavailable in remote chat"));
        }
        assert_eq!(
            client
                .post(format!("{base}/api/agent_draft"))
                .header(header::COOKIE, &cookie)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        let created = client
            .post(format!("{base}/api/agent_create"))
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, &cookie)
            .json(&json!({"projectDirectory":"","profileAlias":"test"}))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 200);
        let created: Value = created.json().await.unwrap();
        assert_eq!(created["config"]["permissionMode"], "ask");
        let session_id = created["id"].as_str().unwrap();
        // A paired client may organize chats into already-authorized projects,
        // but it cannot create/edit a project's filesystem scope.
        let project = owner.manager.save_project(crate::agent::AgentProjectInput {
            id: None, name: "Host project".into(),
            directories: vec![owner.core.data_dir.to_string_lossy().into_owned()],
            shared_context: false,
        }).unwrap();
        let projects = client.post(format!("{base}/api/agent_projects"))
            .header(header::ORIGIN, &origin).header(header::COOKIE, &cookie)
            .json(&json!({})).send().await.unwrap();
        assert_eq!(projects.status(),200);
        assert_eq!(projects.json::<Value>().await.unwrap()[0]["id"],project.id);
        for project_id in [Some(project.id.clone()),None] {
            let assigned = client.post(format!("{base}/api/agent_set_project"))
                .header(header::ORIGIN, &origin).header(header::COOKIE, &cookie)
                .json(&json!({"sessionId":session_id,"projectId":project_id})).send().await.unwrap();
            assert_eq!(assigned.status(),200);
            assert_eq!(owner.manager.get(session_id).unwrap().project_id,project_id);
        }
        let host_project = owner.core.data_dir.to_string_lossy().to_string();
        let forbidden_create = client
            .post(format!("{base}/api/agent_create"))
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, &cookie)
            .json(&json!({"projectDirectory":host_project,"profileAlias":"test"}))
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden_create.status(), 400);
        let config = owner.manager.get(session_id).unwrap().config;
        let forbidden_change = client.post(format!("{base}/api/agent_configure"))
            .header(header::ORIGIN, &origin).header(header::COOKIE, &cookie)
            .json(&json!({"id":session_id,"profileAlias":"test","config":config,"projectDirectory":host_project}))
            .send().await.unwrap();
        assert_eq!(forbidden_change.status(), 400);
        assert!(owner
            .manager
            .get(session_id)
            .unwrap()
            .project_directory
            .is_empty());
        // Only the desktop can assign scope. The remote client may preserve it,
        // including when changing a model, but cannot remove it.
        let host_session = owner
            .manager
            .configure_selection(
                session_id,
                "test".into(),
                config.clone(),
                Some(host_project),
                None,
            )
            .unwrap();
        for (project, expected) in [
            ("".to_string(), 400),
            (host_session.project_directory.clone(), 200),
        ] {
            let response = client.post(format!("{base}/api/agent_configure"))
                .header(header::ORIGIN, &origin).header(header::COOKIE, &cookie)
                .json(&json!({"id":session_id,"profileAlias":"test","config":config,"projectDirectory":project}))
                .send().await.unwrap();
            assert_eq!(response.status(), expected);
        }
        assert_eq!(
            owner.manager.get(session_id).unwrap().project_directory,
            host_session.project_directory
        );
        // Reconnecting always requests a durable snapshot; no generated tokens
        // or tools are tied to an EventSource connection's lifetime.
        let response = client
            .get(format!("{base}/events"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let mut events = response.bytes_stream();
        let first = events.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&first).contains("event: resync"));
        owner
            .manager
            .rename(session_id, "Renamed on desktop".into())
            .unwrap();
        // Other concurrently running sessions share this broadcast. SSE frames
        // may also span TCP chunks; wait for this session's event, not the next
        // arbitrary chunk/keepalive from the connection.
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut pending = String::new();
            while let Some(chunk) = events.next().await {
                pending.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
                while let Some(end) = pending.find("\n\n") {
                    let frame = pending.drain(..end + 2).collect::<String>();
                    let data = frame.lines().find_map(|line| line.strip_prefix("data: "));
                    if let Some(event) = data.and_then(|data| serde_json::from_str::<Value>(data).ok()) {
                        if event["sessionId"] == session_id && event["kind"] == "session_changed" {
                            return;
                        }
                    }
                }
            }
            panic!("SSE ended before the session change arrived");
        }).await.unwrap();
        drop(events);
        let response = client
            .get(format!("{base}/events"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        let mut events = response.bytes_stream();
        assert!(String::from_utf8_lossy(&events.next().await.unwrap().unwrap()).contains("resync"));
        let recovered = client
            .post(format!("{base}/api/agent_session"))
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, &cookie)
            .json(&json!({"id":session_id}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(recovered["title"], "Renamed on desktop");
        let device = owner.credentials.lock().unwrap().devices[0].id.clone();
        owner.revoke(&device).unwrap();
        owner
            .manager
            .rename(session_id, "Private after revocation".into())
            .unwrap();
        assert_eq!(
            client
                .post(format!("{base}/api/agent_sessions"))
                .header(header::ORIGIN, &origin)
                .header(header::COOKIE, &cookie)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
        let trailing = tokio::time::timeout(Duration::from_secs(7), async {
            let mut buffered = Vec::new();
            while let Some(chunk) = events.next().await {
                buffered.extend_from_slice(&chunk.unwrap());
            }
            buffered
        }).await.unwrap();
        // Frames already sent before revocation may remain buffered in TCP.
        // The stream must close without revealing the later private change.
        assert!(!String::from_utf8_lossy(&trailing).contains("Private after revocation"));
        // Headers may pass the middleware while a JSON body is still arriving.
        // Completing that body after switching sharing off must not dispatch it.
        let new_code = pairing_code().unwrap();
        owner.credentials.lock().unwrap().pairing = Some(Pairing {
            hash: hash(&new_code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        let new_cookie = client
            .post(format!("{base}/pair"))
            .header(header::ORIGIN, &origin)
            .json(&json!({"code":new_code}))
            .send()
            .await
            .unwrap()
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let delayed_code = pairing_code().unwrap();
        owner.credentials.lock().unwrap().pairing = Some(Pairing {
            hash: hash(&delayed_code),
            expires: Instant::now() + PAIR_LIFETIME,
            failed: 0,
        });
        let mut delayed = Vec::new();
        for (path, body) in [
            (
                "api/agent_create",
                json!({"projectDirectory":"","profileAlias":"must-not-create"}).to_string(),
            ),
            ("pair", json!({"code":delayed_code}).to_string()),
        ] {
            let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap();
            let headers=format!("POST /chat/{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nCookie: {new_cookie}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
            stream.write_all(headers.as_bytes()).await.unwrap();
            stream.write_all(&body.as_bytes()[..1]).await.unwrap();
            delayed.push((stream, body));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
        owner.shutdown().await;
        for (mut stream, body) in delayed {
            stream.write_all(&body.as_bytes()[1..]).await.unwrap();
            let mut response = Vec::new();
            tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut response))
                .await
                .unwrap()
                .unwrap();
            assert!(String::from_utf8_lossy(&response).starts_with("HTTP/1.1 503"));
        }
        assert_eq!(owner.manager.list().unwrap().len(), 1);
        // A keep-alive connection cannot bypass turning sharing off, even
        // while the OS is still closing an older listener or SSE connection.
        assert_eq!(
            client
                .get(format!("{base}/"))
                .send()
                .await
                .unwrap()
                .status(),
            503
        );
        task.abort();
        drop(owner);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
