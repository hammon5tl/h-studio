//! Read-only hardware/library evidence. SDK installation is never attempted.
use super::archive;
use crate::settings::Settings;
#[cfg(unix)]
use std::ffi::CString;
use std::{
    ffi::{c_int, c_void, CStr},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) struct ExistingLibrary {
    pub path: PathBuf,
    pub name: String,
    pub sha256: String,
}

pub(super) fn probe_runtime(
    binary: &Path,
    settings: &Settings,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    if let Some(cancel) = cancel { archive::cancelled(cancel)?; }
    let mut command = Command::new(binary);
    command
        .arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::runner::runtime_selection::configure_environment(&mut command, binary, settings)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Cannot inspect the acceleration component")?;
    let collect = |stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = vec![];
            let _ = stream.take(128 * 1024).read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = collect(Box::new(child.stdout.take().unwrap()));
    let stderr = collect(Box::new(child.stderr.take().unwrap()));
    let budget = crate::runner::runtime_selection::device_probe_budget(Duration::from_secs(20));
    let status = wait_for_probe(&mut child, budget, cancel)?;
    let output = format!(
        "{}\n{}",
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default()
    );
    if !status.success() {
        return Err(
            "The acceleration component could not initialize. Check the GPU driver and retry."
                .into(),
        );
    }
    Ok(output)
}

fn wait_for_probe(
    child: &mut std::process::Child,
    budget: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<std::process::ExitStatus, String> {
    let deadline = Instant::now() + budget;
    loop {
        let cancelled = cancel.is_some_and(|cancel| cancel.load(std::sync::atomic::Ordering::Relaxed));
        let result = child.try_wait();
        if !cancelled {
            match &result {
                Ok(Some(status)) => return Ok(*status),
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(30));
                    continue;
                }
                _ => {}
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        return Err(if cancelled {
            "Acceleration setup cancelled".into()
        } else if result.is_err() {
            "Cannot inspect the acceleration component".into()
        } else {
            "Acceleration device detection timed out. Check the GPU driver and retry.".into()
        });
    }
}

#[cfg(target_os = "linux")]
fn capture(binary: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().eq_ignore_ascii_case("PSModulePath") {
                command.env_remove(name);
            }
        }
    }
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = vec![];
        let _ = stdout.take(256 * 1024).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success().then(|| reader.join().unwrap_or_default()),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

pub(super) fn intel_gpu_ready() -> bool {
    #[cfg(windows)]
    {
        let devices = crate::gpu_memory::sample();
        let intel = |name: &str| name.to_ascii_lowercase().contains("intel");
        if !devices.iter().any(|gpu| intel(&gpu.name)) {
            return false;
        }
        if devices.iter().any(|gpu| {
            !intel(&gpu.name) && gpu.memory_kind == crate::gpu_memory::MemoryKind::Dedicated
        }) && !devices.iter().any(|gpu| {
            intel(&gpu.name) && gpu.memory_kind == crate::gpu_memory::MemoryKind::Dedicated
        }) {
            return false;
        }
        let Some(library) = Library::system("ze_loader.dll") else {
            return false;
        };
        unsafe {
            let Some(init): Option<unsafe extern "system" fn(u32) -> c_int> =
                library.symbol(c"zeInit")
            else {
                return false;
            };
            let Some(drivers): Option<
                unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> c_int,
            > = library.symbol(c"zeDriverGet") else {
                return false;
            };
            let Some(gpus): Option<
                unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> c_int,
            > = library.symbol(c"zeDeviceGet") else {
                return false;
            };
            let mut count = 0;
            if init(1) != 0
                || drivers(&mut count, std::ptr::null_mut()) != 0
                || !(1..=32).contains(&count)
            {
                return false;
            }
            let mut handles = vec![std::ptr::null_mut(); count as usize];
            if drivers(&mut count, handles.as_mut_ptr()) != 0 {
                return false;
            }
            // zeInit(GPU_ONLY) excludes non-GPU drivers. Require an actual
            // enumerated device too, rather than merely the installed loader.
            if !handles.into_iter().any(|driver| {
                let mut count = 0;
                !driver.is_null()
                    && gpus(driver, &mut count, std::ptr::null_mut()) == 0
                    && (1..=128).contains(&count)
            }) {
                return false;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(super) fn hip_gpu_ready() -> bool {
    // Vulkan remains the recommended AMD path. HIP is proposed only as a CPU
    // fallback with a supported GPU and the matching installed ROCm stack.
    #[cfg(target_os = "linux")]
    {
        let roots = [
            PathBuf::from("/opt/rocm"),
            std::env::var_os("ROCM_PATH")
                .map(PathBuf::from)
                .unwrap_or_default(),
        ];
        let supported = [
            "gfx1010", "gfx1011", "gfx1012", "gfx1030", "gfx1031", "gfx1032", "gfx1033", "gfx1034",
            "gfx1035", "gfx1036", "gfx1100", "gfx1101", "gfx1102", "gfx1103", "gfx1150", "gfx1151",
            "gfx1152", "gfx1153", "gfx1200", "gfx1201",
        ];
        for root in roots {
            if !trusted_root(&root) {
                continue;
            }
            let version = fs::read_to_string(root.join(".info/version")).unwrap_or_default();
            if !version.trim().starts_with("10.0.") {
                continue;
            }
            if !root.join("lib/libhipblas.so").exists() || !root.join("lib/librocblas.so").exists()
            {
                continue;
            }
            let Some(output) = capture(&root.join("bin/rocminfo"), &[]) else {
                continue;
            };
            let found: Vec<_> = output
                .lines()
                .filter_map(|line| line.trim().strip_prefix("Name:"))
                .map(str::trim)
                .filter(|name| name.starts_with("gfx"))
                .collect();
            if !found.is_empty() && found.iter().all(|name| supported.contains(name)) {
                return true;
            }
        }
    }
    false
}

fn version(value: &str) -> Option<(u32, u32)> {
    let mut parts = value.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

pub(super) fn existing_cuda_libraries(required: &str) -> Vec<ExistingLibrary> {
    let Some(required) = version(required) else {
        return vec![];
    };
    for root in cuda_roots(required) {
        if !trusted_root(&root) {
            continue;
        }
        let metadata = fs::read(root.join("version.json"))
            .ok()
            .filter(|bytes| bytes.len() < 128 * 1024)
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        let declared = metadata
            .as_ref()
            .and_then(|value| value["cuda"]["version"].as_str())
            .and_then(version);
        if !declared.is_some_and(|v| v.0 == required.0 && v >= required) {
            continue;
        }
        let major = required.0;
        let names: Vec<String> = if cfg!(windows) {
            vec![
                format!("cudart64_{major}.dll"),
                format!("cublas64_{major}.dll"),
                format!("cublasLt64_{major}.dll"),
            ]
        } else {
            vec![
                format!("libcudart.so.{major}"),
                format!("libcublas.so.{major}"),
                format!("libcublasLt.so.{major}"),
            ]
        };
        let directories = if cfg!(windows) {
            vec![root.join("bin"), root.join(format!("bin/{major}"))]
        } else {
            vec![root.join("lib64"), root.join("targets/x86_64-linux/lib")]
        };
        for directory in directories {
            let files: Option<Vec<_>> = names
                .iter()
                .map(|name| {
                    let path = directory.join(name).canonicalize().ok()?;
                    let root = root.canonicalize().ok()?;
                    if !path.starts_with(root) || !path.is_file() || !trusted_root(&path) {
                        return None;
                    }
                    Some((path, name.clone()))
                })
                .collect();
            let Some(files) = files else {
                continue;
            };
            #[cfg(windows)]
            if !nvidia_signatures(&files) {
                continue;
            }
            if !library_versions(&files, required) {
                continue;
            }
            let verified: Result<Vec<_>, _> = files
                .into_iter()
                .map(|(path, name)| {
                    super::hash(&path).map(|sha256| ExistingLibrary { path, name, sha256 })
                })
                .collect();
            if let Ok(files) = verified {
                return files;
            }
        }
    }
    vec![]
}
fn cuda_roots(_required: (u32, u32)) -> Vec<PathBuf> {
    let mut roots = vec![];
    for variable in ["CUDA_PATH", "CUDA_HOME"] {
        if let Some(root) = std::env::var_os(variable) {
            roots.push(PathBuf::from(root));
        }
    }
    #[cfg(target_os = "linux")]
    {
        roots.extend([
            PathBuf::from(format!("/usr/local/cuda-{}.{}", _required.0, _required.1)),
            PathBuf::from("/usr/local/cuda"),
        ]);
    }
    #[cfg(windows)]
    {
        if let Some(programs) = program_files() {
            let directory = programs.join("NVIDIA GPU Computing Toolkit/CUDA");
            if let Ok(entries) = fs::read_dir(directory) {
                roots.extend(entries.flatten().take(32).map(|entry| entry.path()));
            }
        }
    }
    roots
}
fn trusted_root(path: &Path) -> bool {
    let Ok(path) = path.canonicalize() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        for ancestor in path.ancestors() {
            let Ok(metadata) = fs::metadata(ancestor) else {
                return false;
            };
            if metadata.uid() != 0 || metadata.permissions().mode() & 0o022 != 0 {
                return false;
            }
        }
        true
    }
    #[cfg(windows)]
    {
        program_files()
            .and_then(|p| p.canonicalize().ok())
            .is_some_and(|programs| {
                path.starts_with(programs.join("NVIDIA GPU Computing Toolkit/CUDA"))
            })
    }
}
#[cfg(windows)]
fn program_files() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    unsafe {
        let mut pointer = std::ptr::null_mut();
        if windows_sys::Win32::UI::Shell::SHGetKnownFolderPath(
            &windows_sys::Win32::UI::Shell::FOLDERID_ProgramFiles,
            0,
            std::ptr::null_mut(),
            &mut pointer,
        ) < 0
            || pointer.is_null()
        {
            return None;
        }
        let mut length = 0;
        while *pointer.add(length) != 0 {
            length += 1;
            if length > 32768 {
                windows_sys::Win32::System::Com::CoTaskMemFree(pointer.cast());
                return None;
            }
        }
        let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
            pointer, length,
        )));
        windows_sys::Win32::System::Com::CoTaskMemFree(pointer.cast());
        Some(path)
    }
}
#[cfg(windows)]
fn nvidia_signatures(files: &[(PathBuf, String)]) -> bool {
    let script = r#"$ErrorActionPreference='Stop';Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1');$paths=ConvertFrom-Json $env:HSTUDIO_ACCELERATION_LIBRARIES;$trusted=@('S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464');$writes=[System.Security.AccessControl.FileSystemRights]'Write,Delete,DeleteSubdirectoriesAndFiles,ChangePermissions,TakeOwnership';foreach($file in $paths){$signature=Get-AuthenticodeSignature -LiteralPath $file;if($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'NVIDIA Corporation'){exit 1};$item=Get-Item -LiteralPath $file;while($item){$acl=Get-Acl -LiteralPath $item.FullName;$owner=$acl.GetOwner([System.Security.Principal.SecurityIdentifier]).Value;if($trusted -notcontains $owner){exit 1};foreach($rule in $acl.GetAccessRules($true,$true,[System.Security.Principal.SecurityIdentifier])){if($rule.AccessControlType -eq 'Allow' -and ($rule.PropagationFlags -band [System.Security.AccessControl.PropagationFlags]::InheritOnly) -eq 0 -and ($rule.FileSystemRights -band $writes) -ne 0 -and $trusted -notcontains $rule.IdentityReference.Value){exit 1}};$stop=$env:HSTUDIO_ACCELERATION_TRUST_ROOT;if($item.FullName -eq $stop){break};$item=if($item.PSIsContainer){$item.Parent}else{$item.Directory}}};Write-Output verified"#;
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let paths = serde_json::to_string(
        &files
            .iter()
            .map(|(path, _)| path.to_string_lossy())
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encoded,
        ])
        .env("HSTUDIO_ACCELERATION_LIBRARIES", paths)
        .env(
            "HSTUDIO_ACCELERATION_TRUST_ROOT",
            program_files().unwrap_or_default(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x08000000);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().eq_ignore_ascii_case("PSModulePath") {
            command.env_remove(name);
        }
    }
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}
fn library_versions(files: &[(PathBuf, String)], required: (u32, u32)) -> bool {
    if files.len() != 3 {
        return false;
    }
    let Some(runtime) = Library::path(&files[0].0) else {
        return false;
    };
    let Some(lt) = Library::path(&files[2].0) else {
        return false;
    };
    let Some(blas) = Library::path(&files[1].0) else {
        return false;
    };
    unsafe {
        let Some(runtime_version): Option<unsafe extern "system" fn(*mut c_int) -> c_int> =
            runtime.symbol(c"cudaRuntimeGetVersion")
        else {
            return false;
        };
        let Some(property): Option<unsafe extern "system" fn(c_int, *mut c_int) -> c_int> =
            blas.symbol(c"cublasGetProperty")
        else {
            return false;
        };
        let Some(lt_version): Option<unsafe extern "system" fn() -> usize> =
            lt.symbol(c"cublasLtGetVersion")
        else {
            return false;
        };
        let mut rv = 0;
        let mut major = 0;
        let mut minor = 0;
        if runtime_version(&mut rv) != 0
            || property(0, &mut major) != 0
            || property(1, &mut minor) != 0
        {
            return false;
        }
        let lt = lt_version();
        rv / 1000 == required.0 as i32
            && rv >= ((required.0 * 1000 + required.1 * 10) as i32)
            && major == required.0 as i32
            && (minor as u32) >= required.1
            && lt / 10000 == required.0 as usize
            && (lt / 100 % 100) >= required.1 as usize
    }
}
pub(super) fn copy_existing(
    existing: &ExistingLibrary,
    target: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    archive::cancelled(cancel)?;
    if super::hash_cancelled(&existing.path, cancel)? != existing.sha256 {
        return Err(
            "Installed CUDA libraries changed during setup. Retry to check them again.".into(),
        );
    }
    super::private_dir(target.parent().ok_or("Invalid CUDA library path")?)?;
    super::copy_file(&existing.path, target, cancel)?;
    if super::hash_cancelled(target, cancel)? != existing.sha256 {
        return Err("Could not verify the prepared CUDA library".into());
    }
    Ok(())
}

struct Library(usize);
impl Library {
    fn path(path: &Path) -> Option<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let handle = unsafe {
                windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(
                    path.as_ptr(),
                    std::ptr::null_mut(),
                    windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            // Construct an owning handle only after LoadLibraryExW succeeds. then_some
            // eagerly constructs and drops its argument on failure, invoking FreeLibrary(NULL).
            (!handle.is_null()).then(|| Self(handle as usize))
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let path = CString::new(path.as_os_str().as_bytes()).ok()?;
            let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            // Construct an owning handle only after dlopen succeeds. then_some eagerly
            // constructs and drops its argument on failure, invoking dlclose(NULL).
            (!handle.is_null()).then(|| Self(handle as usize))
        }
    }
    #[cfg(windows)]
    fn system(name: &str) -> Option<Self> {
        let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        let handle = unsafe {
            windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        // Construct an owning handle only after LoadLibraryExW succeeds. then_some
        // eagerly constructs and drops its argument on failure, invoking FreeLibrary(NULL).
        (!handle.is_null()).then(|| Self(handle as usize))
    }
    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Option<T> {
        #[cfg(unix)]
        let pointer = unsafe { libc::dlsym(self.0 as *mut c_void, name.as_ptr()) };
        #[cfg(windows)]
        let pointer = unsafe {
            windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                self.0 as *mut c_void,
                name.as_ptr().cast::<u8>(),
            )
        }
        .map(|f| f as *const () as *mut c_void)
        .unwrap_or(std::ptr::null_mut());
        if pointer.is_null() || std::mem::size_of::<T>() != std::mem::size_of::<*mut c_void>() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&pointer) })
        }
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            #[cfg(unix)]
            libc::dlclose(self.0 as *mut c_void);
            #[cfg(windows)]
            windows_sys::Win32::Foundation::FreeLibrary(self.0 as *mut c_void);
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn cancelled_acceleration_probe_is_reaped_without_waiting_for_startup_budget() {
        let cancel = AtomicBool::new(true);
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let started = Instant::now();
        assert_eq!(wait_for_probe(&mut child, Duration::from_secs(90), Some(&cancel)).unwrap_err(), "Acceleration setup cancelled");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        assert!(wait_for_probe(&mut child, Duration::from_millis(30), None).unwrap_err().contains("timed out"));
        assert!(child.try_wait().unwrap().is_some());
    }
    use super::*;
    #[test]
    fn missing_library_returns_none_without_crashing() {
        assert!(Library::path(Path::new(
            "/nonexistent/libh_studio_missing_library_test.so"
        ))
        .is_none());
        #[cfg(windows)]
        assert!(Library::system("h_studio_missing_library_test.dll").is_none());
    }
    #[test]
    fn versions_require_a_minor_and_unknown_user_paths_are_not_trusted() {
        assert_eq!(version("13.4.1"), Some((13, 4)));
        assert_eq!(version("latest"), None);
        assert!(!trusted_root(Path::new("/nonexistent/hstudio-sdk")));
    }
    #[test]
    fn copied_existing_dependency_is_checked_again() {
        let root =
            std::env::temp_dir().join(format!("hstudio-existing-cuda-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("library.dll");
        fs::write(&path, b"known").unwrap();
        let library = ExistingLibrary {
            sha256: super::super::hash(&path).unwrap(),
            path: path.clone(),
            name: "library.dll".into(),
        };
        copy_existing(
            &library,
            &root.join("stage/library.dll"),
            &AtomicBool::new(false),
        )
        .unwrap();
        fs::write(path, b"changed").unwrap();
        assert!(copy_existing(
            &library,
            &root.join("stage/other.dll"),
            &AtomicBool::new(false)
        )
        .is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
