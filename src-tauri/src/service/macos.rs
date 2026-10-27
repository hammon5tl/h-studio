//! launchd owns the same headless runner used by the desktop controls.
//!
//! Installation authorizes a single, fixed LaunchDaemon running as the user,
//! never root. Its private activation socket is the only manual-start trigger.
//! RunAtLoad performs a short boot check; without the user's boot marker or an
//! authenticated activation connection it exits before initializing the engine.
//! Consequently Start, Stop and changing the boot preference need no elevation.
use super::*;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;

const INSTALLER: &str = include_str!("../../scripts/install-macos-service.sh");
const WARNING: &str = "Keep model folders accessible at their configured paths. Stop the runner before rebuilding source. FileVault still requires the disk to be unlocked at startup.";
const MARKER: &str = "Llama Deck launchd service";

fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn label() -> String {
    format!("io.llamadeck.runner.{}", uid())
}

fn job() -> String {
    format!("system/{}", label())
}

fn plist_path() -> PathBuf {
    PathBuf::from("/Library/LaunchDaemons").join(format!("{}.plist", label()))
}

fn activation_path() -> PathBuf {
    PathBuf::from(format!(
        "/private/var/db/llama-deck-{}/activation.sock",
        uid()
    ))
}

fn marker(data_dir: &Path) -> PathBuf {
    data_dir.join("service/run-at-boot")
}

fn boot_check_path(data_dir: &Path) -> PathBuf {
    data_dir.join("service/launchd-boot-check")
}

fn boot_check_completed(data_dir: &Path) -> bool {
    let path = boot_check_path(data_dir);
    fs::symlink_metadata(&path).is_ok_and(|metadata| {
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == uid()
            && metadata.mode() & 0o077 == 0
            && metadata.len() <= 16
            && fs::read_to_string(path)
                .is_ok_and(|value| value.trim().parse::<u32>().is_ok_and(|pid| pid > 1))
    })
}

fn record_boot_check(data_dir: &Path) -> Result<(), String> {
    let directory = private_directory(data_dir)?;
    let temporary = directory.join(format!(".launchd-boot-check-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .map_err(|error| error.to_string())?;
        writeln!(file, "{}", std::process::id()).map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        fs::rename(&temporary, boot_check_path(data_dir)).map_err(|error| error.to_string())
    })();
    let _ = fs::remove_file(temporary);
    result
}

fn boot_enabled(data_dir: &Path) -> bool {
    let path = marker(data_dir);
    fs::symlink_metadata(&path).is_ok_and(|metadata| {
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == uid()
            && metadata.mode() & 0o077 == 0
            && metadata.len() == 2
            && fs::read(&path).is_ok_and(|value| value == b"1\n")
    })
}

fn private_directory(data_dir: &Path) -> Result<PathBuf, String> {
    let directory = data_dir.join("service");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let metadata = fs::symlink_metadata(&directory).map_err(|error| error.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || metadata.uid() != uid() {
        return Err(
            "The runner service data directory must be a folder owned by your account".into(),
        );
    }
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    Ok(directory)
}

fn set_boot_enabled(data_dir: &Path, enabled: bool) -> Result<(), String> {
    let directory = private_directory(data_dir)?;
    let path = marker(data_dir);
    if enabled {
        // Atomic replacement also ensures a crash never leaves a partial marker.
        let temporary = directory.join(format!(".run-at-boot-{}", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&temporary)
                .map_err(|error| error.to_string())?;
            file.write_all(b"1\n").map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            fs::rename(&temporary, &path).map_err(|error| error.to_string())
        })();
        let _ = fs::remove_file(temporary);
        result
    } else {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn installed_for(data_dir: &Path) -> bool {
    let path = plist_path();
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return false;
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.uid() != 0
        || metadata.mode() & 0o022 != 0
        || metadata.len() > 128 * 1024
    {
        return false;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    text.contains(&format!("<!-- {MARKER}; UID={}; version=1 -->", uid()))
        && text.contains(&format!("<string>{}</string>", label()))
        && text.contains(&format!(
            "<string>{}</string>",
            xml_escape(&data_dir.to_string_lossy())
        ))
        && text.contains(&format!(
            "<string>{}</string>",
            xml_escape(
                &data_dir
                    .join("service/managed-runtime/llama-deck")
                    .to_string_lossy()
            )
        ))
        && text.contains(&format!(
            "<string>{}</string>",
            xml_escape(
                &data_dir
                    .join("service/managed-runtime/resources")
                    .to_string_lossy()
            )
        ))
        && text.contains(&format!("<string>{}</string>", activation_path().display()))
        && text.contains("<string>--launchd-managed</string>")
}

fn activation_ready() -> bool {
    let path = activation_path();
    let Some(parent) = path.parent() else {
        return false;
    };
    let secure_parent = fs::symlink_metadata(parent).is_ok_and(|metadata| {
        metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && metadata.uid() == 0
            && metadata.mode() & 0o022 == 0
    });
    secure_parent
        && fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.file_type().is_socket()
                && metadata.uid() == uid()
                && metadata.mode() & 0o777 == 0o600
        })
}

fn runtime_ready(data_dir: &Path) -> bool {
    let current = data_dir.join("service/managed-runtime");
    let Ok(link) = fs::symlink_metadata(&current) else {
        return false;
    };
    if !link.file_type().is_symlink() || link.uid() != uid() {
        return false;
    }
    let Ok(target) = fs::canonicalize(current) else {
        return false;
    };
    let Ok(generations) = fs::canonicalize(data_dir.join("service/runtime-generations")) else {
        return false;
    };
    target.parent() == Some(generations.as_path())
        && target.join("llama-deck").is_file()
        && target.join("resources/runtimes/llama-server").is_file()
        && target
            .join("resources/runtimes/runtime-manifest.json")
            .is_file()
}

async fn launchd_description() -> Option<String> {
    let mut command = tokio::process::Command::new("/bin/launchctl");
    command.args(["print", &job()]).kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn job_pid(description: &str) -> Option<i32> {
    description.lines().find_map(|line| {
        line.trim()
            .strip_prefix("pid = ")
            .and_then(|value| value.trim().parse::<i32>().ok())
            .filter(|pid| *pid > 1)
    })
}

pub(super) async fn system_status(data_dir: &Path) -> SystemServiceStatus {
    let data = data_dir.to_path_buf();
    let (installed, socket, runtime, enabled, daemon) = tokio::task::spawn_blocking(move || {
        (
            installed_for(&data),
            activation_ready(),
            runtime_ready(&data),
            boot_enabled(&data),
            daemon_available(&data),
        )
    })
    .await
    .unwrap_or((false, false, false, false, false));
    let description = if installed {
        launchd_description().await
    } else {
        None
    };
    let loaded = description.is_some();
    SystemServiceStatus {
        supported: uid() != 0
            && Path::new("/bin/launchctl").is_file()
            && Path::new("/usr/bin/osascript").is_file(),
        setup_required: true,
        installed,
        control_ready: installed && socket && runtime && loaded,
        enabled: installed && enabled,
        active: daemon || description.as_deref().and_then(job_pid).is_some(),
        mode: "service".into(),
        reason: Some(if installed && (!socket || !runtime || !loaded) {
            "The runner service registration is incomplete. Use Check setup to repair its launchd controls.".into()
        } else {
            WARNING.into()
        }),
        warning: None,
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_literal(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn persistent_paths(state: &CoreState) -> Result<(PathBuf, PathBuf), String> {
    let executable = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|error| error.to_string())?;
    let resources = fs::canonicalize(&state.resources)
        .map_err(|error| format!("Cannot resolve runtime resources: {error}"))?;
    for path in [&executable, &resources, &state.data_dir] {
        let value = path.to_string_lossy();
        if !path.is_absolute()
            || value.contains(['\n', '\r'])
            || [
                "/private/tmp/",
                "/tmp/",
                "/private/var/folders/",
                "/Volumes/",
            ]
            .iter()
            .any(|prefix| value.starts_with(prefix))
        {
            return Err("Install Llama Deck in Applications or build from a persistent source folder before setting up its runner service. Temporary folders and mounted disk images cannot host the service.".into());
        }
    }
    let mut bundled = state.settings_snapshot()?;
    bundled.runner_path.clear();
    let runtime = crate::runner::resolve_binary(&bundled, &resources)?;
    stage_runtime(&state.data_dir, &executable, &runtime)
}

fn source_stamp(executable: &Path, manifest: &[u8]) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::metadata(executable).map_err(|error| error.to_string())?;
    let modified = metadata
        .modified()
        .map_err(|error| error.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_nanos()
        .to_string();
    Ok(json!({
        "executable": executable,
        "length": metadata.len(),
        "modified": modified,
        "manifestSha256": format!("{:x}", Sha256::digest(manifest)),
    }))
}

fn copy_runtime_file(
    source: &Path,
    target: &Path,
    expected: Option<&str>,
    executable: bool,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::metadata(source)
        .map_err(|error| format!("Cannot read bundled runtime {}: {error}", source.display()))?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 * 1024 {
        return Err(format!(
            "Invalid bundled runtime file: {}",
            source.display()
        ));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut input = fs::File::open(source).map_err(|error| error.to_string())?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o700 } else { 0o600 })
        .open(target)
        .map_err(|error| error.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        output
            .write_all(&buffer[..count])
            .map_err(|error| error.to_string())?;
        hash.update(&buffer[..count]);
    }
    output.sync_all().map_err(|error| error.to_string())?;
    if expected.is_some_and(|expected| format!("{:x}", hash.finalize()) != expected) {
        return Err(format!("The bundled runtime changed or failed verification: {}. Prepare the runtime again before setting up its service.", source.display()));
    }
    Ok(())
}

/// launchd jobs cannot inherit the GUI's Desktop/Documents privacy grant.
/// A private, versioned copy keeps both source builds and packaged apps usable
/// without granting a background process access to those personal folders.
/// Only files declared by the bundled runtime manifest are copied; models and
/// arbitrary source/resource trees are never traversed.
fn stage_runtime(
    data_dir: &Path,
    executable: &Path,
    runtime: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let service = private_directory(data_dir)?;
    let runtime_root = fs::canonicalize(
        runtime
            .parent()
            .ok_or("Bundled runtime has no parent folder")?,
    )
    .map_err(|error| error.to_string())?;
    let manifest_path = runtime_root.join("runtime-manifest.json");
    let metadata = fs::metadata(&manifest_path)
        .map_err(|error| format!("Bundled runtime manifest is missing: {error}"))?;
    if !metadata.is_file() || metadata.len() > 256 * 1024 {
        return Err("Bundled runtime manifest is invalid".into());
    }
    let bytes = fs::read(&manifest_path).map_err(|error| error.to_string())?;
    let manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Invalid bundled runtime manifest: {error}"))?;
    let files = manifest
        .get("files")
        .and_then(Value::as_object)
        .filter(|files| !files.is_empty() && files.len() <= 1024)
        .ok_or("Bundled runtime manifest does not list its files")?;
    if manifest.get("platform").and_then(Value::as_str) != Some("darwin")
        || !files.contains_key("llama-server")
    {
        return Err("The bundled service runtime must be a verified macOS llama.cpp build".into());
    }
    let stamp = source_stamp(executable, &bytes)?;
    let current = service.join("managed-runtime");
    let generations = service.join("runtime-generations");
    fs::create_dir_all(&generations).map_err(|error| error.to_string())?;
    let generation_metadata =
        fs::symlink_metadata(&generations).map_err(|error| error.to_string())?;
    if !generation_metadata.is_dir()
        || generation_metadata.file_type().is_symlink()
        || generation_metadata.uid() != uid()
    {
        return Err("The managed runtime folder must belong to your account".into());
    }
    fs::set_permissions(&generations, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let generations = fs::canonicalize(generations).map_err(|error| error.to_string())?;
    if let Ok(existing) = fs::symlink_metadata(&current) {
        if !existing.file_type().is_symlink() || existing.uid() != uid() {
            return Err(
                "The managed runtime path is occupied by an unexpected file or folder".into(),
            );
        }
        if let Ok(target) = fs::canonicalize(&current) {
            let valid_generation = target.parent() == Some(generations.as_path());
            let existing_stamp = fs::read(target.join("source-stamp.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if valid_generation
                && existing_stamp.as_ref() == Some(&stamp)
                && target.join("llama-deck").is_file()
                && target.join("resources/runtimes/llama-server").is_file()
                && target
                    .join("resources/runtimes/runtime-manifest.json")
                    .is_file()
                && files
                    .keys()
                    .all(|name| target.join("resources/runtimes").join(name).is_file())
            {
                return Ok((current.join("llama-deck"), current.join("resources")));
            }
        }
    }
    let generation = generations.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&generation).map_err(|error| error.to_string())?;
    fs::set_permissions(&generation, fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let link = service.join(format!(".managed-runtime-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        copy_runtime_file(executable, &generation.join("llama-deck"), None, true)?;
        let destination = generation.join("resources/runtimes");
        for (name, hash) in files {
            let relative = Path::new(name);
            let expected = hash
                .as_str()
                .filter(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or("A bundled runtime file has no valid verification hash")?;
            if relative.as_os_str().is_empty()
                || !relative
                    .components()
                    .all(|component| matches!(component, std::path::Component::Normal(_)))
                || relative
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
            {
                return Err("The bundled runtime manifest contains an invalid file path".into());
            }
            let source =
                fs::canonicalize(runtime_root.join(relative)).map_err(|error| error.to_string())?;
            if !source.starts_with(&runtime_root) {
                return Err("A bundled runtime file points outside its runtime folder".into());
            }
            let executable = fs::metadata(&source)
                .map_err(|error| error.to_string())?
                .mode()
                & 0o111
                != 0;
            copy_runtime_file(
                &source,
                &destination.join(relative),
                Some(expected),
                executable,
            )?;
        }
        fs::write(destination.join("runtime-manifest.json"), &bytes)
            .map_err(|error| error.to_string())?;
        if source_stamp(executable, &bytes)? != stamp {
            return Err("The source build changed during runner setup. Finish building before retrying setup.".into());
        }
        fs::write(
            generation.join("source-stamp.json"),
            serde_json::to_vec(&stamp).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&generation, &link).map_err(|error| error.to_string())?;
        fs::rename(&link, &current).map_err(|error| error.to_string())?;
        prune_generations(&generations, &generation);
        Ok((current.join("llama-deck"), current.join("resources")))
    })();
    if result.is_err() {
        let _ = fs::remove_file(link);
        let _ = fs::remove_dir_all(generation);
    }
    result
}

fn prune_generations(root: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut previous = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path == current
                || uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err()
            {
                return None;
            }
            let metadata = fs::symlink_metadata(&path).ok()?;
            (metadata.is_dir() && !metadata.file_type().is_symlink() && metadata.uid() == uid())
                .then(|| (metadata.modified().unwrap_or(std::time::UNIX_EPOCH), path))
        })
        .collect::<Vec<_>>();
    previous.sort_by(|left, right| right.0.cmp(&left.0));
    // Retain the active generation and one previous generation for recovery.
    for (_, path) in previous.into_iter().skip(1) {
        let _ = fs::remove_dir_all(path);
    }
}

fn installer(state: &CoreState) -> Result<PathBuf, String> {
    let directory = private_directory(&state.data_dir)?;
    let path = directory.join("install-macos-service.sh");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o700)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|error| error.to_string())?;
    file.write_all(INSTALLER.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    Ok(path)
}

async fn administrative_action(state: &CoreState, operation: &str) -> Result<(), String> {
    let worker = state.clone();
    let preparing = operation == "prepare";
    let arguments = tokio::task::spawn_blocking(move || {
        let script = installer(&worker)?;
        let mut values = vec![
            "/bin/bash".to_owned(),
            script.to_string_lossy().into_owned(),
            if preparing {
                "prepare".into()
            } else {
                "remove".into()
            },
            uid().to_string(),
        ];
        if preparing {
            let (executable, resources) = persistent_paths(&worker)?;
            values.extend([
                executable.to_string_lossy().into_owned(),
                resources.to_string_lossy().into_owned(),
                worker.data_dir.to_string_lossy().into_owned(),
            ]);
        }
        Ok::<_, String>(values)
    })
    .await
    .map_err(|error| error.to_string())??;
    let shell = arguments
        .iter()
        .map(|value| shell_quote(value))
        .collect::<Vec<_>>()
        .join(" ");
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_literal(&shell)
    );
    let mut command = tokio::process::Command::new("/usr/bin/osascript");
    command.args(["-e", &script]).kill_on_drop(true);
    let output = match tokio::time::timeout(Duration::from_secs(180), command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(format!("Cannot open macOS service authorization: {error}")),
        Err(_) => {
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
            return Err("macOS service authorization timed out. Wait for it to finish, then check runner setup before another operation.".into());
        }
    };
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        if detail.contains("rollback is incomplete") || output.status.code().is_none() {
            state
                .gui_service_uncertain
                .store(true, std::sync::atomic::Ordering::Release);
        }
        let message = if detail.trim().is_empty() {
            "macOS authorization was cancelled or denied"
        } else {
            detail.trim()
        };
        Err(format!(
            "Runner service {operation} was not completed: {message}"
        ))
    }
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
            let worker = state.clone();
            tokio::task::spawn_blocking(move || worker.persist_settings(configuration))
                .await
                .map_err(|error| error.to_string())??
        }
    };
    let worker = state.clone();
    tokio::task::spawn_blocking(move || worker.persist_settings(saved))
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
        persist(state, configuration).await?;
    }
    Ok(())
}

pub(super) async fn prepare(state: CoreState) -> Result<SystemServiceStatus, String> {
    let existing = system_status(&state.data_dir).await;
    if existing.installed
        && existing.control_ready
        && !state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire)
    {
        reconcile(&state, existing.enabled).await?;
        return Ok(existing);
    }
    if !existing.supported {
        return Err("Runner service setup requires a normal macOS user account and launchd".into());
    }
    if existing.active {
        return Err(
            "Stop the runner from Llama Deck's tray menu before repairing its service installation"
                .into(),
        );
    }
    if existing.installed
        && !state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire)
        && activation_ready()
        && launchd_description().await.is_some()
    {
        // Missing private runtime files are the user's own data. Repair those
        // without rewriting an already valid root-owned launchd registration.
        let worker = state.clone();
        tokio::task::spawn_blocking(move || persistent_paths(&worker))
            .await
            .map_err(|error| error.to_string())??;
        let repaired = system_status(&state.data_dir).await;
        if repaired.control_ready {
            reconcile(&state, repaired.enabled).await?;
            return Ok(repaired);
        }
    }
    // Loading a repaired job must never start inference as an installation side
    // effect. Restore its boot preference after launchd's initial boot check.
    let before = boot_enabled(&state.data_dir);
    set_boot_enabled(&state.data_dir, false)?;
    match fs::remove_file(boot_check_path(&state.data_dir)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            let _ = set_boot_enabled(&state.data_dir, before);
            return Err(format!("Cannot reset the runner's boot check: {error}"));
        }
    }
    let result = administrative_action(&state, "prepare").await;
    if let Err(error) = result {
        let restored = set_boot_enabled(&state.data_dir, before);
        return Err(match restored {
            Ok(()) => error,
            Err(restore) => format!("{error}. Could not restore startup before login: {restore}"),
        });
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    loop {
        let status = system_status(&state.data_dir).await;
        // The RunAtLoad boot check must finish before restoring a true marker.
        if status.installed
            && status.control_ready
            && !status.active
            && boot_check_completed(&state.data_dir)
        {
            set_boot_enabled(&state.data_dir, before)?;
            reconcile(&state, before).await?;
            state
                .gui_service_uncertain
                .store(false, std::sync::atomic::Ordering::Release);
            return Ok(system_status(&state.data_dir).await);
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = set_boot_enabled(&state.data_dir, before);
            return Err("The runner service was installed, but launchd has not confirmed its controls. Check setup again; inference was not started.".into());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

pub(super) async fn install(
    state: CoreState,
    enabled: bool,
) -> Result<SystemServiceStatus, String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err("Complete runner service setup before changing startup before login".into());
    }
    let mut configuration = match forward(&state.data_dir, "get_settings", json!({})).await {
        Some(result) => result?,
        None => state.settings_snapshot()?,
    };
    let previous = configuration.clone();
    let before = boot_enabled(&state.data_dir);
    configuration.runner_before_login = enabled;
    if enabled {
        configuration.app_autostart = true;
        configuration.start_minimized = true;
        configuration.runner_autostart = true;
        configuration.close_to_tray = true;
    }
    persist(&state, configuration).await?;
    if let Err(error) = set_boot_enabled(&state.data_dir, enabled) {
        let restore = persist(&state, previous).await;
        let _ = set_boot_enabled(&state.data_dir, before);
        return Err(match restore {
            Ok(()) => error,
            Err(restore) => format!("{error}. Could not restore startup settings: {restore}"),
        });
    }
    Ok(system_status(&state.data_dir).await)
}

pub(super) async fn runner_action(state: CoreState, start: bool) -> Result<(), String> {
    let status = system_status(&state.data_dir).await;
    if !status.installed || !status.control_ready {
        return Err("Complete runner service setup in the app before using the runner".into());
    }
    if start {
        if daemon_available(&state.data_dir) {
            return forward::<()>(&state.data_dir, "start_runner", json!({}))
                .await
                .ok_or("The runner control channel disappeared")?;
        }
        // Socket activation is authorized by filesystem ownership and launchd's
        // UserName. There is no admin dialog, shell or implicit setup here.
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut activated = false;
            loop {
                if let Some(Ok(_)) = forward::<Value>(&state.data_dir, "ping", json!({})).await {
                    return Ok::<(), String>(());
                }
                // A previous Stop may have closed IPC just before launchd
                // reaps its process. Wait until that process exits, then send
                // this Start's activation instead of losing the new request.
                if !activated && launchd_description().await.as_deref().and_then(job_pid).is_none() {
                    // The OS registration is already installed. Refresh only
                    // our private runtime copy for changed app/source builds;
                    // no system integration or administrator action occurs.
                    let worker = state.clone();
                    tokio::task::spawn_blocking(move || persistent_paths(&worker)).await.map_err(|error| error.to_string())??;
                    let connection = tokio::time::timeout(Duration::from_secs(5), tokio::net::UnixStream::connect(activation_path()))
                        .await.map_err(|_| "The runner activation connection timed out".to_string())?
                        .map_err(|error| format!("Cannot activate the runner service: {error}"))?;
                    drop(connection);
                    activated = true;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }).await.map_err(|_| "The runner service did not open its control channel. Check Activity for the launchd startup error.".to_string())?
    } else {
        if let Some(result) = forward::<()>(&state.data_dir, "stop_runner", json!({})).await {
            result?;
        } else if let Some(pid) = launchd_description().await.as_deref().and_then(job_pid) {
            // A crashed/unresponsive startup still belongs to the normal user;
            // SIGTERM is already authorized by the kernel, without elevation.
            if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
                return Err(format!(
                    "Cannot stop the runner service: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        unix::wait_for_shutdown(&state.data_dir).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while launchd_description()
            .await
            .as_deref()
            .and_then(job_pid)
            .is_some()
        {
            if tokio::time::Instant::now() >= deadline {
                return Err("The runner service is still stopping".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }
}

pub(super) async fn remove(state: CoreState) -> Result<SystemServiceStatus, RemovalError> {
    let existing = system_status(&state.data_dir).await;
    let system_artifacts = [
        plist_path(),
        activation_path()
            .parent()
            .expect("activation has a parent")
            .to_path_buf(),
        PathBuf::from(format!("/private/var/log/llama-deck-{}", uid())),
    ]
    .iter()
    .any(|path| fs::symlink_metadata(path).is_ok());
    if !existing.installed && !system_artifacts {
        let mut result = existing;
        if let Err(error) = cleanup_private_installation(&state.data_dir) {
            result.warning = Some(error);
        }
        return Ok(result);
    }
    if let Err(mut message) = administrative_action(&state, "remove").await {
        let uncertain = state
            .gui_service_uncertain
            .load(std::sync::atomic::Ordering::Acquire);
        let restored = system_status(&state.data_dir).await;
        // A rolled-back uninstall reloads the old job. If it had been started
        // manually with boot startup off, RunAtLoad correctly stays idle; restore
        // that prior running state through the same unprivileged Start path.
        if !uncertain && existing.active && restored.installed && restored.control_ready {
            if let Err(error) = runner_action(state.clone(), true).await {
                message = format!("{message}. The installed service was restored, but its previous running state could not be restored: {error}");
            }
        }
        return Err(RemovalError {
            message,
            restore_login: !uncertain && restored.installed,
            registration_removed: false,
        });
    }
    state
        .gui_service_uncertain
        .store(false, std::sync::atomic::Ordering::Release);
    let mut result = system_status(&state.data_dir).await;
    if result.installed || launchd_description().await.is_some() {
        state
            .gui_service_uncertain
            .store(true, std::sync::atomic::Ordering::Release);
        return Err(RemovalError { message: "macOS has not confirmed runner service removal. Check setup before starting it again.".into(), restore_login: false, registration_removed: false });
    }
    if let Err(error) = unix::wait_for_shutdown(&state.data_dir).await {
        result.warning = Some(format!(
            "The service was removed, but its process has not finished exiting: {error}"
        ));
        // An exiting runner may still be executing its staged binary. Keep
        // that cache until a subsequent removal confirms it has stopped.
        return Ok(result);
    }
    if let Err(error) = cleanup_private_installation(&state.data_dir) {
        result.warning = Some(error);
    }
    Ok(result)
}

/// Remove only files created for launchd integration, after its process exits.
/// Unknown files, model weights, source trees and symlink targets are retained.
fn cleanup_private_installation(data_dir: &Path) -> Result<(), String> {
    let service = data_dir.join("service");
    let metadata = match fs::symlink_metadata(&service) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "Cannot inspect the removed service's files: {error}"
            ))
        }
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() || metadata.uid() != uid() {
        return Err("The service was removed, but an unexpected service cache was retained".into());
    }
    let remove_file = |path: &Path| -> Result<(), String> {
        match fs::symlink_metadata(path) {
            Ok(value)
                if value.is_file() && !value.file_type().is_symlink() && value.uid() == uid() =>
            {
                fs::remove_file(path)
                    .map_err(|error| format!("Cannot remove {}: {error}", path.display()))
            }
            Ok(_) => Ok(()), // Never traverse a replacement or foreign file.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    };
    let current = service.join("managed-runtime");
    match fs::symlink_metadata(&current) {
        Ok(value) if value.file_type().is_symlink() && value.uid() == uid() => {
            fs::remove_file(&current).map_err(|error| error.to_string())?;
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
        _ => {}
    }
    let generations = service.join("runtime-generations");
    if fs::symlink_metadata(&generations).is_ok_and(|value| {
        value.is_dir() && !value.file_type().is_symlink() && value.uid() == uid()
    }) {
        for entry in fs::read_dir(&generations).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err() {
                continue;
            }
            let generation = entry.path();
            let resources = generation.join("resources");
            let runtimes = resources.join("runtimes");
            let owned_directory = |path: &Path| {
                fs::symlink_metadata(path).is_ok_and(|value| {
                    value.is_dir() && !value.file_type().is_symlink() && value.uid() == uid()
                })
            };
            if !owned_directory(&generation)
                || !owned_directory(&resources)
                || !owned_directory(&runtimes)
            {
                continue;
            }
            let manifest_path = runtimes.join("runtime-manifest.json");
            let manifest = fs::symlink_metadata(&manifest_path)
                .ok()
                .filter(|value| {
                    value.is_file()
                        && !value.file_type().is_symlink()
                        && value.uid() == uid()
                        && value.len() <= 256 * 1024
                })
                .and_then(|_| fs::read(&manifest_path).ok())
                .and_then(|value| serde_json::from_slice::<Value>(&value).ok());
            let Some(manifest) = manifest
                .filter(|value| value.get("platform").and_then(Value::as_str) == Some("darwin"))
            else {
                continue;
            };
            let Some(files) = manifest
                .get("files")
                .and_then(Value::as_object)
                .filter(|files| !files.is_empty() && files.len() <= 1024)
            else {
                continue;
            };
            for name in files.keys() {
                let relative = Path::new(name);
                if relative.as_os_str().is_empty()
                    || !relative
                        .components()
                        .all(|part| matches!(part, std::path::Component::Normal(_)))
                    || relative
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
                {
                    continue;
                }
                let destination = runtimes.join(relative);
                let mut parent = destination.parent();
                let mut protected = true;
                while let Some(path) = parent {
                    if path == runtimes {
                        break;
                    }
                    if !owned_directory(path) {
                        protected = false;
                        break;
                    }
                    parent = path.parent();
                }
                if protected {
                    remove_file(&destination)?;
                    // Only empty, already inspected runtime subdirectories.
                    let mut parent = destination.parent();
                    while let Some(path) = parent {
                        if path == runtimes {
                            break;
                        }
                        let _ = fs::remove_dir(path);
                        parent = path.parent();
                    }
                }
            }
            remove_file(&manifest_path)?;
            remove_file(&generation.join("llama-deck"))?;
            remove_file(&generation.join("source-stamp.json"))?;
            for directory in [&runtimes, &resources, &generation] {
                let _ = fs::remove_dir(directory);
            }
        }
        let _ = fs::remove_dir(&generations);
    }
    for name in [
        "run-at-boot",
        "launchd-boot-check",
        "install-macos-service.sh",
    ] {
        remove_file(&service.join(name))?;
    }
    // Unix IPC files are removed by their owning daemon on shutdown. Removing
    // an empty cache is safe; a live desktop runner or unknown files keep it.
    let _ = fs::remove_dir(&service);
    Ok(())
}

fn launchd_should_start(boot: bool, activation: bool) -> bool {
    boot || activation
}

fn consume_activations(listener: &UnixListener) -> Result<bool, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let mut activated = false;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let mut peer_uid = 0;
                let mut peer_gid = 0;
                if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut peer_uid, &mut peer_gid) }
                    == 0
                    && peer_uid == uid()
                {
                    activated = true;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(activated),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("Cannot consume launchd activation: {error}")),
        }
    }
}

/// Called before constructing CoreState or initializing any desktop framework.
/// `--launchd-managed` cannot be used outside the actual registered launchd job.
pub(super) fn run_launchd_headless(mut arguments: Vec<String>) -> Result<(), String> {
    if uid() == 0 {
        return Err("The runner service must run as its normal user, never root".into());
    }
    let positions: Vec<usize> = arguments
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (value == "--launchd-managed").then_some(index))
        .collect();
    if positions.len() != 1 {
        return Err("Expected one --launchd-managed argument".into());
    }
    arguments.remove(positions[0]);
    let data = arguments
        .windows(2)
        .find(|pair| pair[0] == "--data-dir")
        .map(|pair| PathBuf::from(&pair[1]))
        .filter(|path| path.is_absolute())
        .ok_or("Managed runner requires an absolute data directory")?;
    #[link(name = "System")]
    unsafe extern "C" {
        fn launch_activate_socket(
            name: *const libc::c_char,
            fds: *mut *mut libc::c_int,
            count: *mut libc::size_t,
        ) -> libc::c_int;
    }
    let mut fds: *mut libc::c_int = std::ptr::null_mut();
    let mut count = 0;
    let error = unsafe { launch_activate_socket(c"Activation".as_ptr(), &mut fds, &mut count) };
    if error != 0 {
        return Err(format!(
            "This runner must be started by its installed launchd service: {}",
            std::io::Error::from_raw_os_error(error)
        ));
    }
    if fds.is_null() || count != 1 {
        if !fds.is_null() {
            for index in 0..count {
                unsafe {
                    libc::close(*fds.add(index));
                }
            }
            unsafe {
                libc::free(fds.cast());
            }
        }
        return Err("launchd supplied an unexpected runner activation socket".into());
    }
    let fd = unsafe { *fds };
    unsafe {
        libc::free(fds.cast());
    }
    let listener = unsafe { UnixListener::from_raw_fd(fd) };
    let activation = consume_activations(&listener)?;
    record_boot_check(&data)?;
    if launchd_should_start(boot_enabled(&data), activation) {
        // Another app instance may request Start while initialization is still
        // in flight. Drain those redundant connections throughout this lifetime
        // so launchd has no pending event that would undo an explicit Stop.
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let draining = finished.clone();
        let thread = std::thread::spawn(move || {
            while !draining.load(std::sync::atomic::Ordering::Acquire) {
                let _ = consume_activations(&listener);
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = consume_activations(&listener);
        });
        let result = unix::run_headless(arguments);
        finished.store(true, std::sync::atomic::Ordering::Release);
        let _ = thread.join();
        result
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_check_starts_only_for_an_enabled_preference_or_explicit_activation() {
        assert!(!launchd_should_start(false, false));
        assert!(launchd_should_start(true, false));
        assert!(launchd_should_start(false, true));
        assert!(launchd_should_start(true, true));
    }

    #[test]
    fn boot_preference_is_private_and_can_be_changed_without_installing_anything() {
        let directory = std::env::temp_dir().join(format!(
            "llama-deck-launchd-marker-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir(&directory).unwrap();
        assert!(!boot_enabled(&directory));
        set_boot_enabled(&directory, true).unwrap();
        assert!(boot_enabled(&directory));
        assert_eq!(
            fs::metadata(marker(&directory)).unwrap().mode() & 0o777,
            0o600
        );
        set_boot_enabled(&directory, false).unwrap();
        assert!(!boot_enabled(&directory));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn activation_connection_is_consumed_so_stopping_does_not_relaunch_the_runner() {
        let directory = PathBuf::from("/tmp").join(format!("ld-launchd-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("activation.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let probe = listener.try_clone().unwrap();
        let stream = std::os::unix::net::UnixStream::connect(path).unwrap();
        assert!(consume_activations(&listener).unwrap());
        assert!(!consume_activations(&probe).unwrap());
        drop(stream);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn native_authorization_preserves_shell_metacharacters_as_literal_arguments() {
        assert_eq!(shell_quote("a'b $HOME `cmd`"), "'a'\\''b $HOME `cmd`'");
        assert_eq!(
            applescript_literal("say \"hello\" \\ path"),
            "\"say \\\"hello\\\" \\\\ path\""
        );
        assert_eq!(
            xml_escape("Qwen & <model> \" '"),
            "Qwen &amp; &lt;model&gt; &quot; &apos;"
        );
    }

    fn staged_fixture() -> (PathBuf, PathBuf, PathBuf) {
        use sha2::{Digest, Sha256};
        let root = std::env::temp_dir().join(format!("ld-runtime-stage-{}", uuid::Uuid::new_v4()));
        let runtime = root.join("source/resources/runtimes");
        fs::create_dir_all(&runtime).unwrap();
        let executable = root.join("source/llama-deck");
        fs::write(&executable, b"first app binary").unwrap();
        fs::write(runtime.join("llama-server"), b"runtime binary").unwrap();
        fs::set_permissions(
            runtime.join("llama-server"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        let manifest = json!({"platform":"darwin", "files":{"llama-server":format!("{:x}", Sha256::digest(b"runtime binary"))}});
        fs::write(
            runtime.join("runtime-manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        (root, executable, runtime.join("llama-server"))
    }

    #[test]
    fn staging_verifies_only_runtime_files_and_keeps_two_generations() {
        let (root, executable, runtime) = staged_fixture();
        fs::write(
            runtime.parent().unwrap().join("private-model.gguf"),
            b"do not copy",
        )
        .unwrap();
        let data = root.join("data");
        let (first, resources) = stage_runtime(&data, &executable, &runtime).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first app binary");
        assert_eq!(
            fs::read(resources.join("runtimes/llama-server")).unwrap(),
            b"runtime binary"
        );
        assert!(!resources.join("runtimes/private-model.gguf").exists());
        let generation = fs::canonicalize(first.parent().unwrap()).unwrap();
        stage_runtime(&data, &executable, &runtime).unwrap();
        assert_eq!(
            fs::canonicalize(first.parent().unwrap()).unwrap(),
            generation,
            "unchanged builds reuse the verified runtime copy"
        );
        fs::remove_file(resources.join("runtimes/runtime-manifest.json")).unwrap();
        stage_runtime(&data, &executable, &runtime).unwrap();
        assert!(
            resources.join("runtimes/runtime-manifest.json").is_file(),
            "missing private runtime files can be restored without reinstalling the OS job"
        );
        fs::write(&executable, b"second changed app binary").unwrap();
        stage_runtime(&data, &executable, &runtime).unwrap();
        fs::write(&executable, b"third changed app binary again").unwrap();
        stage_runtime(&data, &executable, &runtime).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"third changed app binary again");
        assert_eq!(
            fs::read_dir(data.join("service/runtime-generations"))
                .unwrap()
                .count(),
            2
        );
        assert_eq!(
            fs::read(runtime.parent().unwrap().join("private-model.gguf")).unwrap(),
            b"do not copy"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_staging_preserves_the_previous_runtime_and_source_files() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let (installed, _) = stage_runtime(&data, &executable, &runtime).unwrap();
        let previous = fs::canonicalize(installed.parent().unwrap()).unwrap();
        fs::write(&executable, b"changed app source").unwrap();
        fs::write(&runtime, b"corrupt runtime").unwrap();
        assert!(stage_runtime(&data, &executable, &runtime).is_err());
        assert_eq!(
            fs::canonicalize(installed.parent().unwrap()).unwrap(),
            previous
        );
        assert_eq!(fs::read(installed).unwrap(), b"first app binary");
        assert_eq!(fs::read(executable).unwrap(), b"changed app source");
        assert_eq!(
            fs::read_dir(data.join("service/runtime-generations"))
                .unwrap()
                .count(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_private_service_cache_preserves_models_data_and_unknown_files() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        let (installed, _) = stage_runtime(&data, &executable, &runtime).unwrap();
        let generation = fs::canonicalize(installed.parent().unwrap()).unwrap();
        let models = data.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("keep.gguf"), b"model bytes").unwrap();
        fs::write(data.join("settings.json"), b"settings and credentials").unwrap();
        fs::write(
            generation.join("resources/runtimes/keep.gguf"),
            b"user-added model",
        )
        .unwrap();
        fs::write(data.join("service/keep-user-file"), b"unknown data").unwrap();
        for name in [
            "run-at-boot",
            "launchd-boot-check",
            "install-macos-service.sh",
        ] {
            fs::write(data.join("service").join(name), b"managed helper").unwrap();
        }
        cleanup_private_installation(&data).unwrap();
        assert!(!data.join("service/managed-runtime").exists());
        assert!(!generation.join("llama-deck").exists());
        assert!(!generation.join("source-stamp.json").exists());
        assert!(!generation.join("resources/runtimes/llama-server").exists());
        assert_eq!(fs::read(models.join("keep.gguf")).unwrap(), b"model bytes");
        assert_eq!(
            fs::read(data.join("settings.json")).unwrap(),
            b"settings and credentials"
        );
        assert_eq!(
            fs::read(generation.join("resources/runtimes/keep.gguf")).unwrap(),
            b"user-added model"
        );
        assert_eq!(
            fs::read(data.join("service/keep-user-file")).unwrap(),
            b"unknown data"
        );
        assert!(runtime.exists() && executable.exists());
        cleanup_private_installation(&data).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_service_cleanup_removes_an_unmodified_generation_without_following_aliases() {
        let (root, executable, runtime) = staged_fixture();
        let data = root.join("data");
        stage_runtime(&data, &executable, &runtime).unwrap();
        cleanup_private_installation(&data).unwrap();
        assert!(!data.join("service").exists());
        let model_directory = root.join("private-models");
        fs::create_dir_all(&model_directory).unwrap();
        fs::write(model_directory.join("keep.gguf"), b"private model").unwrap();
        std::os::unix::fs::symlink(&model_directory, data.join("service")).unwrap();
        assert!(cleanup_private_installation(&data).is_err());
        assert_eq!(
            fs::read(model_directory.join("keep.gguf")).unwrap(),
            b"private model"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn macos_installer_never_runs_the_engine_as_root_or_enables_keepalive() {
        assert!(INSTALLER.contains("<key>UserName</key>"));
        assert!(INSTALLER.contains("<key>SockPathOwner</key><integer>$target_uid</integer>"));
        assert!(INSTALLER.contains("<key>SockPathMode</key><integer>384</integer>"));
        assert!(INSTALLER.contains("<key>KeepAlive</key><false/>"));
        assert!(INSTALLER.contains("<key>RunAtLoad</key><true/>"));
        assert!(!INSTALLER.contains("NOPASSWD"));
    }
}
