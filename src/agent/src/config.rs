use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use eyes_on_me_core::privacy::{CaptureFilters, PrivacyMode};
use eyes_on_me_media::{screenshot::ScreenshotConfig, spool::SpoolConfig};
use serde::{Deserialize, Serialize};
use tracing::{error, warn};
use url::Url;
use uuid::Uuid;

pub const DESKTOP_AGENT_NAME: &str = "client-desktop";
const CONFIG_FILE_NAME: &str = "client-desktop.config.json";
const IDENTITY_FILE_NAME: &str = "client-desktop.identity.json";
const CURRENT_CONFIG_VERSION: u32 = 4;
const DEFAULT_SERVER_PORT: u16 = 5010;

#[cfg(target_os = "macos")]
const DEFAULT_DEVICE_ID: &str = "macos-agent";
#[cfg(target_os = "windows")]
const DEFAULT_DEVICE_ID: &str = "windows-agent";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DEFAULT_DEVICE_ID: &str = "client-desktop";

#[derive(Debug, Clone)]
pub struct Config {
    pub server_api_base_url: String,
    pub device_id: String,
    pub agent_name: String,
    pub api_token: String,
    pub capture_filters: CaptureFilters,
    pub screenshots: ScreenshotConfig,
    pub spool: SpoolConfig,
    pub spool_dir: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default = "current_config_version")]
    version: u32,
    #[serde(alias = "server_ws_url", default = "default_server_api_base_url")]
    server_api_base_url: String,
    #[serde(default)]
    device_id: Option<String>,
    #[serde(default = "default_agent_name")]
    agent_name: String,
    #[serde(default = "default_agent_api_token")]
    api_token: String,
    #[serde(default)]
    capture_filters: CaptureFilters,
    #[serde(default)]
    screenshots: ScreenshotConfig,
    #[serde(default)]
    spool: SpoolConfig,
    #[serde(default, skip_serializing)]
    ignored_apps: Vec<String>,
    #[serde(default, skip_serializing)]
    ignored_domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredIdentity {
    device_id: String,
    created_at: u64,
}

impl Config {
    pub fn from_prompt() -> Result<Self> {
        let config_path = resolve_config_path();
        let identity = ensure_stable_identity(&resolve_identity_path(&config_path))?;
        let stored_config = load_stored_config(&config_path, &identity);
        let config_fault = config_path.exists() && stored_config.is_none();
        let no_prompt = env::var("AGENT_NO_PROMPT")
            .ok()
            .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
            .unwrap_or(false);

        // Fail-safe applies unconditionally when config exists and both primary + backup are corrupt.
        if config_fault {
            warn!(
                path = %config_path.display(),
                "config and backup are corrupt; running in fail-safe skip mode without overwriting file"
            );
            return StoredConfig::new_fail_safe(&identity).into_runtime(&config_path);
        }

        #[cfg(target_os = "windows")]
        {
            let config = stored_config.unwrap_or_else(|| StoredConfig::new_default(&identity));
            save_stored_config(&config_path, &config);
            return config.into_runtime(&config_path);
        }

        if no_prompt {
            let config = stored_config.unwrap_or_else(|| StoredConfig::new_default(&identity));
            save_stored_config(&config_path, &config);
            return config.into_runtime(&config_path);
        }

        let stored_config = stored_config.unwrap_or_else(|| StoredConfig::new_default(&identity));
        let server_api_base_url = prompt_line(
            &format!("Please enter backend address (example: http://127.0.0.1:{DEFAULT_SERVER_PORT})"),
            "Backend address",
            &stored_config.server_api_base_url,
        )?;
        let server_api_base_url = normalize_server_api_base_url(server_api_base_url)?;

        let default_device_id = stored_config
            .device_id
            .clone()
            .unwrap_or_else(|| identity.device_id.clone());
        let device_id = prompt_line("Please enter current device ID", "Device ID", &default_device_id)?;
        let agent_name = prompt_line(
            "Please enter current agent name",
            "Agent name",
            &stored_config.agent_name,
        )?;
        let api_token = prompt_line(
            "Please enter agent API token",
            "Agent API token",
            &stored_config.api_token,
        )?;

        let updated = StoredConfig {
            server_api_base_url,
            device_id: Some(device_id),
            agent_name,
            api_token,
            ..stored_config
        };
        save_stored_config(&config_path, &updated);
        updated.into_runtime(&config_path)
    }
}

impl StoredConfig {
    fn new_default(identity: &StoredIdentity) -> Self {
        let mut config = Self {
            version: current_config_version(),
            server_api_base_url: default_server_api_base_url(),
            device_id: Some(identity.device_id.clone()),
            agent_name: default_agent_name(),
            api_token: default_agent_api_token(),
            capture_filters: CaptureFilters::default(),
            screenshots: ScreenshotConfig::default(),
            spool: SpoolConfig::default(),
            ignored_apps: Vec::new(),
            ignored_domains: Vec::new(),
        };
        config.normalize(identity);
        config
    }

    fn new_fail_safe(identity: &StoredIdentity) -> Self {
        let mut config = Self::new_default(identity);
        config.capture_filters.default_mode = PrivacyMode::Skip;
        config.screenshots.enabled = false;
        config.server_api_base_url = format!("http://127.0.0.1:{DEFAULT_SERVER_PORT}");
        config
    }

    fn normalize(&mut self, identity: &StoredIdentity) {
        self.server_api_base_url = self.server_api_base_url.trim().to_string();
        self.agent_name = normalize_required_text(self.agent_name.clone(), default_agent_name());
        self.api_token = normalize_required_text(self.api_token.clone(), default_agent_api_token());
        self.capture_filters
            .ignored_apps
            .append(&mut self.ignored_apps);
        self.capture_filters
            .ignored_domains
            .append(&mut self.ignored_domains);
        self.capture_filters.normalize();
        self.screenshots.normalize();
        self.spool.max_bytes = self
            .spool
            .max_bytes
            .clamp(16 * 1024 * 1024, 64 * 1024 * 1024 * 1024);
        self.device_id = self
            .device_id
            .take()
            .and_then(normalize_optional_text)
            .or_else(|| Some(identity.device_id.clone()));
        self.version = current_config_version();
    }

    fn into_runtime(mut self, config_path: &Path) -> Result<Config> {
        let identity = StoredIdentity {
            device_id: self.device_id.clone().unwrap_or_else(generated_device_id),
            created_at: unix_timestamp_secs(),
        };
        self.normalize(&identity);

        if let Some(enabled) = screenshot_env_override() {
            self.screenshots.enabled = enabled;
        }
        if let Ok(value) = env::var("EYES_ON_ME_SCREENSHOT_COOLDOWN_SECS")
            && let Ok(seconds) = value.parse::<u64>()
        {
            self.screenshots.cooldown_secs = seconds.clamp(15, 3_600);
        }

        Ok(Config {
            server_api_base_url: normalize_server_api_base_url(self.server_api_base_url)?,
            device_id: self
                .device_id
                .ok_or_else(|| anyhow!("device id is required"))?,
            agent_name: self.agent_name,
            api_token: self.api_token,
            capture_filters: self.capture_filters,
            screenshots: self.screenshots,
            spool: self.spool,
            spool_dir: config_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("client-desktop.spool"),
        })
    }
}

pub fn normalize_server_api_base_url(url: String) -> Result<String> {
    let trimmed = url.trim().trim_end_matches('/').to_string();
    for suffix in ["/api/agent/activity", "/api/agent/status"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            return validate_server_api_base_url(prefix.to_string());
        }
    }
    for suffix in ["/ws/agent", "/ws/dashboard"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            let corrected = to_http_base(prefix);
            warn!(original = %trimmed, corrected = %corrected, "auto-corrected websocket URL to HTTP base URL");
            return validate_server_api_base_url(corrected);
        }
    }
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        return validate_server_api_base_url(to_http_base(&trimmed));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return validate_server_api_base_url(trimmed);
    }
    validate_server_api_base_url(format!("http://{trimmed}"))
}

fn current_config_version() -> u32 {
    CURRENT_CONFIG_VERSION
}

fn screenshot_env_override() -> Option<bool> {
    env::var("EYES_ON_ME_SCREENSHOTS").ok().map(|value| {
        matches!(
            value.trim(),
            "1" | "true" | "TRUE" | "yes" | "YES" | "on" | "ON"
        )
    })
}

fn to_http_base(value: &str) -> String {
    if let Some(rest) = value.strip_prefix("ws://") {
        format!("http://{rest}")
    } else if let Some(rest) = value.strip_prefix("wss://") {
        format!("https://{rest}")
    } else {
        value.to_string()
    }
}

fn validate_server_api_base_url(url: String) -> Result<String> {
    let mut parsed = Url::parse(&url).map_err(|err| anyhow!("invalid backend url: {err}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(anyhow!("agent backend must use http or https"));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(anyhow!(
            "agent backend base url must not include query or fragment"
        ));
    }
    let normalized_path = parsed.path().trim_end_matches('/');
    if normalized_path == "/api" {
        return Err(anyhow!(
            "agent backend must point to service root, not /api"
        ));
    }
    if normalized_path.is_empty() || normalized_path == "/" {
        parsed.set_path("");
    }
    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

fn resolve_config_path() -> PathBuf {
    if let Ok(path) = env::var("AGENT_CONFIG_PATH") {
        let candidate = PathBuf::from(path);
        if candidate.file_name().is_some() {
            return candidate;
        }
    }
    let exe_dir = executable_dir_config_path();
    if exe_dir.is_file() {
        return exe_dir;
    }
    let cwd = env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(CONFIG_FILE_NAME);
    if cwd.is_file() {
        return cwd;
    }
    exe_dir
}

fn resolve_identity_path(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(IDENTITY_FILE_NAME)
}

fn executable_dir_config_path() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(CONFIG_FILE_NAME)
}

fn load_stored_config(path: &Path, identity: &StoredIdentity) -> Option<StoredConfig> {
    match read_config_file(path) {
        Ok(Some(mut config)) => {
            config.normalize(identity);
            return Some(config);
        }
        Ok(None) => return None,
        Err(err) => warn!(path = %path.display(), %err, "primary config is invalid"),
    }
    let backup = config_backup_path(path);
    match read_config_file(&backup) {
        Ok(Some(mut config)) => {
            config.normalize(identity);
            warn!(path = %path.display(), backup = %backup.display(), "recovered config from backup");
            Some(config)
        }
        Ok(None) => None,
        Err(err) => {
            error!(path = %backup.display(), %err, "config backup is also invalid; using fail-safe defaults");
            None
        }
    }
}

fn read_config_file(path: &Path) -> io::Result<Option<StoredConfig>> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn save_stored_config(path: &Path, config: &StoredConfig) {
    let Ok(raw) = serde_json::to_string_pretty(config) else {
        return;
    };
    if let Some(parent) = path.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        error!(path = %path.display(), %err, "failed to create config directory");
        return;
    }
    match read_config_file(path) {
        Ok(Some(_)) => {
            let backup = config_backup_path(path);
            if let Err(err) = fs::copy(path, &backup).and_then(|_| sync_file(&backup)) {
                error!(path = %backup.display(), %err, "failed to update config backup");
                return;
            }
        }
        Ok(None) => {}
        Err(err) => {
            error!(path = %path.display(), %err, "refusing to overwrite corrupt config");
            return;
        }
    }
    if let Err(err) = write_atomic(path, &format!("{raw}\n")) {
        error!(path = %path.display(), %err, "failed to write config file");
    }
}

fn write_atomic(path: &Path, content: &str) -> io::Result<()> {
    let temp_path = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp_path)?;
    let result: io::Result<()> = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp_path, path)?;
        if let Some(parent) = path.parent() {
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn config_backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn sync_file(path: &Path) -> io::Result<()> {
    fs::OpenOptions::new().read(true).open(path)?.sync_all()
}

fn ensure_stable_identity(path: &Path) -> Result<StoredIdentity> {
    if let Ok(Some(identity)) = read_stable_identity(path) {
        return Ok(identity);
    }
    let identity = StoredIdentity {
        device_id: generated_device_id(),
        created_at: unix_timestamp_secs(),
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let raw = serde_json::to_string_pretty(&identity).map_err(io::Error::other)?;
    write_atomic(path, &format!("{raw}\n"))
        .with_context(|| format!("failed to persist desktop identity at {}", path.display()))?;
    Ok(identity)
}

fn read_stable_identity(path: &Path) -> io::Result<Option<StoredIdentity>> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let identity = serde_json::from_str::<StoredIdentity>(&raw)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(normalize_optional_text(identity.device_id.clone()).map(|_| identity))
}

fn default_server_api_base_url() -> String {
    env::var("AGENT_SERVER_API_BASE_URL")
        .or_else(|_| env::var("AGENT_SERVER_WS_URL"))
        .unwrap_or_else(|_| format!("http://127.0.0.1:{DEFAULT_SERVER_PORT}"))
}

fn default_agent_api_token() -> String {
    env::var("AGENT_API_TOKEN").unwrap_or_else(|_| "dev-agent-token".to_string())
}

fn default_agent_name() -> String {
    env::var("AGENT_NAME").unwrap_or_else(|_| DESKTOP_AGENT_NAME.to_string())
}

fn generated_device_id() -> String {
    let base = hostname::get()
        .ok()
        .and_then(|host| host.into_string().ok())
        .and_then(normalize_optional_text)
        .unwrap_or_else(|| DEFAULT_DEVICE_ID.to_string());
    let slug: String = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() {
        DEFAULT_DEVICE_ID
    } else {
        slug
    };
    let suffix = &Uuid::new_v4().simple().to_string()[..8];
    format!("{slug}-{suffix}")
}

fn prompt_line(heading: &str, label: &str, default_value: &str) -> io::Result<String> {
    let mut stdout = io::stdout();
    writeln!(stdout, "{heading}")?;
    write!(stdout, "{label} [{default_value}]: ")?;
    stdout.flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        if default_value.trim().is_empty() {
            return Err(io::Error::other(format!("{label} is required")));
        }
        Ok(default_value.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

fn normalize_optional_text(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn normalize_required_text(value: String, fallback: String) -> String {
    normalize_optional_text(value).unwrap_or(fallback)
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_safe_uses_current_default_port_and_skip_mode() {
        let identity = StoredIdentity {
            device_id: "d1".into(),
            created_at: 1,
        };
        let cfg = StoredConfig::new_fail_safe(&identity);
        assert_eq!(cfg.capture_filters.default_mode, PrivacyMode::Skip);
        assert!(!cfg.screenshots.enabled);
        assert_eq!(cfg.server_api_base_url, "http://127.0.0.1:5010");
    }

    #[test]
    fn converts_websocket_and_rejects_api_path() {
        assert_eq!(
            normalize_server_api_base_url("ws://127.0.0.1:5010/ws/agent".into()).unwrap(),
            "http://127.0.0.1:5010"
        );
        assert!(validate_server_api_base_url("http://127.0.0.1:5010/api".into()).is_err());
    }

    #[test]
    fn migrates_legacy_ignored_lists_via_core_filters() {
        let dir = std::env::temp_dir().join(format!("eyes-legacy-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("client-desktop.config.json");
        fs::write(
            &path,
            r#"{"server_api_base_url":"http://127.0.0.1:5010","device_id":"legacy","api_token":"tok","ignored_apps":["WeChat"," WeChat "],"ignored_domains":["github.com","GitHub.com"]}"#,
        )
        .unwrap();
        let identity = StoredIdentity {
            device_id: "gen".into(),
            created_at: 1,
        };
        let cfg = load_stored_config(&path, &identity).unwrap();
        assert_eq!(cfg.capture_filters.app_rules[0].pattern, "WeChat");
        assert_eq!(cfg.capture_filters.domain_rules[0].pattern, "github.com");
        let _ = fs::remove_dir_all(&dir);
    }
}
