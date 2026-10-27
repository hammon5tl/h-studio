//! Shared runner lifecycle and framed control protocol. OS modules authenticate
//! peers and register the same headless owner with their service manager.
use super::{settings_for_write, CoreState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub(crate) const IPC_VERSION: u32 = 1;
pub(crate) const REQUEST_LIMIT: usize = 2 * 1024 * 1024;
pub(crate) const RESPONSE_LIMIT: usize = 8 * 1024 * 1024;
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) version: u32,
    pub(crate) method: String,
    pub(crate) params: Value,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub(crate) version: u32,
    pub(crate) result: Option<Value>,
    pub(crate) error: Option<String>,
}

pub(crate) async fn read_frame<S: AsyncRead + Unpin>(
    stream: &mut S,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let size = stream.read_u32().await.map_err(|e| e.to_string())? as usize;
    if size == 0 || size > limit {
        return Err("The service control message exceeds its size limit".into());
    }
    let mut bytes = vec![0; size];
    stream
        .read_exact(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}
pub(crate) async fn write_frame<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
    limit: usize,
) -> Result<(), String> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err("The service control response exceeds its size limit".into());
    }
    stream
        .write_u32(bytes.len() as u32)
        .await
        .map_err(|e| e.to_string())?;
    stream.write_all(bytes).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
}
pub(crate) fn string_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing service parameter: {key}"))
}
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}
#[derive(Clone)]
pub(crate) struct ControlState {
    pub(crate) core: CoreState,
    pub(crate) desired: Arc<AtomicBool>,
    pub(crate) shutting_down: Arc<AtomicBool>,
    pub(crate) exit_after_reply: Arc<tokio::sync::Notify>,
    pub(crate) runner_gate: Arc<tokio::sync::Mutex<()>>,
}
impl ControlState {
    pub(crate) fn new(core: CoreState, desired: bool) -> Self {
        Self {
            core,
            desired: Arc::new(AtomicBool::new(desired)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            exit_after_reply: Arc::new(tokio::sync::Notify::new()),
            runner_gate: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
    pub(crate) async fn runner_action(&self, requested: Option<bool>) -> Result<(), String> {
        // The desired flag and its process action form one transaction.
        // A retry queued before Stop must re-read desired after Stop finishes.
        let _operation = self.runner_gate.lock().await;
        if self.shutting_down.load(Ordering::Acquire) {
            return Err("The headless service is shutting down".into());
        }
        if let Some(desired) = requested {
            self.desired.store(desired, Ordering::Release);
        }
        let start = self.desired.load(Ordering::Acquire);
        if (start && self.core.is_runner_running()) || (requested.is_none() && !start) {
            return Ok(());
        }
        let core = self.core.clone();
        blocking(move || {
            if start {
                core.start_runner()
            } else {
                core.stop_runner()
            }
        })
        .await
    }
    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.shutting_down.store(true, Ordering::Release);
        self.desired.store(false, Ordering::Release);
        let _operation = self.runner_gate.lock().await;
        let core = self.core.clone();
        blocking(move || core.stop_runner()).await
    }
}
pub(crate) async fn dispatch(control: ControlState, request: Request) -> Result<Value, String> {
    if control.shutting_down.load(Ordering::Acquire) {
        return Err("The headless service is shutting down".into());
    }
    let state = control.core.clone();
    if request.version != IPC_VERSION {
        return Err("Unsupported service control protocol version".into());
    }
    if !request.params.is_object() {
        return Err("Service parameters must be an object".into());
    }
    match request.method.as_str() {
        "ping" => Ok(json!({"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id()})),
        "get_settings" => {
            serde_json::to_value(state.settings_snapshot()?).map_err(|e| e.to_string())
        }
        "save_settings" => {
            let settings = settings_for_write(
                request
                    .params
                    .get("settings")
                    .cloned()
                    .ok_or("Missing settings")?,
            )?;
            let owner = state.clone();
            let saved = blocking(move || owner.persist_settings(settings)).await?;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            serde_json::to_value(saved).map_err(|e| e.to_string())
        }
        "get_snapshot" => {
            let mut snapshot = state.snapshot().await?;
            // An owned service remains stoppable while its engine is
            // starting or being recovered after an unexpected failure.
            snapshot["runner"]["active"] = json!(true);
            Ok(snapshot)
        }
        "get_runner_status" => {
            let mut status = state.runner_status().await;
            if status.phase == crate::tray::Phase::Stopped {
                status.phase = crate::tray::Phase::Starting;
            }
            status.active = true;
            serde_json::to_value(status).map_err(|error| error.to_string())
        }
        "scan_models" => {
            serde_json::to_value(blocking(move || state.scan()).await?).map_err(|e| e.to_string())
        }
        "start_runner" => {
            if !state.is_runner_running() {
                control.runner_action(Some(true)).await?;
            }
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            Ok(Value::Null)
        }
        "stop_runner" => {
            let result = control.shutdown().await;
            if let Err(error) = crate::remote::sync(&state).await {
                state.log("error", error);
            }
            result.map(|()| Value::Null)
        }
        "get_remote_access" => {
            serde_json::to_value(crate::remote::status(&state).await).map_err(|e| e.to_string())
        }
        "get_lan_access" => {
            serde_json::to_value(crate::remote::lan_status(&state).await).map_err(|e| e.to_string())
        }
        "check_remote_access" => serde_json::to_value(
            crate::remote::check(&state, string_param(&request.params, "transport")?).await?,
        )
        .map_err(|e| e.to_string()),
        "inspect_repository_file" => {
            crate::downloads::inspect_repository_file(
                &state.client,
                string_param(&request.params, "repo")?,
                string_param(&request.params, "file")?,
                string_param(&request.params, "revision")?,
            )
            .await
        }
        "reveal_remote_key" => crate::remote::reveal_key(&state).await.map(Value::String),
        "rotate_remote_key" => crate::remote::rotate_key(&state).await.map(Value::String),
        "search_models" => {
            crate::downloads::search(
                &state.client,
                string_param(&request.params, "query")?,
                request.params.get("cursor").and_then(Value::as_str),
            )
            .await
        }
        "list_repository_files" => {
            let repo = string_param(&request.params, "repo")?;
            let mut files =
                crate::downloads::repository(&state.client, repo, None).await?["files"].clone();
            let settings = state.settings_snapshot()?;
            let models = state
                .library
                .lock()
                .map_err(|_| "Library state unavailable")?
                .clone();
            crate::library::annotate_downloads(
                &mut files,
                &models,
                Path::new(&settings.download_directory),
                repo,
            );
            Ok(files)
        }
        "start_download" => {
            let directory = state.settings_snapshot()?.download_directory;
            if directory.is_empty() {
                return Err("Choose a download folder in Settings first".into());
            }
            let local_models = state
                .library
                .lock()
                .map_err(|_| "Library state unavailable")?
                .clone();
            let job = crate::downloads::start(
                state.downloads.clone(),
                state.client.clone(),
                PathBuf::from(directory),
                string_param(&request.params, "repo")?.into(),
                string_param(&request.params, "file")?.into(),
                string_param(&request.params, "revision")?.into(),
                local_models,
            )
            .await?;
            serde_json::to_value(job).map_err(|e| e.to_string())
        }
        "cancel_download" => {
            let id = string_param(&request.params, "id")?;
            state.downloads.pause(id).await?;
            Ok(Value::Null)
        }
        _ => Err("Unknown service control operation".into()),
    }
}
#[cfg(unix)]
pub(crate) async fn serve_client<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    state: ControlState,
) -> Result<(), String> {
    let bytes = tokio::time::timeout(
        Duration::from_secs(5),
        read_frame(&mut stream, REQUEST_LIMIT),
    )
    .await
    .map_err(|_| "The service request was not received in time")??;
    let mut stop_request = false;
    let result = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => {
            stop_request = request.method == "stop_runner";
            match tokio::time::timeout(REQUEST_TIMEOUT, dispatch(state.clone(), request)).await {
                Ok(result) => result,
                Err(_) => {
                    Err("The service operation timed out; check Activity before retrying".into())
                }
            }
        }
        Err(error) => Err(format!("Invalid service request: {error}")),
    };
    let reply = match result {
        Ok(value) => Reply {
            version: IPC_VERSION,
            result: Some(value),
            error: None,
        },
        Err(error) => Reply {
            version: IPC_VERSION,
            result: None,
            error: Some(error),
        },
    };
    let bytes = serde_json::to_vec(&reply).map_err(|e| e.to_string())?;
    let written = tokio::time::timeout(
        Duration::from_secs(5),
        write_frame(&mut stream, &bytes, RESPONSE_LIMIT),
    )
    .await
    .map_err(|_| "The service reply was not received in time".to_string())
    .and_then(|result| result);
    // Flush the Stop reply before the main loop drops its listener/runtime.
    // A disconnected requester must not prevent the requested shutdown.
    if stop_request && state.shutting_down.load(Ordering::Acquire) {
        state.exit_after_reply.notify_one();
    }
    written
}
#[cfg(unix)]
#[derive(Debug)]
pub(crate) struct Arguments {
    pub(crate) data_dir: std::path::PathBuf,
    pub(crate) resources: std::path::PathBuf,
}
#[cfg(unix)]
pub(crate) fn arguments(values: Vec<String>) -> Result<Arguments, String> {
    let mut data_dir = None;
    let mut resources = None;
    let mut args = values.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--headless" => {}
            "--data-dir" if data_dir.is_none() => {
                data_dir = args.next().map(std::path::PathBuf::from)
            }
            "--resources" if resources.is_none() => {
                resources = args.next().map(std::path::PathBuf::from)
            }
            _ => {
                return Err(format!(
                    "Unknown or duplicate headless argument: {argument}"
                ))
            }
        }
    }
    let data_dir = data_dir.ok_or("Headless mode requires --data-dir /absolute/path")?;
    let resources = resources.ok_or("Headless mode requires --resources /absolute/path")?;
    if !data_dir.is_absolute() || !resources.is_absolute() {
        return Err("Headless data and resource paths must be absolute".into());
    }
    Ok(Arguments {
        data_dir,
        resources,
    })
}

pub(crate) fn start_supervisor(supervisor: ControlState) {
    tokio::spawn(async move {
        let scan = supervisor.core.clone();
        let _ = blocking(move || scan.scan()).await;
        let mut retry = 5u64;
        loop {
            if supervisor.shutting_down.load(Ordering::Acquire) {
                break;
            }
            if supervisor.desired.load(Ordering::Acquire)
                && supervisor.core.runner_transition.load(Ordering::Acquire) == 0
                && !supervisor.core.is_runner_running()
            {
                let result = supervisor.runner_action(None).await;
                if let Err(error) = result {
                    supervisor.core.log("error", format!("Runner start failed: {error}. Automatic retry in {retry}s; Stop runner cancels retries."));
                    tokio::time::sleep(Duration::from_secs(retry)).await;
                    retry = (retry * 2).min(60);
                    continue;
                }
                retry = 5;
                if let Err(error) = crate::remote::sync(&supervisor.core).await {
                    supervisor.core.log("error", error);
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}
