use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub api_port: u16,
    pub close_to_tray: bool,
    pub runner_path: String,
    pub model_directories: Vec<String>,
    pub download_directory: String,
    pub runner_autostart: bool,
    pub app_autostart: bool,
    pub start_minimized: bool,
    pub context_size: u32,
    pub model_idle_timeout_seconds: u32,
    pub gpu_layers: String,
    pub device: String,
    pub amd_vulkan_workaround: bool,
    pub exposed_model_paths: Vec<String>,
    pub model_profiles: Vec<ModelProfile>,
    pub remote_access: RemoteAccessSettings,
    pub lan_access: LanAccessSettings,
    pub runner_before_login: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot_desktop_startup: Option<DesktopStartup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStartup {
    pub app_autostart: bool,
    pub runner_autostart: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
}
impl DesktopStartup {
    pub fn capture(settings: &Settings) -> Self {
        Self {
            app_autostart: settings.app_autostart,
            runner_autostart: settings.runner_autostart,
            start_minimized: settings.start_minimized,
            close_to_tray: settings.close_to_tray,
        }
    }
    pub fn restore(&self, settings: &mut Settings) {
        settings.app_autostart = self.app_autostart;
        settings.runner_autostart = self.runner_autostart;
        settings.start_minimized = self.start_minimized;
        settings.close_to_tray = self.close_to_tray;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelProfile {
    pub id: String,
    pub api_alias: String,
    pub name: String,
    pub model_path: String,
    pub enabled: bool,
    pub context_size: Option<u32>,
    pub reasoning: String,
    pub reasoning_budget: Option<i32>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub top_k: Option<u32>,
    pub min_p: Option<f64>,
    pub repeat_penalty: Option<f64>,
    pub gpu_layers: Option<String>,
    pub device: Option<String>,
    pub flash_attention: Option<String>,
    pub fit: Option<String>,
    pub draft: Option<DraftProfile>,
}
impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            api_alias: String::new(),
            name: String::new(),
            model_path: String::new(),
            enabled: true,
            context_size: None,
            reasoning: "auto".into(),
            reasoning_budget: None,
            reasoning_effort: None,
            temperature: None,
            top_p: None,
            top_k: None,
            min_p: None,
            repeat_penalty: None,
            gpu_layers: None,
            device: None,
            flash_attention: None,
            fit: None,
            draft: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DraftProfile {
    pub model_path: String,
    pub spec_type: String,
    pub draft_max: u32,
    pub gpu_layers: Option<String>,
    pub device: Option<String>,
    pub sampling: String,
}
impl Default for DraftProfile {
    fn default() -> Self {
        Self {
            model_path: String::new(),
            spec_type: "draft-dflash".into(),
            draft_max: 4,
            gpu_layers: None,
            device: None,
            sampling: "greedy".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteAccessSettings {
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    pub advertised_host: String,
    pub certificate_path: String,
    pub private_key_path: String,
}
impl Default for RemoteAccessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_address: "0.0.0.0".into(),
            port: 8443,
            advertised_host: String::new(),
            certificate_path: String::new(),
            private_key_path: String::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LanAccessSettings {
    pub enabled: bool,
    pub bind_address: String,
    pub port: u16,
    pub advertised_host: String,
}
impl Default for LanAccessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_address: "0.0.0.0".into(),
            port: 8083,
            advertised_host: String::new(),
        }
    }
}
impl Default for Settings {
    fn default() -> Self {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let download = home.join("Llama Deck").join("models");
        let mut directories = vec![download.to_string_lossy().to_string()];
        for path in [
            home.join(".lmstudio/models"),
            home.join(".cache/lm-studio/models"),
        ] {
            if path.is_dir() {
                directories.push(path.to_string_lossy().to_string());
            }
        }
        Self {
            api_port: 8082,
            close_to_tray: true,
            runner_path: String::new(),
            model_directories: directories,
            download_directory: download.to_string_lossy().to_string(),
            runner_autostart: false,
            app_autostart: false,
            start_minimized: false,
            context_size: 32768,
            model_idle_timeout_seconds: 60,
            gpu_layers: "all".into(),
            device: String::new(),
            amd_vulkan_workaround: false,
            exposed_model_paths: vec![],
            model_profiles: vec![],
            remote_access: RemoteAccessSettings::default(),
            lan_access: LanAccessSettings::default(),
            runner_before_login: false,
            boot_desktop_startup: None,
        }
    }
}

impl Settings {
    pub fn effective_profiles(&self) -> Vec<ModelProfile> {
        if !self.model_profiles.is_empty() {
            return self.model_profiles.clone();
        }
        self.exposed_model_paths
            .iter()
            .map(|path| {
                let alias = crate::library::model_id(Path::new(path));
                ModelProfile {
                    id: format!("legacy-{alias}"),
                    api_alias: alias,
                    name: Path::new(path)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    model_path: path.clone(),
                    ..ModelProfile::default()
                }
            })
            .collect()
    }
    pub fn normalize_profiles(&mut self) {
        self.model_profiles = self.effective_profiles();
        let mut paths = std::collections::HashSet::new();
        self.exposed_model_paths = self
            .model_profiles
            .iter()
            .filter(|p| p.enabled)
            .filter_map(|p| {
                if paths.insert(p.model_path.clone()) {
                    Some(p.model_path.clone())
                } else {
                    None
                }
            })
            .collect();
    }
    pub fn validate(&self) -> Result<(), String> {
        validate(self)
    }
}

pub fn load(path: &Path) -> Result<Settings, String> {
    if !path.exists() {
        return Ok(Settings::default());
    }
    if path.metadata().map_err(|e| e.to_string())?.len() > 2 * 1024 * 1024 {
        return Err("Settings file exceeds the 2 MiB limit".into());
    }
    let content = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut settings: Settings =
        serde_json::from_slice(&content).map_err(|e| format!("Settings file is invalid: {e}"))?;
    settings.normalize_profiles();
    settings.validate()?;
    Ok(settings)
}
pub fn save(path: &Path, settings: &Settings) -> Result<(), String> {
    settings.validate()?;
    let parent = path.parent().ok_or("Settings folder is invalid")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let result = std::fs::rename(&tmp, path).map_err(|e| e.to_string());
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn validate(settings: &Settings) -> Result<(), String> {
    if settings.model_idle_timeout_seconds > 86400 {
        return Err("Model idle timeout must be between 0 (disabled) and 86400 seconds".into());
    }
    if settings.api_port < 1024 {
        return Err("Use an API port between 1024 and 65535".into());
    }
    if !(512..=2_097_152).contains(&settings.context_size) {
        return Err("Context must be between 512 and 2,097,152 tokens".into());
    }
    if settings.gpu_layers != "all"
        && settings.gpu_layers != "auto"
        && settings.gpu_layers.parse::<u32>().is_err()
    {
        return Err("GPU layers must be 'all', 'auto', or a non-negative number".into());
    }
    if settings.device.contains(['\n', '\r', '\0']) {
        return Err("Device contains invalid characters".into());
    }
    if !settings.download_directory.is_empty()
        && !Path::new(&settings.download_directory).is_absolute()
    {
        return Err("Download folder must be an absolute path".into());
    }
    if settings
        .model_directories
        .iter()
        .any(|p| !Path::new(p).is_absolute())
    {
        return Err("Model folders must be absolute paths".into());
    }
    if settings.model_directories.len() > 64 {
        return Err("Choose at most 64 model folders".into());
    }
    if settings.model_profiles.len() > 512 {
        return Err("Configure at most 512 model profiles".into());
    }
    let mut aliases = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    for p in settings.effective_profiles() {
        if p.id.is_empty() || p.id.len() > 160 || !ids.insert(p.id.clone()) {
            return Err("Model profile IDs must be present and unique".into());
        }
        if p.api_alias.is_empty()
            || p.api_alias.len() > 160
            || !p
                .api_alias
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            || !aliases.insert(p.api_alias.clone())
        {
            return Err(
                "API aliases must be unique and contain only letters, numbers, '-', '_' or '.'"
                    .into(),
            );
        }
        validate_model_path(&p.model_path)?;
        if let Some(context) = p.context_size {
            if !(512..=2_097_152).contains(&context) {
                return Err(format!(
                    "Profile {} has an invalid context size",
                    p.api_alias
                ));
            }
        }
        if !["on", "off", "auto"].contains(&p.reasoning.as_str()) {
            return Err("Reasoning must be on, off, or auto".into());
        }
        if p.reasoning_budget.is_some_and(|n| n < -1) {
            return Err("Reasoning budget must be -1 or a non-negative number".into());
        }
        if let Some(effort) = &p.reasoning_effort {
            if effort.is_empty()
                || effort.len() > 32
                || !effort
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            {
                return Err("Reasoning effort must be a single model-specific value".into());
            }
        }
        for (label, value, low, high) in [
            ("temperature", p.temperature, 0.0, 10.0),
            ("top P", p.top_p, 0.0, 1.0),
            ("min P", p.min_p, 0.0, 1.0),
            ("repeat penalty", p.repeat_penalty, 0.0, 10.0),
        ] {
            if value.is_some_and(|v| !v.is_finite() || v < low || v > high) {
                return Err(format!("Invalid {label} in profile {}", p.api_alias));
            }
        }
        if let Some(layers) = &p.gpu_layers {
            validate_layers(layers)?;
        }
        if let Some(device) = &p.device {
            validate_line(device)?;
        }
        if let Some(flash) = &p.flash_attention {
            if !["auto", "on", "off"].contains(&flash.as_str()) {
                return Err("Flash attention must be auto, on, or off".into());
            }
        }
        if let Some(fit) = &p.fit {
            if !["on", "off"].contains(&fit.as_str()) {
                return Err("Automatic memory fit must be on or off".into());
            }
        }
        if let Some(d) = &p.draft {
            validate_model_path(&d.model_path)?;
            if d.model_path == p.model_path {
                return Err("Draft and primary model paths must differ".into());
            }
            if !["draft-dflash", "draft-simple"].contains(&d.spec_type.as_str()) {
                return Err("Draft type must be draft-dflash or draft-simple".into());
            }
            if d.draft_max == 0 || d.draft_max > 128 {
                return Err("Draft tokens must be between 1 and 128".into());
            }
            if !["greedy", "probabilistic"].contains(&d.sampling.as_str()) {
                return Err("Draft sampling must be greedy or probabilistic".into());
            }
            if let Some(layers) = &d.gpu_layers {
                validate_layers(layers)?;
            }
            if let Some(device) = &d.device {
                validate_line(device)?;
            }
        }
    }
    let remote = &settings.remote_access;
    if remote.port < 1024 {
        return Err("Remote HTTPS port must be between 1024 and 65535".into());
    }
    if remote.port == settings.api_port {
        return Err("Remote HTTPS port must differ from the private runner API port".into());
    }
    if remote.bind_address.parse::<std::net::IpAddr>().is_err() {
        return Err("Remote bind address must be an IPv4 or IPv6 address".into());
    }
    if !remote.advertised_host.is_empty()
        && remote.advertised_host.parse::<std::net::IpAddr>().is_err()
        && (remote.advertised_host.len() > 253
            || !remote
                .advertised_host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)))
    {
        return Err(
            "Advertised host must be a hostname or IP address, without a URL or path".into(),
        );
    }
    if remote.certificate_path.is_empty() != remote.private_key_path.is_empty() {
        return Err("Provide both a TLS certificate and private key, or leave both blank".into());
    }
    for path in [&remote.certificate_path, &remote.private_key_path] {
        if !path.is_empty() && !Path::new(path).is_absolute() {
            return Err("TLS certificate and key paths must be absolute".into());
        }
    }
    let lan = &settings.lan_access;
    if lan.port < 1024
        || (lan.enabled
            && (lan.port == settings.api_port || (remote.enabled && lan.port == remote.port)))
    {
        return Err(
            "LAN port must be between 1024 and 65535 and differ from private API and HTTPS ports"
                .into(),
        );
    }
    if lan.bind_address.parse::<std::net::IpAddr>().is_err() {
        return Err("LAN bind address must be an IPv4 or IPv6 address".into());
    }
    if !lan.advertised_host.is_empty()
        && lan.advertised_host.parse::<std::net::IpAddr>().is_err()
        && (lan.advertised_host.len() > 253
            || !lan
                .advertised_host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)))
    {
        return Err(
            "LAN advertised host must be a hostname or IP address, without a URL or path".into(),
        );
    }
    Ok(())
}

fn validate_layers(value: &str) -> Result<(), String> {
    if value != "all" && value != "auto" && value.parse::<u32>().is_err() {
        return Err("GPU layers must be all, auto, or a non-negative number".into());
    }
    Ok(())
}
fn validate_line(value: &str) -> Result<(), String> {
    if value.contains(['\n', '\r', '\0']) {
        return Err("Runtime setting contains a newline or null character".into());
    }
    Ok(())
}
fn validate_model_path(path: &str) -> Result<(), String> {
    if !Path::new(path).is_absolute() {
        return Err("Model paths must be absolute".into());
    }
    validate_line(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_runtime_configuration_before_persisting() {
        let path =
            std::env::temp_dir().join(format!("llama-deck-settings-{}.json", uuid::Uuid::new_v4()));
        let mut settings = Settings {
            gpu_layers: "all\n[other]".into(),
            ..Settings::default()
        };
        assert!(save(&path, &settings).unwrap_err().contains("GPU layers"));
        assert!(!path.exists());
        settings.gpu_layers = "all".into();
        settings.api_port = 80;
        assert!(save(&path, &settings).is_err());
        assert!(!path.exists());
        settings.api_port = 8082;
        settings.model_idle_timeout_seconds = 86401;
        assert!(save(&path, &settings).is_err());
        settings.model_idle_timeout_seconds = 0;
        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap().api_port, 8082);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn legacy_exposure_migrates_to_stable_profiles_without_requiring_model_files() {
        let root =
            std::env::temp_dir().join(format!("llama-deck-migration-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config = root.join("settings.json");
        let unavailable = root
            .join("disconnected-drive/model.gguf")
            .to_string_lossy()
            .to_string();
        std::fs::write(
            &config,
            serde_json::to_vec(
                &serde_json::json!({"exposedModelPaths":[unavailable],"contextSize":65536}),
            )
            .unwrap(),
        )
        .unwrap();
        let migrated = load(&config).unwrap();
        assert_eq!(migrated.model_idle_timeout_seconds, 60);
        assert_eq!(migrated.model_profiles.len(), 1);
        let profile = &migrated.model_profiles[0];
        assert_eq!(
            profile.api_alias,
            crate::library::model_id(Path::new(&unavailable))
        );
        assert!(profile.enabled);
        assert_eq!(profile.context_size, None);
        save(&config, &migrated).unwrap();
        assert_eq!(
            load(&config).unwrap().model_profiles,
            migrated.model_profiles
        );
        assert!(!Path::new(&unavailable).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_duplicate_api_aliases_and_draft_injection() {
        let path = std::env::temp_dir()
            .join("model.gguf")
            .to_string_lossy()
            .to_string();
        let mut settings = Settings {
            model_profiles: vec![
                ModelProfile {
                    id: "a".into(),
                    api_alias: "model".into(),
                    model_path: path.clone(),
                    ..ModelProfile::default()
                },
                ModelProfile {
                    id: "b".into(),
                    api_alias: "model".into(),
                    model_path: path,
                    ..ModelProfile::default()
                },
            ],
            ..Settings::default()
        };
        assert!(settings.validate().unwrap_err().contains("API aliases"));
        settings.model_profiles.pop();
        settings.model_profiles[0].draft = Some(DraftProfile {
            model_path: std::env::temp_dir()
                .join("draft.gguf")
                .to_string_lossy()
                .to_string(),
            spec_type: "draft-dflash\n[other]".into(),
            ..DraftProfile::default()
        });
        assert!(settings.validate().is_err());
    }
}
