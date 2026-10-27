mod downloads;
mod gguf;
mod library;
mod monitor;
pub mod remote;
mod runner;
pub mod service;
pub mod settings;
mod template;
mod tray;

use downloads::{DownloadJob, Downloads};
use library::LocalModel;
use reqwest::Client;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;

#[derive(Clone)]
pub struct CoreState {
    pub settings: Arc<Mutex<settings::Settings>>,
    pub data_dir: PathBuf,
    pub resources: PathBuf,
    pub client: Client,
    runner: Arc<Mutex<runner::Runner>>,
    downloads: Arc<Downloads>,
    download_restore_error: Arc<Mutex<Option<String>>>,
    system: Arc<Mutex<sysinfo::System>>,
    library: Arc<Mutex<Vec<LocalModel>>>,
    tray_available: Arc<std::sync::atomic::AtomicBool>,
    library_download_count: Arc<std::sync::atomic::AtomicUsize>,
    operation_gate: Arc<Mutex<()>>,
    scan_gate: Arc<Mutex<()>>,
    runner_transition: Arc<std::sync::atomic::AtomicU8>,
    gui_save_gate: Arc<tokio::sync::Mutex<()>>,
    gui_exit_state: Arc<std::sync::atomic::AtomicU8>,
    gui_launch_start_pending: Arc<std::sync::atomic::AtomicBool>,
    gui_runner_action: Arc<std::sync::atomic::AtomicU8>,
    gui_service_uncertain: Arc<std::sync::atomic::AtomicBool>,
}
impl CoreState {
    pub fn new(data_dir: PathBuf, resources: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let settings_path = data_dir.join("settings.json");
        let mut settings = settings::load(&settings_path)?;
        apply_startup_policy(&mut settings);
        let default = settings::Settings::default().download_directory;
        if settings.download_directory == default {
            std::fs::create_dir_all(&default)
                .map_err(|e| format!("Cannot create the default model folder: {e}"))?;
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("Llama-Deck/", env!("CARGO_PKG_VERSION")))
            .https_only(false)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("Too many redirects")
                } else if attempt.url().scheme() != "https" {
                    attempt.error("Model downloads require HTTPS redirects")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            settings: Arc::new(Mutex::new(settings)),
            data_dir,
            resources,
            client,
            runner: Arc::new(Mutex::new(runner::Runner::default())),
            downloads: Arc::new(Downloads::default()),
            download_restore_error: Arc::new(Mutex::new(None)),
            system: Arc::new(Mutex::new(sysinfo::System::new())),
            library: Arc::new(Mutex::new(vec![])),
            tray_available: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            library_download_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            operation_gate: Arc::new(Mutex::new(())),
            scan_gate: Arc::new(Mutex::new(())),
            runner_transition: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_save_gate: Arc::new(tokio::sync::Mutex::new(())),
            gui_exit_state: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_launch_start_pending: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            gui_runner_action: Arc::new(std::sync::atomic::AtomicU8::new(0)),
            gui_service_uncertain: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        })
    }
    pub fn settings_snapshot(&self) -> Result<settings::Settings, String> {
        Ok(self
            .settings
            .lock()
            .map_err(|_| "Settings state unavailable")?
            .clone())
    }
    fn adopt_settings(&self, saved: settings::Settings) -> Result<(), String> {
        let previous = self.settings_snapshot()?;
        *self
            .settings
            .lock()
            .map_err(|_| "Settings state unavailable")? = saved.clone();
        let mut library = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?;
        if previous.model_directories != saved.model_directories {
            library.clear();
        } else {
            let exposed: std::collections::HashSet<_> = saved
                .effective_profiles()
                .into_iter()
                .filter(|profile| profile.enabled)
                .map(|profile| profile.model_path)
                .collect();
            for model in library.iter_mut() {
                model.exposed = exposed.contains(&model.path);
            }
        }
        Ok(())
    }
    pub fn endpoint(&self) -> Result<String, String> {
        let mut runner = self.runner.lock().map_err(|_| "Runner state unavailable")?;
        if !runner.running() {
            return Err("Start the Llama Deck runner first".into());
        }
        runner
            .endpoint
            .clone()
            .ok_or("Runner has no endpoint".into())
    }
    pub fn is_runner_running(&self) -> bool {
        self.runner.lock().map(|mut r| r.running()).unwrap_or(false)
    }
    pub(crate) async fn runner_status(&self) -> tray::Status {
        use tray::{Phase, Status};
        let transition = self
            .runner_transition
            .load(std::sync::atomic::Ordering::Acquire);
        if transition != 0 {
            return Status {
                active: true,
                phase: if transition == 1 {
                    Phase::Starting
                } else {
                    Phase::Stopping
                },
            };
        }
        let (active, endpoint, error) = match self.runner.lock() {
            Ok(mut runner) => (
                runner.running(),
                runner.endpoint.clone(),
                runner.last_error.is_some(),
            ),
            Err(_) => {
                return Status {
                    active: false,
                    phase: Phase::Error,
                }
            }
        };
        let phase = if active {
            match endpoint {
                Some(endpoint) => match self
                    .client
                    .get(format!("{endpoint}/health"))
                    .timeout(Duration::from_secs(1))
                    .send()
                    .await
                {
                    Ok(response) if response.status().is_success() => Phase::Ready,
                    Ok(response) if response.status().as_u16() != 503 => Phase::Error,
                    _ => Phase::Starting,
                },
                None => Phase::Starting,
            }
        } else if error {
            Phase::Error
        } else {
            Phase::Stopped
        };
        Status { active, phase }
    }
    pub fn start_runner(&self) -> Result<(), String> {
        self.start_runner_checked(|_| Ok(()))
    }
    fn start_desktop_runner(&self) -> Result<(), String> {
        self.start_runner_checked(|settings| {
            if settings.runner_before_login || service::daemon_available(&self.data_dir) {
                return Err("The system runner owns inference. Stop it before switching to the desktop runner.".into());
            }
            Ok(())
        })
    }
    fn start_runner_checked(
        &self,
        check: impl FnOnce(&settings::Settings) -> Result<(), String>,
    ) -> Result<(), String> {
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Runner operation unavailable")?;
        let settings = self.settings_snapshot()?;
        // Check ownership after acquiring the operation lock: a queued desktop
        // start must not outlive a completed switch to the boot service.
        check(&settings)?;
        let mut owned = {
            let mut stored = self.runner.lock().map_err(|_| "Runner state unavailable")?;
            if stored.running() {
                return Err("The managed runner is already running".into());
            }
            let owned = std::mem::take(&mut *stored);
            stored.logs = owned.logs.clone();
            owned
        };
        self.runner_transition
            .store(1, std::sync::atomic::Ordering::Release);
        let result = owned.start(&settings, &self.data_dir, &self.resources);
        if let Err(error) = &result {
            owned.last_error = Some(error.clone());
            owned.push("error", error.clone());
        }
        *self.runner.lock().map_err(|_| "Runner state unavailable")? = owned;
        self.runner_transition
            .store(0, std::sync::atomic::Ordering::Release);
        result
    }
    pub fn stop_runner(&self) -> Result<(), String> {
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Runner operation unavailable")?;
        let mut owned = {
            let mut stored = self.runner.lock().map_err(|_| "Runner state unavailable")?;
            let owned = std::mem::take(&mut *stored);
            stored.logs = owned.logs.clone();
            owned
        };
        self.runner_transition
            .store(2, std::sync::atomic::Ordering::Release);
        let result = owned.stop();
        *self.runner.lock().map_err(|_| "Runner state unavailable")? = owned;
        self.runner_transition
            .store(0, std::sync::atomic::Ordering::Release);
        result
    }
    pub fn log(&self, level: &str, message: String) {
        if let Ok(r) = self.runner.lock() {
            r.push(level, message);
        }
    }
    /// Pure core transaction, also used by the authenticated same-app daemon.
    /// Saves never traverse library roots or remove temporarily unavailable profiles.
    pub fn persist_settings(
        &self,
        mut next: settings::Settings,
    ) -> Result<settings::Settings, String> {
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        let previous = self.settings_snapshot()?;
        if next.model_profiles.is_empty() && !previous.model_profiles.is_empty() {
            next.exposed_model_paths.clear();
        }
        next.normalize_profiles();
        apply_startup_policy(&mut next);
        next.validate()?;
        if !next.download_directory.is_empty()
            && !next.model_directories.contains(&next.download_directory)
        {
            next.model_directories.push(next.download_directory.clone());
        }
        if self.is_runner_running() && runtime_settings_changed(&previous, &next) {
            return Err(
                "Stop the runner before changing exposed profiles or runtime settings".into(),
            );
        }
        settings::save(&self.data_dir.join("settings.json"), &next)?;
        self.adopt_settings(next.clone())?;
        Ok(next)
    }
    fn complete_service_removal(&self) -> Result<(), String> {
        // The stopped daemon may have saved settings after the GUI last read
        // them. Restore desktop choices saved before enabling boot startup.
        let mut saved = settings::load(&self.data_dir.join("settings.json"))?;
        saved.runner_before_login = false;
        if let Some(previous) = saved.boot_desktop_startup.take() {
            previous.restore(&mut saved);
        }
        self.persist_settings(saved).map(|_| ())
    }
    pub fn scan(&self) -> Result<Vec<LocalModel>, String> {
        let _scan = self
            .scan_gate
            .lock()
            .map_err(|_| "Scan state unavailable")?;
        let scanned_settings = self.settings_snapshot()?;
        let result = library::scan(&scanned_settings);
        for warning in result.warnings {
            self.log("warning", warning);
        }
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        let current = self.settings_snapshot()?;
        let mut stored = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?;
        if current.model_directories != scanned_settings.model_directories {
            return Ok(stored.clone());
        }
        let mut models = result.models;
        if current.effective_profiles() != scanned_settings.effective_profiles() {
            let exposed: std::collections::HashSet<_> = current
                .effective_profiles()
                .into_iter()
                .filter(|p| p.enabled)
                .map(|p| p.model_path)
                .collect();
            for model in &mut models {
                model.exposed = exposed.contains(&model.path);
            }
        }
        *stored = models.clone();
        Ok(models)
    }
    pub fn delete_model(
        &self,
        id: &str,
        expected_size: u64,
        expected_modified: Option<String>,
    ) -> Result<Value, String> {
        if !self.downloads.is_ready() {
            return Err(
                "Wait for download history to finish loading before deleting a model".into(),
            );
        }
        let _files = self.downloads.file_gate.blocking_lock();
        let _scan = self
            .scan_gate
            .lock()
            .map_err(|_| "Scan state unavailable")?;
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| "Settings operation unavailable")?;
        if self.is_runner_running() {
            return Err("Stop the runner before deleting a model".into());
        }
        let previous = self.settings_snapshot()?;
        let model = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .ok_or("The model is no longer in the library. Scan again")?;
        if !previous.model_directories.contains(&model.source_directory) {
            return Err("This model folder is no longer in the library".into());
        }
        let path = Path::new(&model.path);
        let same_file =
            |p: &str| Path::new(p) == path || Path::new(p).canonicalize().is_ok_and(|p| p == path);
        let mut next = previous.clone();
        next.model_profiles.retain(|p| {
            !same_file(&p.model_path) && !p.draft.as_ref().is_some_and(|d| same_file(&d.model_path))
        });
        next.exposed_model_paths.retain(|p| !same_file(p));
        next.validate()?;
        let affected_downloads: std::collections::HashSet<_> = self
            .downloads
            .jobs
            .lock()
            .map_err(|_| "Download state unavailable")?
            .values()
            .filter(|j| same_file(&j.destination))
            .map(|j| j.id.clone())
            .collect();
        let staged = library::StagedDeletion::prepare(&model, expected_size, &expected_modified)?;
        if let Err(error) = settings::save(&self.data_dir.join("settings.json"), &next) {
            let rollback = staged.rollback().err().unwrap_or_default();
            return Err(format!("{error}. {rollback}"));
        }
        if let Err(error) = self.adopt_settings(next.clone()) {
            let settings_error = settings::save(&self.data_dir.join("settings.json"), &previous)
                .err()
                .unwrap_or_default();
            let rollback = staged.rollback().err().unwrap_or_default();
            return Err(format!("{error}. {settings_error}. {rollback}"));
        }
        let warnings = staged.finish();
        self.library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .retain(|m| m.id != id);
        self.downloads
            .jobs
            .lock()
            .map_err(|_| "Download state unavailable")?
            .retain(|id, _| !affected_downloads.contains(id));
        if let Err(error) = self.downloads.persist() {
            self.log(
                "warning",
                format!("Model deleted, but download history could not be updated: {error}"),
            );
        }
        for warning in &warnings {
            self.log("warning", warning.clone());
        }
        Ok(
            json!({"settings":next,"models":self.library.lock().map_err(|_|"Library state unavailable")?.clone(),"warnings":warnings}),
        )
    }
    pub async fn snapshot(&self) -> Result<Value, String> {
        let settings = self.settings_snapshot()?;
        let (running, pid, endpoint, error, logs) = {
            let mut r = self.runner.lock().map_err(|_| "Runner state unavailable")?;
            let running = r.running();
            (
                running,
                r.child.as_ref().map(|c| c.id()),
                r.endpoint.clone(),
                r.last_error.clone(),
                r.logs
                    .lock()
                    .map(|v| v.iter().cloned().collect::<Vec<_>>())
                    .unwrap_or_default(),
            )
        };
        let endpoint =
            endpoint.unwrap_or_else(|| format!("http://127.0.0.1:{}", settings.api_port));
        let mut health = false;
        let mut latency = None;
        let mut models = vec![];
        let mut slots = vec![];
        let mut version = Value::Null;
        let mut metrics = json!({"generationTokensPerSecond":null,"promptTokensPerSecond":null,"requestsProcessing":null,"requestsDeferred":null,"totalGeneratedTokens":null,"source":null});
        let mut error = error;
        if running {
            let before = Instant::now();
            match self
                .client
                .get(format!("{endpoint}/health"))
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                Ok(r) => {
                    health = r.status().is_success();
                    latency = Some(before.elapsed().as_millis() as u64);
                    if !health {
                        error = Some(format!("Runner HTTP {} (may still be loading)", r.status()));
                    }
                }
                Err(e) => {
                    error = Some(format!("Runner is starting or unavailable: {e}"));
                }
            }
            if health {
                match self
                    .client
                    .get(format!("{endpoint}/models"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => {
                        if let Ok(m) = r.json::<Value>().await {
                            if let Some(data) = m["data"].as_array() {
                                for m in data {
                                    let id = m["id"].as_str().unwrap_or("unknown");
                                    let state = m["status"]["value"].as_str().unwrap_or("unknown");
                                    let profiles = settings.effective_profiles();
                                    let profile = profiles.iter().find(|p| p.api_alias == id);
                                    models.push(json!({"id":id,"name":profile.map(|p|p.name.as_str()).filter(|n|!n.is_empty()).unwrap_or(id),"path":m["path"],"state":state,"contextSize":m["meta"]["n_ctx"].as_u64().unwrap_or(profile.and_then(|p|p.context_size).unwrap_or(settings.context_size) as u64),"sizeBytes":m["meta"]["size"]}));
                                }
                            }
                        }
                    }
                    _ => {
                        error = Some("Bundled runner did not return its model catalog".into());
                    }
                }
                for m in &mut models {
                    if m["state"] != "loaded" && m["state"] != "sleeping" {
                        continue;
                    }
                    let model_id = m["id"].as_str().unwrap_or_default().to_string();
                    let id = model_id.as_str();
                    let mut sleeping = m["state"] == "sleeping";
                    let (metric_response, props_response) = tokio::join!(
                        self.client
                            .get(format!("{endpoint}/metrics"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send(),
                        self.client
                            .get(format!("{endpoint}/props"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send()
                    );
                    if let Ok(r) = metric_response {
                        if r.status().is_success() {
                            if let Ok(text) = r.text().await {
                                metrics = parse_metrics(&text);
                            }
                        }
                    }
                    if let Ok(r) = props_response {
                        if r.status().is_success() {
                            if let Ok(v) = r.json::<Value>().await {
                                sleeping = v["is_sleeping"].as_bool().unwrap_or(sleeping);
                                version = v["build_info"].clone();
                                if let Some(actual) =
                                    v["default_generation_settings"]["n_ctx"].as_u64()
                                {
                                    m["contextSize"] = json!(actual);
                                }
                            }
                        }
                    }
                    // /slots is an inference task in the pinned runtime and resets
                    // its idle timer. Only sample it while work is actually active;
                    // passive dashboard polling must allow the model to sleep.
                    if !sleeping
                        && (metrics["requestsProcessing"].as_f64().unwrap_or(0.0) > 0.0
                            || metrics["requestsDeferred"].as_f64().unwrap_or(0.0) > 0.0)
                    {
                        let slot_response = self
                            .client
                            .get(format!("{endpoint}/slots"))
                            .query(&[("model", id), ("autoload", "false")])
                            .timeout(Duration::from_secs(2))
                            .send()
                            .await;
                        if let Ok(r) = slot_response {
                            if r.status().is_success() {
                                if let Ok(v) = r.json::<Value>().await {
                                    if let Some(items) = v.as_array() {
                                        for s in items {
                                            slots.push(json!({"id":s["id"].as_u64().unwrap_or(0),"modelId":id,"state":if s["is_processing"].as_bool().unwrap_or(false){"processing"}else{"idle"},"promptTokens":s["n_prompt_tokens"].as_u64().or(s["params"]["n_prompt_tokens"].as_u64()),"generatedTokens":s["next_token"]["n_decoded"].as_u64(),"tokensPerSecond":s["timings"]["predicted_per_second"].as_f64()}));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let system_state = self.system.clone();
        let resources = self.resources.clone();
        let runtime_settings = settings.clone();
        let (system, runtime_path) = tauri::async_runtime::spawn_blocking(move || {
            let mut sys = system_state
                .lock()
                .map_err(|_| "System telemetry unavailable")?;
            let system = monitor::sample(&mut sys);
            let path = runner::resolve_binary(&runtime_settings, &resources)
                .ok()
                .map(|p| p.to_string_lossy().to_string());
            Ok::<_, String>((system, path))
        })
        .await
        .map_err(|e| e.to_string())??;
        let gpu=system["gpus"].as_array().and_then(|a|a.iter().max_by_key(|g|g["memoryTotalBytes"].as_u64().unwrap_or(0))).map(|g|json!({"name":g["name"],"usagePercent":g["utilizationPercent"],"memoryUsedBytes":g["memoryUsedBytes"],"memoryTotalBytes":g["memoryTotalBytes"],"temperatureC":g["temperatureCelsius"],"powerWatts":null}));
        let (downloads, library) = self.file_snapshot()?;
        Ok(
            json!({"timestamp":chrono::Utc::now().to_rfc3339(),"runner":{"active":running || self.runner_transition.load(std::sync::atomic::Ordering::Acquire) != 0,"state":match self.runner_transition.load(std::sync::atomic::Ordering::Acquire){1=>"starting",2=>"stopping",_=>if health{"ready"}else if running{"starting"}else if error.is_some(){"error"}else{"stopped"}},"endpoint":format!("{endpoint}/v1"),"version":version.as_str(),"pid":pid,"latencyMs":latency,"error":error,"runtimePath":runtime_path},"system":{"hostname":system["hostname"].as_str().unwrap_or("This computer"),"os":system["os"].as_str().unwrap_or(std::env::consts::OS),"cpuName":system["cpuName"],"cpuPercent":system["cpuPercent"],"memoryUsedBytes":system["memoryUsedBytes"],"memoryTotalBytes":system["memoryTotalBytes"],"gpu":gpu},"models":models,"slots":slots,"metrics":metrics,"downloads":downloads,"downloadQueueReady":self.downloads.is_ready(),"downloadQueueError":self.download_restore_error.lock().ok().and_then(|error| error.clone()),"library":library,"logs":logs}),
        )
    }
    fn file_snapshot(&self) -> Result<(Vec<DownloadJob>, Vec<LocalModel>), String> {
        let downloads = self
            .downloads
            .jobs
            .lock()
            .map_err(|_| "Download state unavailable")?
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let completed = downloads.iter().filter(|j| j.status == "completed").count();
        if self
            .library_download_count
            .swap(completed, std::sync::atomic::Ordering::Relaxed)
            != completed
        {
            let state = self.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = state.scan();
            });
        }
        let library = self
            .library
            .lock()
            .map_err(|_| "Library state unavailable")?
            .clone();
        Ok((downloads, library))
    }
    fn merge_desktop_files(&self, snapshot: &mut Value) -> Result<(), String> {
        // Downloads belong to the visible app, so stopping inference cannot
        // cancel a model download or discard its progress/history.
        let (downloads, library) = self.file_snapshot()?;
        snapshot["downloads"] = json!(downloads);
        snapshot["downloadQueueReady"] = json!(self.downloads.is_ready());
        snapshot["downloadQueueError"] = json!(self
            .download_restore_error
            .lock()
            .ok()
            .and_then(|error| error.clone()));
        snapshot["library"] = json!(library);
        let runner = self.runner.lock().map_err(|_| "Runner state unavailable")?;
        let local_logs = runner.logs.lock().map_err(|_| "Runner logs unavailable")?;
        if let Some(logs) = snapshot["logs"].as_array_mut() {
            logs.extend(local_logs.iter().map(|entry| json!(entry)));
            logs.sort_by(|left, right| {
                left["timestamp"].as_str().cmp(&right["timestamp"].as_str())
            });
            if logs.len() > 1000 {
                logs.drain(..logs.len() - 1000);
            }
        }
        Ok(())
    }
}
fn apply_startup_policy(settings: &mut settings::Settings) {
    if settings.runner_before_login {
        settings.app_autostart = true;
        settings.start_minimized = true;
        settings.runner_autostart = true;
        settings.close_to_tray = true;
    } else {
        settings.start_minimized &= settings.app_autostart;
    }
}

async fn stop_owned_runner(state: CoreState) -> Result<(), String> {
    let was_service = service::daemon_available(&state.data_dir);
    service::stop(state.clone()).await?;
    if was_service {
        // The runner service has gone away. The visible desktop now owns the
        // stopped state and must retain its saved profiles and model library.
        let owner = state.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut saved = settings::load(&owner.data_dir.join("settings.json"))?;
            apply_startup_policy(&mut saved);
            owner.adopt_settings(saved)?;
            let _ = owner.scan()?;
            Ok::<_, String>(())
        })
        .await
        .map_err(|e| e.to_string())??;
    }
    Ok(())
}

fn request_app_quit(app: tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    let state = app.state::<CoreState>().inner().clone();
    state
        .gui_launch_start_pending
        .store(false, Ordering::Release);
    if state
        .gui_exit_state
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let active = state.downloads.active_count().unwrap_or(0);
    if active > 0 {
        let message = if active == 1 {
            "A download is still in progress. Pause it and quit? You can resume it from Discover after reopening Llama Deck.".into()
        } else {
            format!("{active} downloads are still in progress. Pause them and quit? You can resume them from Discover after reopening Llama Deck.")
        };
        let callback_app = app.clone();
        app.dialog()
            .message(message)
            .title("Pause downloads and quit?")
            .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(
                "Pause and quit".into(),
                "Cancel".into(),
            ))
            .show(move |confirmed| {
                if confirmed {
                    finish_app_quit(callback_app, state);
                } else {
                    state.gui_exit_state.store(0, Ordering::Release);
                }
            });
    } else {
        finish_app_quit(app, state);
    }
}

fn finish_app_quit(app: tauri::AppHandle, state: CoreState) {
    use std::sync::atomic::Ordering;
    tauri::async_runtime::spawn(async move {
        let _operation = state.gui_save_gate.lock().await;
        let result = async {
            state.downloads.prepare_close().await?;
            stop_owned_runner(state.clone()).await
        }
        .await;
        match result {
            Ok(()) => {
                state.gui_exit_state.store(2, Ordering::Release);
                app.exit(0);
            }
            Err(error) => {
                state.downloads.cancel_close();
                state.gui_exit_state.store(0, Ordering::Release);
                state.log("error", format!("Could not quit: {error}"));
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
                app.dialog()
                    .message(format!(
                        "Downloads could not be saved or the runner could not be stopped. Llama Deck will stay open.\n\n{error}"
                    ))
                    .title("Could not quit Llama Deck")
                    .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                    .show(|_| {});
            }
        }
    });
}

fn runtime_settings_changed(old: &settings::Settings, new: &settings::Settings) -> bool {
    old.model_idle_timeout_seconds != new.model_idle_timeout_seconds
        || old.api_port != new.api_port
        || old.runner_path != new.runner_path
        || old.context_size != new.context_size
        || old.gpu_layers != new.gpu_layers
        || old.device != new.device
        || old.amd_vulkan_workaround != new.amd_vulkan_workaround
        || old.effective_profiles() != new.effective_profiles()
}
fn login_startup_change(
    old: &settings::Settings,
    new: &settings::Settings,
    development: bool,
) -> Result<Option<bool>, String> {
    if old.app_autostart == new.app_autostart {
        return Ok(None);
    }
    if development {
        return Err("Login startup requires a stable native build; the development UI needs its Vite server. Build with `tauri build --no-bundle` and change login startup from that build".into());
    }
    Ok(Some(new.app_autostart))
}
fn parse_metrics(text: &str) -> Value {
    let mut values = std::collections::HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split_whitespace();
        if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            if !k.contains('{') {
                if let Ok(n) = v.parse::<f64>() {
                    if n.is_finite() {
                        values.insert(k, n);
                    }
                }
            }
        }
    }
    json!({"generationTokensPerSecond":values.get("llamacpp:predicted_tokens_seconds"),"promptTokensPerSecond":values.get("llamacpp:prompt_tokens_seconds"),"requestsProcessing":values.get("llamacpp:requests_processing"),"requestsDeferred":values.get("llamacpp:requests_deferred"),"totalGeneratedTokens":values.get("llamacpp:tokens_predicted_total"),"source":if values.is_empty(){None}else{Some("llama.cpp /metrics; cumulative averages")}})
}

#[tauri::command]
async fn get_settings(state: State<'_, CoreState>) -> Result<settings::Settings, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_settings", json!({})).await {
        let mut saved: settings::Settings = result?;
        apply_startup_policy(&mut saved);
        state.adopt_settings(saved.clone())?;
        return Ok(saved);
    }
    state.settings_snapshot()
}
#[tauri::command]
async fn save_settings(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    mut settings: settings::Settings,
) -> Result<settings::Settings, String> {
    let state = state.inner().clone();
    let _save = state.gui_save_gate.lock().await;
    let previous = match service::forward::<Value>(&state.data_dir, "get_settings", json!({})).await
    {
        // Verify the service's write schema before changing OS login startup.
        Some(result) => service::settings_for_write(result?)?,
        None => state.settings_snapshot()?,
    };
    // Boot startup is applied by its own immediate OS transaction, never by
    // saving an unrelated draft captured before that transaction completed.
    settings.runner_before_login = previous.runner_before_login;
    settings.boot_desktop_startup = previous.boot_desktop_startup.clone();
    apply_startup_policy(&mut settings);
    let startup_change = login_startup_change(&previous, &settings, cfg!(debug_assertions))?;
    if let Some(enable) = startup_change {
        let app_update = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if enable {
                app_update.autolaunch().enable()
            } else {
                app_update.autolaunch().disable()
            }
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Could not update login startup: {e}"))?;
    }
    let mut local = true;
    let result = if let Some(result) = service::forward(
        &state.data_dir,
        "save_settings",
        json!({"settings":settings}),
    )
    .await
    {
        local = false;
        result
    } else {
        let owned = state.clone();
        tauri::async_runtime::spawn_blocking(move || owned.persist_settings(settings))
            .await
            .map_err(|e| e.to_string())?
    };
    if result.is_err() && startup_change.is_some() {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = if previous.app_autostart {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            };
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    if let Ok(saved) = &result {
        // A service owns persistence, but local window/startup behavior still
        // reads this desktop cache. Reconcile it without a second disk write.
        state.adopt_settings(saved.clone())?;
    }
    if local && result.is_ok() {
        if let Err(error) = remote::sync(&state).await {
            state.log("error", error);
        }
    }
    result
}
#[tauri::command]
async fn get_snapshot(state: State<'_, CoreState>) -> Result<Value, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_snapshot", json!({})).await {
        let mut snapshot: Value = result?;
        state.merge_desktop_files(&mut snapshot)?;
        return Ok(snapshot);
    }
    state.snapshot().await
}
#[tauri::command]
async fn scan_models(state: State<'_, CoreState>) -> Result<Vec<LocalModel>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.scan())
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn delete_model(
    state: State<'_, CoreState>,
    id: String,
    expected_size_bytes: u64,
    expected_modified_at: Option<String>,
) -> Result<Value, String> {
    let _action = RunnerAction::begin(&state, false)?;
    if service::daemon_available(&state.data_dir) {
        return Err("Stop the runner before deleting a model".into());
    }
    let owned = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        owned.delete_model(&id, expected_size_bytes, expected_modified_at)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn choose_directories(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .set_title("Choose model folders")
            .blocking_pick_folders()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn choose_gguf_file(app: tauri::AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(app
            .dialog()
            .file()
            .add_filter("GGUF model", &["gguf"])
            .blocking_pick_file()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn start_runner(state: State<'_, CoreState>) -> Result<(), String> {
    change_runner(state.inner().clone(), true).await
}
#[tauri::command]
async fn stop_runner(state: State<'_, CoreState>) -> Result<(), String> {
    change_runner(state.inner().clone(), false).await
}
async fn change_runner(state: CoreState, start: bool) -> Result<(), String> {
    state
        .gui_launch_start_pending
        .store(false, std::sync::atomic::Ordering::Release);
    let _action = RunnerAction::begin(&state, start)?;
    let _operation = state.gui_save_gate.lock().await;
    execute_runner_action(&state, start).await
}
fn take_pending_launch_start(state: &CoreState) -> bool {
    state
        .gui_launch_start_pending
        .swap(false, std::sync::atomic::Ordering::AcqRel)
        && state
            .gui_exit_state
            .load(std::sync::atomic::Ordering::Acquire)
            == 0
}
async fn run_runner_action(state: &CoreState, start: bool) -> Result<(), String> {
    let _action = RunnerAction::begin(state, start)?;
    execute_runner_action(state, start).await
}
struct RunnerAction(Arc<std::sync::atomic::AtomicU8>);
impl RunnerAction {
    fn begin(state: &CoreState, start: bool) -> Result<Self, String> {
        state
            .gui_runner_action
            .compare_exchange(
                0,
                if start { 1 } else { 2 },
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .map_err(|_| "A runner operation is already in progress")?;
        Ok(Self(state.gui_runner_action.clone()))
    }
}
impl Drop for RunnerAction {
    fn drop(&mut self) {
        self.0.store(0, std::sync::atomic::Ordering::Release);
    }
}
async fn execute_runner_action(state: &CoreState, start: bool) -> Result<(), String> {
    if start
        && state
            .gui_exit_state
            .load(std::sync::atomic::Ordering::Acquire)
            != 0
    {
        return Err("Llama Deck is stopping the runner before quitting".into());
    }
    if start {
        service::start(state.clone()).await
    } else {
        stop_owned_runner(state.clone()).await
    }
}
#[tauri::command]
async fn get_remote_access(state: State<'_, CoreState>) -> Result<remote::RemoteStatus, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_remote_access", json!({})).await {
        return result;
    }
    Ok(remote::status(&state).await)
}
#[tauri::command]
async fn get_lan_access(state: State<'_, CoreState>) -> Result<remote::LanStatus, String> {
    if let Some(result) = service::forward(&state.data_dir, "get_lan_access", json!({})).await {
        return result;
    }
    Ok(remote::lan_status(&state).await)
}
#[tauri::command]
async fn check_remote_access(
    state: State<'_, CoreState>,
    transport: String,
) -> Result<remote::RemoteHealthCheck, String> {
    if let Some(result) = service::forward(
        &state.data_dir,
        "check_remote_access",
        json!({"transport":transport}),
    )
    .await
    {
        return result;
    }
    remote::check(&state, &transport).await
}
#[tauri::command]
async fn inspect_repository_file(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<Value, String> {
    downloads::inspect_repository_file(&state.client, &repo, &file, &revision).await
}
#[tauri::command]
async fn reveal_remote_key(state: State<'_, CoreState>) -> Result<String, String> {
    if let Some(result) = service::forward(&state.data_dir, "reveal_remote_key", json!({})).await {
        return result;
    }
    remote::reveal_key(&state).await
}
#[tauri::command]
async fn rotate_remote_key(state: State<'_, CoreState>) -> Result<String, String> {
    if let Some(result) = service::forward(&state.data_dir, "rotate_remote_key", json!({})).await {
        return result;
    }
    remote::rotate_key(&state).await
}
#[tauri::command]
async fn system_service_status(
    state: State<'_, CoreState>,
) -> Result<service::SystemServiceStatus, String> {
    Ok(service::status(&state).await)
}
async fn set_login_startup(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if app
            .autolaunch()
            .is_enabled()
            .map_err(|error| error.to_string())?
            != enabled
        {
            if enabled {
                app.autolaunch().enable()
            } else {
                app.autolaunch().disable()
            }
            .map_err(|error| format!("Could not update app login startup: {error}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
}

async fn remove_boot_service(
    app: tauri::AppHandle,
    state: CoreState,
) -> Result<service::SystemServiceStatus, String> {
    service::require_stopped(&state).await?;
    let mut status = service::remove(state.clone())
        .await
        .map_err(|error| error.message)?;
    let owner = state.clone();
    if let Err(error) =
        tauri::async_runtime::spawn_blocking(move || owner.complete_service_removal())
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result)
    {
        // Native removal is committed. Keep ordinary mode reflected in memory;
        // never silently reinstall it because a later preferences write failed.
        let mut settings = state.settings_snapshot()?;
        settings.runner_before_login = false;
        if let Some(previous) = settings.boot_desktop_startup.take() {
            previous.restore(&mut settings);
        }
        state.adopt_settings(settings)?;
        let warning = format!("The system service was removed, but startup preferences could not be saved: {error}. Save Settings before closing the app.");
        state.log("warning", warning.clone());
        status.warning = Some(match status.warning {
            Some(previous) => format!("{previous}. {warning}"),
            None => warning,
        });
    }
    if let Err(error) = set_login_startup(app, state.settings_snapshot()?.app_autostart).await {
        let warning = format!("The system service was removed, but the app's login entry could not be reconciled: {error}");
        status.warning = Some(match status.warning {
            Some(prior) => format!("{prior}. {warning}"),
            None => warning,
        });
    }
    Ok(status)
}

#[tauri::command]
async fn uninstall_runner_service(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<service::SystemServiceStatus, String> {
    let state = state.inner().clone();
    let _action = RunnerAction::begin(&state, false)?;
    let _operation = state.gui_save_gate.lock().await;
    state
        .gui_launch_start_pending
        .store(false, std::sync::atomic::Ordering::Release);
    remove_boot_service(app, state.clone()).await
}

#[tauri::command]
async fn install_system_service(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    enabled: bool,
) -> Result<service::SystemServiceStatus, String> {
    let state = state.inner().clone();
    let _action = RunnerAction::begin(&state, false)?;
    let _operation = state.gui_save_gate.lock().await;
    state
        .gui_launch_start_pending
        .store(false, std::sync::atomic::Ordering::Release);
    service::require_stopped(&state).await?;
    if !enabled {
        return remove_boot_service(app, state.clone()).await;
    }

    let previous = state.settings_snapshot()?;
    let mut next = previous.clone();
    if !previous.runner_before_login && next.boot_desktop_startup.is_none() {
        next.boot_desktop_startup = Some(settings::DesktopStartup::capture(&previous));
    }
    next.runner_before_login = true;
    apply_startup_policy(&mut next);
    let startup_change = login_startup_change(&previous, &next, cfg!(debug_assertions))?;
    let handle = app.clone();
    let login_was_enabled =
        tauri::async_runtime::spawn_blocking(move || handle.autolaunch().is_enabled())
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?;
    if let Some(enable) = startup_change {
        set_login_startup(app.clone(), enable).await?;
    }

    // Save the user's ordinary startup choices before native setup reconciles
    // its own boot flag. The native transaction still owns applying that flag.
    let mut staged = previous.clone();
    staged.boot_desktop_startup = next.boot_desktop_startup;
    let owner = state.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || owner.persist_settings(staged))
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result)
    {
        Ok(_) => service::install(state.clone(), true).await,
        Err(error) => Err(error),
    };
    if let Err(failure) = result {
        let uncertain = state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire);
        let native = service::system_status(&state.data_dir).await;
        if !uncertain && !native.enabled {
            let owner = state.clone();
            if let Err(error) =
                tauri::async_runtime::spawn_blocking(move || owner.persist_settings(previous))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result)
            {
                return Err(format!(
                    "{failure}. Could not restore desktop preferences: {error}"
                ));
            }
        }
        let restore_login = if uncertain || native.enabled {
            state.settings_snapshot()?.app_autostart
        } else {
            login_was_enabled
        };
        if let Err(error) = set_login_startup(app, restore_login).await {
            return Err(format!(
                "{failure}. Could not restore app login startup: {error}"
            ));
        }
        return Err(failure);
    }
    result
}
#[tauri::command]
async fn search_models(
    state: State<'_, CoreState>,
    query: String,
    cursor: Option<String>,
) -> Result<Value, String> {
    downloads::search(&state.client, &query, cursor.as_deref()).await
}
#[tauri::command]
async fn list_repository_files(state: State<'_, CoreState>, repo: String) -> Result<Value, String> {
    let mut files = downloads::repository(&state.client, &repo, None).await?["files"].clone();
    let settings = state.settings_snapshot()?;
    let models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    library::annotate_downloads(
        &mut files,
        &models,
        Path::new(&settings.download_directory),
        &repo,
    );
    Ok(files)
}
#[tauri::command]
async fn start_download(
    state: State<'_, CoreState>,
    repo: String,
    file: String,
    revision: String,
) -> Result<DownloadJob, String> {
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("Llama Deck is preparing to quit".into());
    }
    let directory = state.settings_snapshot()?.download_directory;
    if directory.is_empty() {
        return Err("Choose a download folder in Settings first".into());
    }
    let local_models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    downloads::start(
        state.downloads.clone(),
        state.client.clone(),
        PathBuf::from(directory),
        repo,
        file,
        revision,
        local_models,
    )
    .await
}
#[tauri::command]
async fn cancel_download(state: State<'_, CoreState>, id: String) -> Result<(), String> {
    state.downloads.pause(&id).await
}
#[tauri::command]
async fn resume_download(state: State<'_, CoreState>, id: String) -> Result<DownloadJob, String> {
    if state
        .gui_exit_state
        .load(std::sync::atomic::Ordering::Acquire)
        != 0
    {
        return Err("Llama Deck is preparing to quit".into());
    }
    let models = state
        .library
        .lock()
        .map_err(|_| "Library state unavailable")?
        .clone();
    downloads::resume(state.downloads.clone(), state.client.clone(), id, models).await
}

pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--autostart"])
                .build(),
        )
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            let resources = app.path().resource_dir()?;
            let mut state = CoreState::new(data, resources).map_err(std::io::Error::other)?;
            // The visible desktop owns the queue. Headless CoreState instances
            // keep a nonpersistent Downloads value and never overwrite its journal.
            state.downloads = Arc::new(Downloads::pending(&state.data_dir));
            let restore_state = state.clone();
            tauri::async_runtime::spawn(async move {
                let directory = restore_state.data_dir.clone();
                let loaded =
                    tauri::async_runtime::spawn_blocking(move || Downloads::load(&directory))
                        .await
                        .map_err(|error| error.to_string())
                        .and_then(|result| result);
                let result = loaded.and_then(|loaded| {
                    if let Some(warning) = &loaded.restore_warning {
                        restore_state.log("warning", warning.clone());
                    }
                    restore_state.downloads.restore_into(loaded)
                });
                if let Err(error) = result {
                    restore_state.log("error", error.clone());
                    if let Ok(mut stored) = restore_state.download_restore_error.lock() {
                        *stored = Some(error);
                    }
                }
            });
            let settings = state.settings_snapshot().map_err(std::io::Error::other)?;
            app.manage(state.clone());
            let startup_state = state.clone();
            let login = std::env::args().any(|a| a == "--autostart");
            let start_on_launch = settings.runner_autostart && (!login || settings.app_autostart);
            state
                .gui_launch_start_pending
                .store(start_on_launch, std::sync::atomic::Ordering::Release);
            if !cfg!(debug_assertions) && !settings.app_autostart {
                // Migrate entries created by the old app||runner policy without
                // registering this executable or touching a development launch.
                let owner = state.clone();
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let _operation = owner.gui_save_gate.lock().await;
                    if owner
                        .settings_snapshot()
                        .is_ok_and(|settings| !settings.app_autostart)
                    {
                        let result = tauri::async_runtime::spawn_blocking(move || {
                            if handle.autolaunch().is_enabled()? {
                                handle.autolaunch().disable()
                            } else {
                                Ok(())
                            }
                        })
                        .await;
                        match result {
                            Ok(Err(error)) => owner.log(
                                "error",
                                format!("Could not remove obsolete login startup: {error}"),
                            ),
                            Err(error) => owner.log("error", error.to_string()),
                            _ => {}
                        }
                    }
                });
            }
            let daemon = service::daemon_available(&state.data_dir);
            let startup_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let owned = startup_state.clone();
                let result = tauri::async_runtime::spawn_blocking(move || {
                    let _ = owned.scan();
                    Ok::<_, String>(())
                })
                .await;
                match result {
                    Ok(Err(error)) => startup_state.log("error", error),
                    Err(error) => startup_state.log("error", error.to_string()),
                    _ => {}
                }
                let integration = service::status(&startup_state).await;
                if startup_state
                    .settings_snapshot()
                    .is_ok_and(|settings| settings.runner_before_login)
                    && (!integration.installed || !integration.control_ready)
                {
                    startup_state
                        .gui_launch_start_pending
                        .store(false, std::sync::atomic::Ordering::Release);
                    // Show a boot-service error without blocking ordinary app features.
                    if let Some(window) = startup_handle.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                    return;
                }
                if daemon {
                    startup_state
                        .gui_launch_start_pending
                        .store(false, std::sync::atomic::Ordering::Release);
                    return;
                }
                if start_on_launch {
                    let _operation = startup_state.gui_save_gate.lock().await;
                    if take_pending_launch_start(&startup_state) {
                        if let Err(error) = run_runner_action(&startup_state, true).await {
                            startup_state.log("error", error);
                        }
                    }
                }
            });
            let tray_ok = match tray::install(app, state.clone()) {
                Ok(()) => true,
                Err(error) => {
                    state.log(
                        "warning",
                        format!("Tray unavailable; window will remain visible: {error}"),
                    );
                    false
                }
            };
            app.state::<CoreState>()
                .tray_available
                .store(tray_ok, std::sync::atomic::Ordering::Relaxed);
            if tray_ok && login && (settings.start_minimized || !settings.app_autostart) {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<CoreState>();
                let tray = state
                    .settings_snapshot()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(false);
                if tray
                    && state
                        .tray_available
                        .load(std::sync::atomic::Ordering::Relaxed)
                {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    api.prevent_close();
                    request_app_quit(app.clone());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            get_snapshot,
            scan_models,
            delete_model,
            choose_directories,
            choose_gguf_file,
            start_runner,
            stop_runner,
            search_models,
            list_repository_files,
            start_download,
            cancel_download,
            resume_download,
            get_remote_access,
            get_lan_access,
            check_remote_access,
            inspect_repository_file,
            reveal_remote_key,
            rotate_remote_key,
            system_service_status,
            uninstall_runner_service,
            install_system_service
        ]);
    let app = builder
        .build(tauri::generate_context!())
        .expect("Could not start Llama Deck");
    app.run(|app, event| match event {
        tauri::RunEvent::ExitRequested { api, .. } => {
            if app
                .state::<CoreState>()
                .gui_exit_state
                .load(std::sync::atomic::Ordering::Acquire)
                != 2
            {
                api.prevent_exit();
                request_app_quit(app.clone());
            }
        }
        tauri::RunEvent::Exit => {
            let _ = app.state::<CoreState>().stop_runner();
        }
        _ => {}
    });
}

#[cfg(test)]
mod core_tests {
    use super::*;

    #[test]
    fn service_removal_preserves_latest_data_and_restores_desktop_startup_choices() {
        let root =
            std::env::temp_dir().join(format!("ld-remove-settings-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
        let mut before = state.settings_snapshot().unwrap();
        before.boot_desktop_startup = Some(settings::DesktopStartup::capture(&before));
        before.runner_before_login = true;
        let before = state.persist_settings(before).unwrap();
        let mut daemon_saved = before.clone();
        daemon_saved.context_size = 8192;
        daemon_saved.lan_access.enabled = true;
        settings::save(&root.join("settings.json"), &daemon_saved).unwrap();
        state.complete_service_removal().unwrap();
        let mut expected = daemon_saved;
        expected.runner_before_login = false;
        expected.app_autostart = false;
        expected.runner_autostart = false;
        expected.start_minimized = false;
        expected.boot_desktop_startup = None;
        assert!(expected.close_to_tray);
        assert_eq!(state.settings_snapshot().unwrap(), expected);
        assert_eq!(
            settings::load(&root.join("settings.json")).unwrap(),
            expected
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_service_removal_preserves_existing_desktop_choices() {
        let root = std::env::temp_dir().join(format!("ld-remove-legacy-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
        let mut previous = state.settings_snapshot().unwrap();
        previous.app_autostart = true;
        previous.runner_autostart = true;
        let saved = state.persist_settings(previous).unwrap();
        state.complete_service_removal().unwrap();
        assert_eq!(state.settings_snapshot().unwrap(), saved);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_runner_starts_without_system_setup_and_blocks_live_mode_changes() {
        use std::os::unix::fs::PermissionsExt;
        tauri::async_runtime::block_on(async {
            let _isolation = remote::TEST_GATEWAY_LOCK.lock().await;
            let root =
                std::env::temp_dir().join(format!("ld-desktop-runner-{}", uuid::Uuid::new_v4()));
            let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
            let binary = root.join("fake bundled runtime");
            std::fs::write(&binary, "#!/bin/sh\nexec sleep 60\n").unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let model = root.join("model.gguf");
            let mut header = b"GGUF".to_vec();
            header.extend(3u32.to_le_bytes());
            header.extend(0u64.to_le_bytes());
            header.extend(0u64.to_le_bytes());
            std::fs::write(&model, header).unwrap();
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let configuration = settings::Settings {
                api_port: port,
                runner_path: binary.to_string_lossy().into_owned(),
                model_directories: vec![root.to_string_lossy().into_owned()],
                download_directory: root.join("models").to_string_lossy().into_owned(),
                exposed_model_paths: vec![model.to_string_lossy().into_owned()],
                ..Default::default()
            };
            state.persist_settings(configuration).unwrap();
            let desktop = service::SystemServiceStatus {
                supported: false,
                setup_required: false,
                installed: false,
                control_ready: false,
                enabled: false,
                active: false,
                mode: "desktop".into(),
                reason: None,
                warning: None,
            };
            service::start_with_status(state.clone(), desktop.clone())
                .await
                .unwrap();
            assert!(state.is_runner_running());
            for enabled in [true, false] {
                let error = service::install(state.clone(), enabled).await.unwrap_err();
                assert!(error.contains("Stop the runner"), "{error}");
            }
            assert!(
                !root.join("data/service").exists(),
                "ordinary Start must not stage/install OS helpers"
            );
            run_runner_action(&state, false).await.unwrap();
            assert!(!state.is_runner_running());
            service::start_with_status(state.clone(), desktop)
                .await
                .unwrap();
            run_runner_action(&state, false).await.unwrap();
            assert!(model.exists());
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn uncertain_service_removal_blocks_start_without_installing_or_running_anything() {
        tauri::async_runtime::block_on(async {
            let root =
                std::env::temp_dir().join(format!("ld-remove-uncertain-{}", uuid::Uuid::new_v4()));
            let state = CoreState::new(root.clone(), root.join("resources")).unwrap();
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
            let error = service::start(state.clone()).await.unwrap_err();
            assert!(error.contains("could not be confirmed"), "{error}");
            assert!(!state.is_runner_running());
            assert!(!root.join("service/install-system-service.sh").exists());
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn deleting_a_model_removes_primary_and_draft_profiles_and_rolls_back_on_save_failure() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-delete-core-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let models = root.join("models");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&models).unwrap();
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        let path = models.join("main.gguf");
        std::fs::write(&path, &header).unwrap();
        let other = models.join("other.gguf");
        std::fs::write(&other, &header).unwrap();
        let path = path.canonicalize().unwrap().to_string_lossy().to_string();
        let other = other.canonicalize().unwrap().to_string_lossy().to_string();
        let settings = settings::Settings {
            model_directories: vec![models.to_string_lossy().into()],
            download_directory: models.to_string_lossy().into(),
            model_profiles: vec![
                settings::ModelProfile {
                    id: "main".into(),
                    api_alias: "main".into(),
                    model_path: path.clone(),
                    ..Default::default()
                },
                settings::ModelProfile {
                    id: "other".into(),
                    api_alias: "other".into(),
                    model_path: other.clone(),
                    draft: Some(settings::DraftProfile {
                        model_path: path.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                settings::ModelProfile {
                    id: "keep".into(),
                    api_alias: "keep".into(),
                    model_path: other,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        settings::save(&data.join("settings.json"), &settings).unwrap();
        let state = CoreState::new(data.clone(), root.join("resources")).unwrap();
        let model = state
            .scan()
            .unwrap()
            .into_iter()
            .find(|m| m.path == path)
            .unwrap();
        assert!(state
            .delete_model("unknown", model.size_bytes, model.modified_at.clone())
            .is_err());
        std::fs::remove_file(data.join("settings.json")).unwrap();
        std::fs::create_dir(data.join("settings.json")).unwrap();
        assert!(state
            .delete_model(&model.id, model.size_bytes, model.modified_at.clone())
            .is_err());
        assert!(Path::new(&path).is_file());
        assert_eq!(state.settings_snapshot().unwrap().model_profiles.len(), 3);
        std::fs::remove_dir(data.join("settings.json")).unwrap();
        let result = state
            .delete_model(&model.id, model.size_bytes, model.modified_at)
            .unwrap();
        assert!(!Path::new(&path).exists());
        assert_eq!(result["models"].as_array().unwrap().len(), 1);
        assert_eq!(
            settings::load(&data.join("settings.json"))
                .unwrap()
                .model_profiles[0]
                .id,
            "keep"
        );
        assert_eq!(state.settings_snapshot().unwrap().model_profiles.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn source_profile_saves_preserve_native_login_registration() {
        let previous = settings::Settings {
            app_autostart: true,
            runner_autostart: true,
            ..settings::Settings::default()
        };
        let mut next = previous.clone();
        next.context_size = 65536;
        next.runner_before_login = true;
        next.runner_autostart = false;
        assert_eq!(login_startup_change(&previous, &next, true).unwrap(), None);
        assert_eq!(login_startup_change(&previous, &next, false).unwrap(), None);
        next.app_autostart = false;
        let error = login_startup_change(&previous, &next, true).unwrap_err();
        assert!(error.contains("stable native build"), "{error}");
        assert_eq!(
            login_startup_change(&previous, &next, false).unwrap(),
            Some(false)
        );
        next.runner_autostart = false;
        assert!(login_startup_change(&previous, &next, true).is_err());
        assert!(login_startup_change(&next, &previous, true).is_err());
        assert_eq!(
            login_startup_change(&previous, &next, false).unwrap(),
            Some(false)
        );
        let mut with_runner = next.clone();
        with_runner.runner_autostart = true;
        assert_eq!(
            login_startup_change(&next, &with_runner, true).unwrap(),
            None
        );
        assert_eq!(
            login_startup_change(&next, &with_runner, false).unwrap(),
            None
        );
    }

    #[test]
    fn before_login_startup_immediately_forces_dependencies_and_off_restores_editability() {
        let root = std::env::temp_dir().join(format!(
            "llama-deck-startup-policy-{}",
            uuid::Uuid::new_v4()
        ));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let initial = state.settings_snapshot().unwrap();
        assert!(!initial.runner_before_login);
        let mut next = initial;
        next.runner_before_login = true;
        next.app_autostart = false;
        next.start_minimized = false;
        next.runner_autostart = false;
        next.close_to_tray = false;
        let saved = state.persist_settings(next).unwrap();
        assert!(
            saved.app_autostart
                && saved.start_minimized
                && saved.runner_autostart
                && saved.close_to_tray
        );
        assert!(
            !state.is_runner_running(),
            "Configuring boot must not start inference"
        );
        assert_eq!(
            settings::load(&state.data_dir.join("settings.json")).unwrap(),
            saved
        );
        let mut disabled = saved;
        disabled.runner_before_login = false;
        disabled.app_autostart = false;
        disabled.runner_autostart = false;
        disabled.close_to_tray = false;
        let saved = state.persist_settings(disabled).unwrap();
        assert!(
            !saved.app_autostart
                && !saved.start_minimized
                && !saved.runner_autostart
                && !saved.close_to_tray
        );
        assert!(!state.is_runner_running());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_stop_cancels_deferred_startup_even_before_a_busy_action_finishes() {
        use std::sync::atomic::Ordering;
        tauri::async_runtime::block_on(async {
            let root = std::env::temp_dir().join(format!(
                "llama-deck-deferred-start-{}",
                uuid::Uuid::new_v4()
            ));
            let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
            state
                .gui_launch_start_pending
                .store(true, Ordering::Release);
            // Keep another action open so this test never contacts an installed
            // OS service. The actual manual Stop entry point must cancel pending
            // launch work before checking that action or waiting for settings.
            let active_action = RunnerAction::begin(&state, true).unwrap();
            let error = change_runner(state.clone(), false).await.unwrap_err();
            assert!(error.contains("already in progress"));
            drop(active_action);
            // The initial scan completes after the user's Stop request. This is
            // the same claim used by the real deferred startup task.
            let _operation = state.gui_save_gate.lock().await;
            assert!(!take_pending_launch_start(&state));
            std::fs::remove_dir_all(root).unwrap();
        });
    }

    #[test]
    fn deferred_startup_is_consumed_once_and_never_claimed_while_quitting() {
        use std::sync::atomic::Ordering;
        let root =
            std::env::temp_dir().join(format!("llama-deck-launch-claim-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        state
            .gui_launch_start_pending
            .store(true, Ordering::Release);
        assert!(take_pending_launch_start(&state));
        assert!(!take_pending_launch_start(&state));
        state
            .gui_launch_start_pending
            .store(true, Ordering::Release);
        state.gui_exit_state.store(1, Ordering::Release);
        assert!(!take_pending_launch_start(&state));
        state.gui_exit_state.store(0, Ordering::Release);
        assert!(!take_pending_launch_start(&state));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn runner_telemetry_preserves_desktop_downloads_and_files_after_stop() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root =
            std::env::temp_dir().join(format!("llama-deck-file-owner-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let cancellation = Arc::new(AtomicBool::new(false));
        let job = DownloadJob {
            id: "desktop-download".into(),
            repo: "owner/model".into(),
            file: "model.gguf".into(),
            revision: "1".repeat(40),
            destination: root.join("model.gguf").to_string_lossy().into(),
            status: "downloading".into(),
            downloaded_bytes: 4096,
            total_bytes: 8192,
            bytes_per_second: 1024.0,
            sha256: String::new(),
            error: None,
        };
        state
            .downloads
            .jobs
            .lock()
            .unwrap()
            .insert(job.id.clone(), job.clone());
        state
            .downloads
            .cancellations
            .lock()
            .unwrap()
            .insert(job.id.clone(), cancellation.clone());
        let mut telemetry = json!({
            "runner":{"state":"ready","pid":123}, "models":[{"id":"running-profile"}],
            "downloads":[{"id":"old-headless-job"}], "library":[{"id":"old-headless-file"}], "logs":[],
        });
        state.merge_desktop_files(&mut telemetry).unwrap();
        assert_eq!(telemetry["runner"]["pid"], 123);
        assert_eq!(telemetry["models"][0]["id"], "running-profile");
        assert_eq!(telemetry["downloads"][0]["id"], job.id);
        assert_eq!(telemetry["downloads"][0]["downloadedBytes"], 4096);
        assert!(telemetry["library"].as_array().unwrap().is_empty());
        state.stop_runner().unwrap();
        let (jobs, _) = state.file_snapshot().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].status, "downloading");
        assert!(
            !cancellation.load(Ordering::Acquire),
            "Stopping inference must not cancel an app download"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_transactions_preserve_unavailable_profiles_without_scanning_or_creating_mounts() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-persist-{}", uuid::Uuid::new_v4()));
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let unavailable = root.join("not-mounted");
        let model = unavailable.join("model.gguf");
        let mut settings = state.settings_snapshot().unwrap();
        settings.model_directories = vec![unavailable.to_string_lossy().to_string()];
        settings.download_directory = unavailable.join("downloads").to_string_lossy().to_string();
        settings.model_profiles = vec![settings::ModelProfile {
            id: "kept".into(),
            api_alias: "offline-model".into(),
            model_path: model.to_string_lossy().to_string(),
            ..settings::ModelProfile::default()
        }];
        state.persist_settings(settings).unwrap();
        let mut workers = vec![];
        for index in 0..8 {
            let state = state.clone();
            workers.push(std::thread::spawn(move || {
                let mut next = state.settings_snapshot().unwrap();
                next.model_profiles[0].name = format!("Update {index}");
                state.persist_settings(next).unwrap();
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        let saved = settings::load(&state.data_dir.join("settings.json")).unwrap();
        assert_eq!(saved.model_profiles.len(), 1);
        assert_eq!(saved.model_profiles[0].api_alias, "offline-model");
        assert_eq!(
            saved.model_profiles,
            state.settings_snapshot().unwrap().model_profiles
        );
        assert!(!unavailable.exists());
        assert!(state.library.lock().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn slow_runner_shutdown_keeps_snapshot_and_settings_reads_responsive() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("llama-deck-responsive-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let binary = root.join("runner");
        std::fs::write(
            &binary,
            "#!/bin/sh\ntrap '' TERM\necho test-ready\nexec sleep 60\n",
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = root.join("model.gguf");
        let mut header = b"GGUF".to_vec();
        header.extend(3u32.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        header.extend(0u64.to_le_bytes());
        std::fs::write(&model, header).unwrap();
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let state = CoreState::new(root.join("data"), root.join("resources")).unwrap();
        let mut next = state.settings_snapshot().unwrap();
        next.api_port = port;
        next.runner_path = binary.to_string_lossy().to_string();
        next.model_directories = vec![root.to_string_lossy().to_string()];
        next.exposed_model_paths = vec![model.to_string_lossy().to_string()];
        state.persist_settings(next).unwrap();
        state.start_runner().unwrap();
        let ready = Instant::now();
        loop {
            if state
                .runner
                .lock()
                .unwrap()
                .logs
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.message == "test-ready")
            {
                break;
            }
            assert!(ready.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(5));
        }
        let worker_state = state.clone();
        let worker = std::thread::spawn(move || worker_state.stop_runner().unwrap());
        let waiting = Instant::now();
        while state
            .runner_transition
            .load(std::sync::atomic::Ordering::Acquire)
            != 2
        {
            assert!(waiting.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        assert_eq!(state.settings_snapshot().unwrap().api_port, port);
        assert!(state.endpoint().is_err());
        let snapshot = tauri::async_runtime::block_on(state.snapshot()).unwrap();
        assert_eq!(snapshot["runner"]["state"], "stopping");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "Background shutdown blocked monitoring"
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
