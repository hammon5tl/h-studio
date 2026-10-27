//! Windows Service Control Manager integration. The runner is an actual SCM
//! service under its own passwordless, restricted virtual account. The desktop
//! controls that service only while startup before login is enabled. Otherwise
//! inference belongs to the ordinary desktop process, without administration.
use super::control::{
    self, read_frame, write_frame, ControlState, Reply, Request, IPC_VERSION, REQUEST_LIMIT,
    REQUEST_TIMEOUT, RESPONSE_LIMIT,
};
use super::{RemovalError, SystemServiceStatus};
use crate::CoreState;
use base64::Engine;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, *},
    System::{Pipes::*, Services::*, Threading::*},
};

const WARNING: &str = "Keep the app, runtime resources and model folders at their configured paths. Windows runs inference in a dedicated service account. Files encrypted for your personal Windows account, mapped network drives and removable disks may be unavailable before login.";
const PENDING_CLEANUP_WARNING: &str = "The Windows runner service and its added permissions were removed. Cleanup of the generated private profile is unfinished; models and data were retained. Retry Settings > Danger zone > Uninstall service. If Windows reports the profile is in use, restart Windows before retrying.";
const SERVICE_SCRIPT: &str = include_str!("../../scripts/manage-windows-service.ps1");
const CONTROL_RIGHTS: u32 =
    SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP;

fn wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}
fn os_error(context: &str) -> String {
    format!("{context}: {}", io::Error::last_os_error())
}
struct KernelHandle(HANDLE);
impl Drop for KernelHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct ServiceHandle(SC_HANDLE);
impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn sid_text(sid: PSID) -> Result<String, String> {
    let mut text = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(os_error("Cannot read the Windows account identity"));
    }
    let mut count = 0;
    unsafe {
        while *text.add(count) != 0 {
            count += 1;
        }
    }
    let value = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, count) });
    unsafe {
        LocalFree(text.cast());
    }
    Ok(value)
}
fn process_sid(process: HANDLE) -> Result<String, String> {
    let mut raw = ptr::null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 {
        return Err(os_error("Cannot authenticate the Windows process"));
    }
    let token = KernelHandle(raw);
    token_sid(token.0)
}
fn token_sid(token: HANDLE) -> Result<String, String> {
    let mut size = 0;
    unsafe {
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut size);
    }
    if size == 0 || size > 64 * 1024 {
        return Err("Invalid Windows process identity size".into());
    }
    let mut bytes = vec![0usize; (size as usize).div_ceil(mem::size_of::<usize>())];
    if unsafe { GetTokenInformation(token, TokenUser, bytes.as_mut_ptr().cast(), size, &mut size) }
        == 0
    {
        return Err(os_error("Cannot authenticate the Windows account"));
    }
    sid_text(unsafe { (*(bytes.as_ptr().cast::<TOKEN_USER>())).User.Sid })
}
fn current_sid() -> Result<String, String> {
    process_sid(unsafe { GetCurrentProcess() })
}
fn account_sid(account: &str) -> Result<String, String> {
    let account = wide(account);
    let (mut sid_size, mut domain_size, mut kind) = (0, 0, 0);
    unsafe {
        LookupAccountNameW(
            ptr::null(),
            account.as_ptr(),
            ptr::null_mut(),
            &mut sid_size,
            ptr::null_mut(),
            &mut domain_size,
            &mut kind,
        );
    }
    if sid_size == 0 || sid_size > 4096 {
        return Err(os_error("Cannot find the runner service account"));
    }
    let mut sid = vec![0usize; (sid_size as usize).div_ceil(mem::size_of::<usize>())];
    let mut domain = vec![0u16; domain_size as usize];
    if unsafe {
        LookupAccountNameW(
            ptr::null(),
            account.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_size,
            domain.as_mut_ptr(),
            &mut domain_size,
            &mut kind,
        )
    } == 0
    {
        return Err(os_error("Cannot find the runner service account"));
    }
    sid_text(sid.as_mut_ptr().cast())
}
fn service_name_for(owner: &str, data: &Path) -> String {
    // Account SID prevents one user's app from adopting another user's service.
    // Unicode case folding matches Windows' ordinary case-insensitive paths.
    let key = format!("{}\0{}", owner, data.to_string_lossy().to_lowercase());
    let digest = Sha256::digest(key.as_bytes());
    let suffix: String = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("LlamaDeck-{suffix}")
}
fn identity(data: &Path) -> Result<(String, String), String> {
    let owner = current_sid()?;
    Ok((service_name_for(&owner, data), owner))
}
fn pipe_name(service: &str) -> String {
    format!(r"\\.\pipe\{service}-control-v1")
}
fn open_service(name: &str, rights: u32) -> Result<Option<ServiceHandle>, String> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(os_error("Cannot contact Windows Service Control Manager"));
    }
    let manager = ServiceHandle(manager);
    let name = wide(name);
    let service = unsafe { OpenServiceW(manager.0, name.as_ptr(), rights) };
    if service.is_null() {
        if unsafe { GetLastError() } == ERROR_SERVICE_DOES_NOT_EXIST {
            return Ok(None);
        }
        return Err(os_error("Cannot access the Llama Deck runner service"));
    }
    Ok(Some(ServiceHandle(service)))
}
#[derive(Clone, Copy)]
struct NativeStatus {
    state: u32,
    pid: u32,
    enabled: bool,
}
fn query(name: &str, rights: u32) -> Result<Option<NativeStatus>, String> {
    let Some(service) = open_service(name, rights)? else {
        return Ok(None);
    };
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    if unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
            mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(os_error("Cannot read the runner service status"));
    }
    unsafe {
        QueryServiceConfigW(service.0, ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 64 * 1024 {
        return Err("Invalid Windows service configuration size".into());
    }
    let mut buffer = vec![0usize; (needed as usize).div_ceil(mem::size_of::<usize>())];
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    if unsafe { QueryServiceConfigW(service.0, config, needed, &mut needed) } == 0 {
        return Err(os_error("Cannot read the runner service configuration"));
    }
    let actual = unsafe { (*config).lpServiceStartName };
    if actual.is_null() {
        return Err("The Windows runner service has no dedicated account".into());
    }
    let mut length = 0;
    unsafe {
        while *actual.add(length) != 0 && length < 4096 {
            length += 1;
        }
    }
    let account = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(actual, length) });
    if !account.eq_ignore_ascii_case(&format!(r"NT SERVICE\{name}"))
        || unsafe { (*config).dwServiceType } != SERVICE_WIN32_OWN_PROCESS
    {
        return Err("The installed runner uses an unexpected Windows account or service type. Repair setup before running inference.".into());
    }
    Ok(Some(NativeStatus {
        state: status.dwCurrentState,
        pid: status.dwProcessId,
        enabled: unsafe { (*config).dwStartType } == SERVICE_AUTO_START,
    }))
}
fn plain_file(path: &Path) -> io::Result<std::fs::Metadata> {
    let mut current = Some(path);
    while let Some(value) = current {
        let metadata = std::fs::symlink_metadata(value)?;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(
                "Runner metadata must not cross a reparse point",
            ));
        }
        current = value
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
    }
    std::fs::metadata(path)
}
fn journal_proves_removed(value: &Value, name: &str, owner: &str) -> bool {
    let private_sid = value["serviceSid"]
        .as_str()
        .and_then(|sid| sid.strip_prefix("S-1-5-80-"))
        .is_some_and(|suffix| {
            let parts: Vec<_> = suffix.split('-').collect();
            parts.len() == 5 && parts.iter().all(|part| part.parse::<u32>().is_ok())
        });
    value["version"].as_u64() == Some(1)
        && value["name"].as_str() == Some(name)
        && value["ownerSid"].as_str() == Some(owner)
        && private_sid
        && value["registrationRemoved"].as_bool() == Some(true)
        && value["grants"].as_array().is_some_and(Vec::is_empty)
}
fn registration_removed(data: &Path) -> bool {
    let Ok((name, owner)) = identity(data) else {
        return false;
    };
    let lock_path = data.join("service/windows-operation.lock");
    let journal_path = data.join("service/windows-acl-journal.json");
    if !plain_file(&lock_path).is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }
    // The helper uses the same exclusive share-mode lock. Keep it throughout
    // the native/journal checks: a prior timed-out operation cannot be treated
    // as committed while it is still mutating registration or permissions.
    let Ok(_lock) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&lock_path)
    else {
        return false;
    };
    if !matches!(
        query(&name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS),
        Ok(None)
    ) {
        return false;
    }
    let pipe = wide(pipe_name(&name));
    if unsafe { WaitNamedPipeW(pipe.as_ptr(), 1) } != 0
        || unsafe { GetLastError() } != ERROR_FILE_NOT_FOUND
    {
        return false;
    }
    if !plain_file(&journal_path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 2 * 1024 * 1024)
    {
        return false;
    }
    let Ok(bytes) = std::fs::read(journal_path) else {
        return false;
    };
    serde_json::from_slice::<Value>(&bytes)
        .is_ok_and(|value| journal_proves_removed(&value, &name, &owner))
}
fn status_sync(data: &Path) -> SystemServiceStatus {
    let mut status = SystemServiceStatus {
        supported: true,
        setup_required: true,
        control_ready: false,
        installed: false,
        enabled: false,
        active: false,
        mode: "service".into(),
        reason: None,
        warning: None,
    };
    let name = match identity(data) {
        Ok((name, _)) => name,
        Err(error) => {
            status.reason = Some(error);
            return status;
        }
    };
    match query(&name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS) {
        Ok(Some(native)) => {
            status.warning = Some(WARNING.into());
            status.installed = true;
            status.enabled = native.enabled;
            status.active = native.state != SERVICE_STOPPED;
            status.control_ready = matches!(open_service(&name, CONTROL_RIGHTS), Ok(Some(_)));
            if !status.control_ready { status.reason = Some("The runner service exists, but this Windows account cannot control it. Repair runner setup in the app to restore its scoped permissions.".into()); }
        }
        Ok(None) if data.join("service/windows-acl-journal.json").is_file() => {
            status.installed = true;
            if registration_removed(data) {
                status.warning = Some(PENDING_CLEANUP_WARNING.into());
                status.reason = Some("The native runner is removed; its private profile cleanup can be retried in Settings > Danger zone > Uninstall service.".into());
            } else {
                status.reason = Some("Windows runner cleanup is unfinished. Retry Settings > Danger zone > Uninstall service to remove the remaining service references; models and data are preserved.".into());
            }
        }
        Ok(None) => status.reason = Some("Enable startup before login to install the Windows runner service. Ordinary runner controls do not need it.".into()),
        Err(error) => status.reason = Some(error),
    }
    status
}
pub(super) async fn system_status(data: &Path) -> SystemServiceStatus {
    let data = data.to_path_buf();
    match tokio::task::spawn_blocking(move || status_sync(&data)).await {
        Ok(status) => status,
        Err(error) => SystemServiceStatus {
            supported: true,
            setup_required: true,
            control_ready: false,
            installed: false,
            enabled: false,
            active: false,
            mode: "service".into(),
            reason: Some(error.to_string()),
            warning: None,
        },
    }
}
pub(super) fn daemon_available(data: &Path) -> bool {
    identity(data)
        .ok()
        .and_then(|(name, _)| {
            query(&name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)
                .ok()
                .flatten()
        })
        .is_some_and(|status| status.state != SERVICE_STOPPED && status.pid != 0)
}
fn management_request(state: &CoreState, action: &str, enabled: bool) -> Result<Value, String> {
    let (name, owner) = identity(&state.data_dir)?;
    let settings = state.settings_snapshot()?;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut read_paths = settings.model_directories.clone();
    for profile in settings.effective_profiles() {
        read_paths.push(profile.model_path);
        if let Some(draft) = profile.draft {
            read_paths.push(draft.model_path);
        }
    }
    if !settings.remote_access.certificate_path.is_empty() {
        read_paths.push(settings.remote_access.certificate_path);
    }
    if !settings.remote_access.private_key_path.is_empty() {
        read_paths.push(settings.remote_access.private_key_path);
    }
    read_paths.retain(|path| !path.is_empty());
    read_paths.sort();
    read_paths.dedup();
    Ok(
        json!({ "action": action, "name": name, "ownerSid": owner, "executable": executable, "dataDir": state.data_dir, "resources": state.resources, "enabled": enabled, "readPaths": read_paths, "writePaths": [settings.download_directory] }),
    )
}
fn encode_powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
fn powershell_path() -> Result<PathBuf, String> {
    let mut directory = vec![0u16; 32768];
    let length = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            directory.as_mut_ptr(),
            directory.len() as u32,
        )
    } as usize;
    if length == 0 || length >= directory.len() {
        return Err(os_error("Cannot locate Windows PowerShell"));
    }
    Ok(
        PathBuf::from(String::from_utf16_lossy(&directory[..length]))
            .join("WindowsPowerShell/v1.0/powershell.exe"),
    )
}
struct ElevationError {
    message: String,
    uncertain: bool,
}
impl From<String> for ElevationError {
    fn from(message: String) -> Self {
        Self {
            message,
            uncertain: false,
        }
    }
}
fn run_elevated(powershell: PathBuf, encoded: String) -> Result<u32, ElevationError> {
    use windows_sys::Win32::UI::{Shell::*, WindowsAndMessaging::SW_HIDE};
    let verb = wide("runas");
    let executable = wide(powershell);
    let parameters = wide(format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {encoded}"
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: executable.as_ptr(),
        lpParameters: parameters.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        if unsafe { GetLastError() } == ERROR_CANCELLED {
            return Err("Windows administrator approval was cancelled"
                .to_string()
                .into());
        }
        return Err(os_error("Windows could not request administrator approval").into());
    }
    if info.hProcess.is_null() {
        return Err(ElevationError {
            message: "Windows did not return the runner setup process".into(),
            uncertain: true,
        });
    }
    let process = KernelHandle(info.hProcess);
    match unsafe { WaitForSingleObject(process.0, 180000) } {
        WAIT_OBJECT_0 => (),
        WAIT_TIMEOUT => return Err(ElevationError { message: "The Windows service operation timed out. It may still be finishing; check runner setup before retrying.".into(), uncertain: true }),
        _ => return Err(ElevationError { message: os_error("Cannot wait for Windows runner setup"), uncertain: true }),
    }
    let mut exit = 0;
    if unsafe { GetExitCodeProcess(process.0, &mut exit) } == 0 {
        return Err(ElevationError {
            message: os_error("Cannot confirm Windows runner setup"),
            uncertain: true,
        });
    }
    Ok(exit)
}
struct RequestFile(PathBuf);
impl Drop for RequestFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
async fn manage(
    state: &CoreState,
    action: &str,
    enabled: bool,
    elevated: bool,
) -> Result<(), String> {
    let request = serde_json::to_vec(&management_request(state, action, enabled)?)
        .map_err(|error| error.to_string())?;
    let directory = state.data_dir.join("service");
    tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| error.to_string())?;
    let request_path = directory.join(format!("windows-request-{}.json", uuid::Uuid::new_v4()));
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&request_path)
        .await
        .map_err(|error| error.to_string())?;
    use tokio::io::AsyncWriteExt;
    file.write_all(&request)
        .await
        .map_err(|error| error.to_string())?;
    file.sync_all().await.map_err(|error| error.to_string())?;
    drop(file);
    let _request_file = RequestFile(request_path.clone());
    // Keep the elevated command short even as the audited management script
    // grows. Read the helper once, authenticate its exact compiled-in SHA-256,
    // then execute those same bytes; a replaced temporary file cannot inject
    // privileged code between verification and invocation.
    let script_path = directory.join(format!("windows-helper-{}.ps1", uuid::Uuid::new_v4()));
    let mut script_file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script_path)
        .await
        .map_err(|error| error.to_string())?;
    let _script_file = RequestFile(script_path.clone());
    script_file
        .write_all(SERVICE_SCRIPT.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    script_file
        .sync_all()
        .await
        .map_err(|error| error.to_string())?;
    drop(script_file);
    let encode_path = |path: &Path| {
        base64::engine::general_purpose::STANDARD.encode(path.to_string_lossy().as_bytes())
    };
    let path = encode_path(&request_path);
    let script = encode_path(&script_path);
    let diagnostic_path = directory.join(format!("windows-result-{}.txt", uuid::Uuid::new_v4()));
    let diagnostic = encode_path(&diagnostic_path);
    let _diagnostic_file = RequestFile(diagnostic_path.clone());
    let digest = Sha256::digest(SERVICE_SCRIPT.as_bytes());
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let body = format!("$ErrorActionPreference='Stop'; $o=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{diagnostic}')); try {{ $p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{path}')); $s=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{script}')); $b=[IO.File]::ReadAllBytes($s); $h=[Security.Cryptography.SHA256]::Create(); $d=[BitConverter]::ToString($h.ComputeHash($b)).Replace('-','').ToLowerInvariant(); if($d -ne '{digest}'){{throw 'Runner helper verification failed'}}; $r=[Convert]::ToBase64String([IO.File]::ReadAllBytes($p)); & ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString($b))) -RequestBase64 $r }} catch {{ try {{ $e=[Text.Encoding]::UTF8.GetBytes($_.Exception.Message); $f=[IO.File]::Open($o,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None); try {{$f.Write($e,0,[Math]::Min($e.Length,131072));$f.Flush($true)}} finally {{$f.Dispose()}} }} catch {{ }}; exit 1 }}");
    let encoded = encode_powershell(&body);
    if encoded.len() > 30000 {
        return Err(
            "The Windows runner setup helper exceeds the operating system command-line limit"
                .into(),
        );
    }
    let powershell = powershell_path()?;
    let (code, details) = if elevated {
        let code =
            match tokio::task::spawn_blocking(move || run_elevated(powershell, encoded)).await {
                Ok(Ok(code)) => code,
                Ok(Err(error)) => {
                    if error.uncertain {
                        state.gui_service_uncertain.store(true, Ordering::Release);
                    }
                    return Err(error.message);
                }
                Err(error) => {
                    state.gui_service_uncertain.store(true, Ordering::Release);
                    return Err(error.to_string());
                }
            };
        let details = match tokio::fs::metadata(&diagnostic_path).await {
            Ok(metadata) if metadata.is_file() && metadata.len() <= 128 * 1024 => {
                tokio::fs::read_to_string(&diagnostic_path)
                    .await
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        (code, details)
    } else {
        let mut command = tokio::process::Command::new(powershell);
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ]);
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW; no UAC on runtime controls.
        let result = tokio::time::timeout(Duration::from_secs(180), command.output())
            .await
            .map_err(|_| {
                "Windows file-access preparation timed out. No runner was started.".to_string()
            })?
            .map_err(|error| error.to_string())?;
        (
            result.status.code().unwrap_or(1) as u32,
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        )
    };
    if code == 75 {
        state.gui_service_uncertain.store(true, Ordering::Release);
    }
    if code != 0 {
        return Err(if details.is_empty() {
            format!("Windows could not complete the runner service {action}. Check setup and try again; models and data were retained.")
        } else {
            format!("Cannot {action} the runner service: {details}")
        });
    }
    Ok(())
}
async fn persist(
    state: &CoreState,
    configuration: crate::settings::Settings,
) -> Result<(), String> {
    let saved = match forward(
        &state.data_dir,
        "save_settings",
        json!({"settings":configuration}),
    )
    .await
    {
        Some(result) => result?,
        None => {
            let owner = state.clone();
            tokio::task::spawn_blocking(move || owner.persist_settings(configuration))
                .await
                .map_err(|error| error.to_string())??
        }
    };
    let owner = state.clone();
    tokio::task::spawn_blocking(move || owner.persist_settings(saved))
        .await
        .map_err(|error| error.to_string())??;
    Ok(())
}
async fn reconcile(state: &CoreState, enabled: bool) -> Result<(), String> {
    let mut configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
        Some(result) => result?,
        None => state.settings_snapshot()?,
    };
    if configuration.runner_before_login != enabled {
        configuration.runner_before_login = enabled;
        if enabled {
            configuration.app_autostart = true;
            configuration.start_minimized = true;
            configuration.runner_autostart = true;
            configuration.close_to_tray = true;
        }
        persist(state, configuration).await?;
    }
    Ok(())
}
async fn ensure_owner_settings(state: &CoreState) -> Result<(), String> {
    let path = state.data_dir.join("settings.json");
    if !tokio::fs::try_exists(&path)
        .await
        .map_err(|error| format!("Cannot inspect the runner configuration: {error}"))?
    {
        // Virtual service accounts have a different USERPROFILE. Persist the
        // controller's actual defaults before installing/starting the service,
        // even while the before-login preference is already false.
        let configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
            Some(result) => result?,
            None => state.settings_snapshot()?,
        };
        persist(state, configuration).await?;
    }
    Ok(())
}
pub(super) async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
    ensure_owner_settings(&state).await?;
    let existing = system_status(&state.data_dir).await;
    if existing.installed
        && existing.control_ready
        && !state.gui_service_uncertain.load(Ordering::Acquire)
    {
        reconcile(&state, existing.enabled).await?;
        return Ok(existing);
    }
    if existing.active {
        return Err("Stop the runner before repairing its service installation".into());
    }
    manage(&state, "install", false, true).await?;
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err(status.reason.unwrap_or_else(|| "Windows installed the runner service, but this account's controls are not available. Check setup again; inference was not started.".into()));
    }
    reconcile(&state, status.enabled).await?;
    state.gui_service_uncertain.store(false, Ordering::Release);
    Ok(status)
}
/// A first before-login enable configures the account, ACLs and automatic
/// startup in one native UAC transaction. Opening the desktop never calls it.
pub(super) async fn enable_before_login(state: CoreState) -> Result<SystemServiceStatus, String> {
    let status = system_status(&state.data_dir).await;
    if status.installed && status.control_ready {
        return install(state, true).await;
    }
    if status.active {
        return Err("Stop the runner before enabling startup before login".into());
    }
    ensure_owner_settings(&state).await?;
    let previous = state.settings_snapshot()?;
    let mut configuration = previous.clone();
    configuration.runner_before_login = true;
    configuration.app_autostart = true;
    configuration.start_minimized = true;
    configuration.runner_autostart = true;
    configuration.close_to_tray = true;
    persist(&state, configuration).await?;
    if let Err(error) = manage(&state, "install", true, true).await {
        if !state.gui_service_uncertain.load(Ordering::Acquire) {
            return Err(match persist(&state, previous).await {
                Ok(()) => error,
                Err(restore) => {
                    format!("{error}. Could not restore startup preferences: {restore}")
                }
            });
        }
        return Err(error);
    }
    let actual = system_status(&state.data_dir).await;
    if !actual.installed || !actual.control_ready || !actual.enabled {
        state.gui_service_uncertain.store(true, Ordering::Release);
        return Err("Windows did not confirm before-login startup. Check its setting before starting inference; models and data were retained.".into());
    }
    state.gui_service_uncertain.store(false, Ordering::Release);
    Ok(actual)
}
pub(super) async fn install(
    state: CoreState,
    enabled: bool,
) -> Result<SystemServiceStatus, String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err("Install the runner service before changing startup before login".into());
    }
    let previous = match forward(&state.data_dir, "get_settings", json!({})).await {
        Some(result) => result?,
        None => state.settings_snapshot()?,
    };
    let mut configuration = previous.clone();
    configuration.runner_before_login = enabled;
    if enabled {
        configuration.app_autostart = true;
        configuration.start_minimized = true;
        configuration.runner_autostart = true;
        configuration.close_to_tray = true;
    }
    persist(&state, configuration).await?;
    if status.enabled != enabled {
        if let Err(error) = manage(&state, "startup", enabled, true).await {
            let mut restore = previous;
            if state.gui_service_uncertain.load(Ordering::Acquire) {
                restore.runner_before_login = true;
                restore.app_autostart = true;
                restore.start_minimized = true;
                restore.runner_autostart = true;
                restore.close_to_tray = true;
            }
            return Err(match persist(&state, restore).await {
                Ok(()) => error,
                Err(restore) => {
                    format!("{error}. Could not restore startup preferences: {restore}")
                }
            });
        }
    }
    let actual = system_status(&state.data_dir).await;
    if actual.enabled != enabled {
        if actual.installed && actual.control_ready {
            reconcile(&state, actual.enabled).await?;
        } else {
            state.gui_service_uncertain.store(true, Ordering::Release);
        }
        return Err("Windows did not confirm the new runner startup setting. Check service setup before starting inference.".into());
    }
    Ok(actual)
}
pub(super) async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
    if let Err(message) = manage(&state, "remove", false, true).await {
        let uncertain = state.gui_service_uncertain.load(Ordering::Acquire);
        let directory = state.data_dir.clone();
        let committed = !uncertain
            && tokio::task::spawn_blocking(move || registration_removed(&directory))
                .await
                .unwrap_or(false);
        return Err(RemovalError {
            message,
            restore_login: !uncertain && !committed,
            registration_removed: committed,
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let status = system_status(&state.data_dir).await;
        if !status.installed {
            state.gui_service_uncertain.store(false, Ordering::Release);
            // manage() has returned, so its request/helper/diagnostic guards
            // already removed their files. Retain any unrelated user payload.
            match tokio::fs::remove_dir(state.data_dir.join("service")).await {
                Ok(()) => (),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                    ) =>
                {
                    ()
                }
                Err(error) => state.log(
                    "warning",
                    format!(
                        "Runner removed; could not remove its empty metadata directory: {error}"
                    ),
                ),
            }
            return Ok(status);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(RemovalError { message: "Windows is still removing the runner service. Close other Windows service management windows, then check setup again. Models and source files were retained.".into(), restore_login: false, registration_removed: false });
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}
pub(super) async fn runner_action(state: CoreState, start: bool) -> Result<(), String> {
    let (name, _) = identity(&state.data_dir)?;
    if start {
        ensure_owner_settings(&state).await?;
        let directory = state.settings_snapshot()?.download_directory;
        if !directory.is_empty() {
            tokio::fs::create_dir_all(&directory)
                .await
                .map_err(|error| format!("Cannot prepare the download folder: {error}"))?;
        }
        manage(&state, "access", false, false).await?;
    }
    let service_name = name.clone();
    tokio::task::spawn_blocking(move || {
        let service = open_service(&service_name, CONTROL_RIGHTS)?
            .ok_or("Install the runner service in Llama Deck first")?;
        let mut status = SERVICE_STATUS::default();
        if start {
            if unsafe { StartServiceW(service.0, 0, ptr::null()) } == 0
                && unsafe { GetLastError() } != ERROR_SERVICE_ALREADY_RUNNING
            {
                return Err(os_error("Windows could not start the runner service"));
            }
        } else if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0
            && unsafe { GetLastError() } != ERROR_SERVICE_NOT_ACTIVE
        {
            return Err(os_error("Windows could not stop the runner service"));
        }
        Ok::<_, String>(())
    })
    .await
    .map_err(|error| error.to_string())??;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if start {
            if let Some(Ok(_)) = forward::<Value>(&state.data_dir, "ping", json!({})).await {
                return Ok(());
            }
        } else if !daemon_available(&state.data_dir) {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(if start {
                "The Windows service did not open its control channel. Check Activity and the Windows service status; model inference was not confirmed.".into()
            } else {
                "The Windows runner has not finished stopping. Wait before starting it again."
                    .into()
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
pub(super) async fn wait_for_shutdown(data: &Path) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while daemon_available(data) {
        if tokio::time::Instant::now() >= deadline {
            return Err(
                "The Windows runner service is still shutting down. Wait before starting it again."
                    .into(),
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}
fn authenticate_server(pipe: &NamedPipeClient, service: &str) -> Result<(), String> {
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(os_error("Cannot authenticate the runner control pipe"));
    }
    let status = query(service, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)?
        .ok_or("The Windows runner service is no longer installed")?;
    if status.pid == 0 || status.pid != pid {
        return Err(
            "The control pipe does not belong to the installed Windows runner service".into(),
        );
    }
    // SCM supplies the authenticated PID, and query() checks its dedicated
    // virtual account and own-process type. No cross-account token access needed.
    Ok(())
}
fn authenticate_client(pipe: &NamedPipeServer, owner: &str) -> Result<(), String> {
    // Tokio's client requests SECURITY_IDENTIFICATION by default. Windows lets
    // us inspect that identity without SeImpersonatePrivilege or the ability to
    // act as the desktop account. Never hold this thread context across await.
    if unsafe { ImpersonateNamedPipeClient(pipe.as_raw_handle()) } == 0 {
        return Err(os_error("Cannot identify the desktop control connection"));
    }
    struct Revert;
    impl Drop for Revert {
        fn drop(&mut self) {
            if unsafe { RevertToSelf() } == 0 {
                std::process::abort();
            }
        }
    }
    let _revert = Revert;
    let mut token = ptr::null_mut();
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) } == 0 {
        return Err(os_error("Cannot read the desktop Windows identity"));
    }
    let token = KernelHandle(token);
    if token_sid(token.0)? != owner {
        return Err("The service control client must use the installing Windows account".into());
    }
    Ok(())
}
pub(super) async fn forward<T: DeserializeOwned>(
    data: &Path,
    method: &str,
    params: Value,
) -> Option<Result<T, String>> {
    if method == "save_settings" {
        match forward_transport::<Value>(data, "get_settings", json!({})).await {
            Some(Ok(settings)) => {
                if let Err(error) = super::settings_for_write(settings) {
                    return Some(Err(error));
                }
            }
            Some(Err(error)) => return Some(Err(error)),
            None => return None,
        }
    }
    forward_transport(data, method, params).await
}
async fn forward_transport<T: DeserializeOwned>(
    data: &Path,
    method: &str,
    params: Value,
) -> Option<Result<T, String>> {
    let (service, _) = match identity(data) {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    let connect_deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    let mut pipe = loop {
        match ClientOptions::new().open(pipe_name(&service)) {
            Ok(pipe) => break pipe,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                // A busy live service must not make callers fall back to a
                // detached desktop settings copy or another runner owner.
                if tokio::time::Instant::now() >= connect_deadline {
                    return Some(Err("The Windows runner control channel is busy. Wait for the current operation to finish and retry.".into()));
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => {
                return Some(Err(format!(
                    "Cannot contact the Windows runner service: {error}"
                )))
            }
        }
    };
    if let Err(error) = authenticate_server(&pipe, &service) {
        return Some(Err(error));
    }
    let request = Request {
        version: IPC_VERSION,
        method: method.into(),
        params,
    };
    let operation = async {
        let bytes = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        write_frame(&mut pipe, &bytes, REQUEST_LIMIT).await?;
        let bytes = read_frame(&mut pipe, RESPONSE_LIMIT).await?;
        let reply: Reply = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid Windows service reply: {error}"))?;
        if reply.version != IPC_VERSION {
            return Err("The desktop and Windows service use different control protocol versions. Restart the service after updating the app.".into());
        }
        if let Some(error) = reply.error {
            return Err(error);
        }
        serde_json::from_value(reply.result.unwrap_or(Value::Null))
            .map_err(|error| error.to_string())
    };
    Some(tokio::time::timeout(REQUEST_TIMEOUT + Duration::from_secs(5), operation).await.unwrap_or_else(|_| Err("The Windows runner service operation timed out; check Activity before retrying".into())))
}
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);
impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}
fn create_pipe(name: &str, owner: &str, first: bool) -> Result<NamedPipeServer, String> {
    // No broad Users/Everyone write permission. Only the controller and this
    // virtual service account can use or create an instance; remote is rejected.
    let service_sid = current_sid()?;
    let sddl = wide(format!("D:P(A;;GA;;;{service_sid})(A;;GRGW;;;{owner})"));
    let mut descriptor = ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(os_error("Cannot secure the Windows runner control pipe"));
    }
    let descriptor = SecurityDescriptor(descriptor);
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
            )
    }
    .map_err(|error| format!("Cannot create the private Windows runner control pipe: {error}"))
}
async fn serve_client(
    pipe: NamedPipeServer,
    control: ControlState,
    owner: String,
) -> Result<(), String> {
    // Read the request before asking Windows for its client security context.
    // ImpersonateNamedPipeClient identifies the most recently read message.
    let mut pipe = pipe;
    let bytes = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut pipe, REQUEST_LIMIT))
        .await
        .map_err(|_| "The service request was not received in time")??;
    authenticate_client(&pipe, &owner)?;
    let mut stop = false;
    let result = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => {
            stop = request.method == "stop_runner";
            tokio::time::timeout(REQUEST_TIMEOUT, control::dispatch(control.clone(), request))
                .await
                .unwrap_or_else(|_| {
                    Err("The service operation timed out; check Activity before retrying".into())
                })
        }
        Err(error) => Err(format!("Invalid service request: {error}")),
    };
    let reply = match result {
        Ok(result) => Reply {
            version: IPC_VERSION,
            result: Some(result),
            error: None,
        },
        Err(error) => Reply {
            version: IPC_VERSION,
            result: None,
            error: Some(error),
        },
    };
    let bytes = serde_json::to_vec(&reply).map_err(|error| error.to_string())?;
    let written = tokio::time::timeout(
        Duration::from_secs(5),
        write_frame(&mut pipe, &bytes, RESPONSE_LIMIT),
    )
    .await
    .map_err(|_| "The service reply was not received in time".to_string())
    .and_then(|result| result);
    if stop && control.shutting_down.load(Ordering::Acquire) {
        control.exit_after_reply.notify_one();
    }
    written
}

#[derive(Clone)]
struct Arguments {
    name: String,
    owner: String,
    data: PathBuf,
    resources: PathBuf,
}
fn arguments(values: Vec<String>) -> Result<Arguments, String> {
    let (mut name, mut owner, mut data, mut resources) = (None, None, None, None);
    let mut values = values.into_iter();
    while let Some(value) = values.next() {
        match value.as_str() {
            "--headless" | "--windows-service" => (),
            "--service-name" if name.is_none() => name = values.next(),
            "--owner-sid" if owner.is_none() => owner = values.next(),
            "--data-dir" if data.is_none() => data = values.next().map(PathBuf::from),
            "--resources" if resources.is_none() => resources = values.next().map(PathBuf::from),
            _ => {
                return Err(format!(
                    "Unknown or duplicate Windows service argument: {value}"
                ))
            }
        }
    }
    let arguments = Arguments {
        name: name.ok_or("Missing Windows service identity")?,
        owner: owner.ok_or("Missing Windows controller identity")?,
        data: data.ok_or("Missing service data directory")?,
        resources: resources.ok_or("Missing service runtime directory")?,
    };
    if !arguments.data.is_absolute()
        || !arguments.resources.is_absolute()
        || arguments.name != service_name_for(&arguments.owner, &arguments.data)
    {
        return Err(
            "The Windows service identity does not match its account and absolute data directory"
                .into(),
        );
    }
    Ok(arguments)
}
static DISPATCH_ARGUMENTS: OnceLock<Arguments> = OnceLock::new();
static DISPATCH_ERROR: Mutex<Option<String>> = Mutex::new(None);
static SCM_STOP: AtomicBool = AtomicBool::new(false);
static SCM_STATUS_HANDLE: AtomicUsize = AtomicUsize::new(0);
fn report_status(state: u32, exit: u32) -> Result<(), String> {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: exit,
        dwServiceSpecificExitCode: if exit == ERROR_SERVICE_SPECIFIC_ERROR {
            1
        } else {
            0
        },
        dwCheckPoint: if state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING {
            1
        } else {
            0
        },
        dwWaitHint: if state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING {
            30000
        } else {
            0
        },
    };
    if unsafe {
        SetServiceStatus(
            SCM_STATUS_HANDLE.load(Ordering::Acquire) as SERVICE_STATUS_HANDLE,
            &status,
        )
    } == 0
    {
        return Err(os_error("Cannot report the runner state to Windows"));
    }
    Ok(())
}
unsafe extern "system" fn service_control(
    control: u32,
    _event: u32,
    _data: *mut c_void,
    _context: *mut c_void,
) -> u32 {
    if control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN {
        SCM_STOP.store(true, Ordering::Release);
        let _ = report_status(SERVICE_STOP_PENDING, 0);
    }
    NO_ERROR
}
unsafe extern "system" fn service_main(_count: u32, _values: *mut *mut u16) {
    let Some(arguments) = DISPATCH_ARGUMENTS.get().cloned() else {
        return;
    };
    let name = wide(&arguments.name);
    let handle =
        unsafe { RegisterServiceCtrlHandlerExW(name.as_ptr(), Some(service_control), ptr::null()) };
    if handle.is_null() {
        if let Ok(mut error) = DISPATCH_ERROR.lock() {
            *error = Some(os_error(
                "Cannot register the Windows runner service controls",
            ));
        }
        return;
    }
    SCM_STATUS_HANDLE.store(handle as usize, Ordering::Release);
    let result = (|| {
        report_status(SERVICE_START_PENDING, 0)?;
        if current_sid()? != account_sid(&format!(r"NT SERVICE\{}", arguments.name))? {
            return Err("Windows must run inference in its dedicated virtual service account, never as Administrator or LocalSystem".into());
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        runtime.block_on(run_service(arguments))
    })();
    let exit = if result.is_ok() {
        0
    } else {
        ERROR_SERVICE_SPECIFIC_ERROR
    };
    if let Err(error) = result {
        if let Ok(mut slot) = DISPATCH_ERROR.lock() {
            *slot = Some(error);
        }
    }
    let _ = report_status(SERVICE_STOPPED, exit);
}
pub(super) fn run_headless(values: Vec<String>) -> Result<(), String> {
    let arguments = arguments(values)?;
    let mut name = wide(&arguments.name);
    DISPATCH_ARGUMENTS
        .set(arguments)
        .map_err(|_| "The Windows service dispatcher has already started")?;
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(os_error(
            "Run the Windows runner through its installed service in the app",
        ));
    }
    match DISPATCH_ERROR
        .lock()
        .map_err(|_| "Windows service error state unavailable")?
        .take()
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
async fn run_service(arguments: Arguments) -> Result<(), String> {
    if !arguments.data.join("settings.json").is_file() {
        return Err("The controlling account's runner settings are missing. Open Llama Deck and check runner setup before starting the Windows service.".into());
    }
    let state = CoreState::new(arguments.data, arguments.resources)?;
    let control = ControlState::new(state.clone(), true);
    let name = pipe_name(&arguments.name);
    let mut listener = create_pipe(&name, &arguments.owner, true)?;
    report_status(SERVICE_RUNNING, 0)?;
    control::start_supervisor(control.clone());
    let permits = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
    let mut stopped = tokio::time::interval(Duration::from_millis(100));
    let result = loop {
        tokio::select! {
            _ = stopped.tick() => { if SCM_STOP.load(Ordering::Acquire) { break Ok(()); } },
            _ = control.exit_after_reply.notified() => break Ok(()),
            connected = listener.connect() => {
                if let Err(error) = connected { break Err(error.to_string()); }
                // Keep at least one named-pipe instance open until shutdown.
                // The initial FIRST_PIPE_INSTANCE creation rejects a squatter.
                let next = match create_pipe(&name, &arguments.owner, false) { Ok(next) => next, Err(error) => break Err(error) };
                let connected = mem::replace(&mut listener, next);
                let permit = match permits.clone().try_acquire_owned() { Ok(permit) => permit, Err(_) => continue };
                let worker = control.clone(); let owner = arguments.owner.clone();
                tokio::spawn(async move { let _permit = permit; let _ = serve_client(connected, worker, owner).await; });
            }
        }
    };
    let _ = report_status(SERVICE_STOP_PENDING, 0);
    control.shutting_down.store(true, Ordering::Release);
    control.desired.store(false, Ordering::Release);
    if let Ok(cancellations) = state.downloads.cancellations.lock() {
        for flag in cancellations.values() {
            flag.store(true, Ordering::Relaxed);
        }
    }
    let _gate = control.runner_gate.lock().await;
    let owner = state.clone();
    let _ = control::blocking(move || owner.stop_runner()).await;
    let _ = crate::remote::sync(&state).await;
    drop(listener);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_committed_cleanup_requires_identity_and_revoked_grants() {
        let name = "LlamaDeck-0123456789abcdef01234567";
        let owner = "S-1-5-21-1-2-3-1000";
        let valid = json!({"version":1,"name":name,"ownerSid":owner,
            "serviceSid":"S-1-5-80-1-2-3-4-5","registrationRemoved":true,"grants":[]});
        assert!(journal_proves_removed(&valid, name, owner));
        for (key, value) in [
            ("version", json!(2)),
            ("name", json!("another")),
            ("ownerSid", json!("another")),
            ("serviceSid", json!(owner)),
            ("registrationRemoved", json!(false)),
            ("grants", json!([{"mask":1}])),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(!journal_proves_removed(&invalid, name, owner), "{key}");
        }
        let mut legacy = valid;
        legacy
            .as_object_mut()
            .unwrap()
            .remove("registrationRemoved");
        assert!(!journal_proves_removed(&legacy, name, owner));
    }
    #[test]
    fn windows_committed_cleanup_requires_exclusive_helper_lock_and_no_native_owner() {
        let directory =
            std::env::temp_dir().join(format!("llama-deck-removal-proof-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(directory.join("service")).unwrap();
        let (name, owner) = identity(&directory).unwrap();
        let lock_path = directory.join("service/windows-operation.lock");
        std::fs::write(&lock_path, []).unwrap();
        let journal = json!({"version":1,"name":name,"ownerSid":owner,
            "serviceSid":"S-1-5-80-1-2-3-4-5","registrationRemoved":true,"grants":[]});
        std::fs::write(
            directory.join("service/windows-acl-journal.json"),
            serde_json::to_vec(&journal).unwrap(),
        )
        .unwrap();
        assert!(registration_removed(&directory));
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&lock_path)
            .unwrap();
        assert!(!registration_removed(&directory));
        drop(held);
        assert!(registration_removed(&directory));
        std::fs::remove_file(&lock_path).unwrap();
        assert!(!registration_removed(&directory));
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[tokio::test]
    async fn windows_setup_persists_owner_defaults_without_changing_an_existing_configuration() {
        let directory = std::env::temp_dir().join(format!(
            "llama-deck-owner-settings-{}",
            uuid::Uuid::new_v4()
        ));
        let state = CoreState::new(directory.clone(), directory.join("runtime")).unwrap();
        let mut owner = state.settings_snapshot().unwrap();
        owner.download_directory = directory
            .join("Owner models")
            .to_string_lossy()
            .into_owned();
        owner.model_directories = vec![owner.download_directory.clone()];
        owner.runner_before_login = false;
        *state.settings.lock().unwrap() = owner.clone();
        assert!(!directory.join("settings.json").exists());
        ensure_owner_settings(&state).await.unwrap();
        assert_eq!(
            crate::settings::load(&directory.join("settings.json")).unwrap(),
            owner
        );
        let saved = std::fs::read(directory.join("settings.json")).unwrap();
        // A stale window's in-memory copy must never replace an existing file.
        state.settings.lock().unwrap().context_size = 4096;
        ensure_owner_settings(&state).await.unwrap();
        assert_eq!(
            std::fs::read(directory.join("settings.json")).unwrap(),
            saved
        );
        std::fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn windows_service_identity_is_account_and_data_scoped() {
        let a = service_name_for("S-1-5-21-1-2-3-1000", Path::new(r"C:\Users\A\Deck"));
        assert_eq!(a.len(), "LlamaDeck-".len() + 24);
        assert_eq!(
            a,
            service_name_for("S-1-5-21-1-2-3-1000", Path::new(r"c:\users\a\deck"))
        );
        assert_ne!(
            a,
            service_name_for("S-1-5-21-1-2-3-1001", Path::new(r"C:\Users\A\Deck"))
        );
        assert_ne!(
            a,
            service_name_for("S-1-5-21-1-2-3-1000", Path::new(r"C:\Users\A\Other"))
        );
    }
    #[test]
    fn windows_service_installer_does_not_delegate_image_or_account_changes() {
        assert!(SERVICE_SCRIPT.contains("CCLCRPWPRC"));
        assert!(SERVICE_SCRIPT.contains("SeChangeNotifyPrivilege"));
        assert!(SERVICE_SCRIPT.contains("NT SERVICE\\$name"));
        assert!(!SERVICE_SCRIPT.contains("Start-Service -Name"));
        assert!(!SERVICE_SCRIPT.contains("LocalSystem".to_lowercase().as_str()));
    }
    #[test]
    fn windows_power_shell_encoding_handles_unicode_without_interpolation() {
        let source = "'C:\\Users\\à\\模型'";
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(encode_powershell(source))
            .unwrap();
        let units: Vec<u16> = decoded
            .chunks_exact(2)
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), source);
    }
}
