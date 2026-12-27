use std::{
    collections::HashMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail};
use eyes_on_me_capture::{
    DEFAULT_HEARTBEAT_SECS, DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_TAB_FALLBACK_SECS,
};
use eyes_on_me_core::privacy::CaptureFilters;
use eyes_on_me_media::{screenshot::ScreenshotConfig, spool::SpoolConfig};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

pub const DEFAULT_AGENT_NAME: &str = "eyes-on-me-cli";
pub const DEFAULT_SERVER_URL: &str = "http://127.0.0.1:5010";
pub const DEFAULT_API_TOKEN: &str = "dev-agent-token";
const DEFAULT_CONFIG_FILE: &str = "eyes-on-me-cli.config.json";
const DEFAULT_IDENTITY_FILE: &str = "eyes-on-me-cli.identity.json";
const DEFAULT_DATA_DIR: &str = "eyes-on-me-cli-data";
const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub enum ParseOutcome {
    Run(Box<CliConfig>),
    Help,
    Version,
}

#[derive(Debug, Clone)]
pub struct CliConfig {
    pub server_api_base_url: String,
    pub api_token: String,
    pub device_id: String,
    pub agent_name: String,
    pub config_loaded_from: Option<PathBuf>,
    pub spool_dir: PathBuf,
    pub capture_filters: CaptureFilters,
    pub screenshots: ScreenshotConfig,
    pub spool: SpoolConfig,
    pub heartbeat_secs: u64,
    pub idle_timeout_secs: u64,
    pub tab_fallback_secs: u64,
    pub token_from_cli: bool,
    pub saved_to: Option<PathBuf>,
    pub quiet: bool,
}

#[derive(Debug, Default, Clone)]
struct CliOverrides {
    server: Option<String>,
    token: Option<String>,
    device_id: Option<String>,
    agent_name: Option<String>,
    config_path: Option<PathBuf>,
    spool_dir: Option<PathBuf>,
    heartbeat_secs: Option<u64>,
    idle_timeout_secs: Option<u64>,
    tab_fallback_secs: Option<u64>,
    screenshots: Option<bool>,
    screenshot_cooldown_secs: Option<u64>,
    save: bool,
    quiet: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StoredCliConfig {
    #[serde(default = "default_config_version")]
    version: u32,
    #[serde(alias = "server_api_base_url", default)]
    server_api_base_url: Option<String>,
    #[serde(alias = "api_token", default)]
    api_token: Option<String>,
    #[serde(alias = "device_id", default)]
    device_id: Option<String>,
    #[serde(alias = "agent_name", default)]
    agent_name: Option<String>,
    #[serde(alias = "spool_dir", default)]
    spool_dir: Option<PathBuf>,
    #[serde(alias = "heartbeat_secs", default)]
    heartbeat_secs: Option<u64>,
    #[serde(alias = "idle_timeout_secs", default)]
    idle_timeout_secs: Option<u64>,
    #[serde(alias = "tab_fallback_secs", default)]
    tab_fallback_secs: Option<u64>,
    #[serde(alias = "capture_filters", default)]
    capture_filters: CaptureFilters,
    #[serde(default)]
    screenshots: ScreenshotConfig,
    #[serde(default)]
    spool: SpoolConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredIdentity {
    device_id: String,
    created_at: u64,
}

fn default_config_version() -> u32 {
    CONFIG_VERSION
}

pub fn print_help() {
    println!(
        "\
Eyes on Me 独立命令行采集端（常驻终端显示实时状态，不改动 DLL 与现有 Agent/Server）

用法:
  eyes-on-me-cli [选项]

配置优先级（高 → 低）:
  命令行参数 (--)  >  环境变量  >  配置文件 (可选)  >  默认值

常用选项:
  -s, --server <url>            后端服务地址（默认: {DEFAULT_SERVER_URL}）
  -t, --token <tok>             上报鉴权 Token（多用户环境建议用环境变量 AGENT_API_TOKEN）
  -d, --device-id <id>          当前设备唯一 ID（默认读取稳定本机标识）
      --agent-name <name>       上报端名称（默认: {DEFAULT_AGENT_NAME}）
  -c, --config <path>           可选 JSON 配置文件路径（默认查找可执行文件旁 {DEFAULT_CONFIG_FILE}）
      --save                    将当前生效配置写入配置文件，下次直接双击启动即可
      --spool-dir <dir>         离线缓存队列目录（默认: ./{DEFAULT_DATA_DIR}/spool）
      --heartbeat <secs>        心跳间隔秒数（5–600，默认: {DEFAULT_HEARTBEAT_SECS}）
      --idle-timeout <secs>     空闲判定秒数（30–3600，默认: {DEFAULT_IDLE_TIMEOUT_SECS}）
      --tab-fallback <secs>     浏览器标签兜底轮询秒数（2–300，默认: {DEFAULT_TAB_FALLBACK_SECS}）
      --screenshots             开启活动截图（默认关闭）
      --no-screenshots          强制关闭活动截图
      --screenshot-cooldown <s> 截图冷却秒数（15–3600）
  -q, --quiet                   静默活动明细，仅打印启动横幅与异常日志
  -V, --version                 显示版本号
  -h, --help                    显示此帮助信息

环境变量:
  EYES_ON_ME_SERVER / AGENT_SERVER_API_BASE_URL   后端服务地址
  EYES_ON_ME_AGENT_API_TOKEN / AGENT_API_TOKEN    上报鉴权 Token
  AGENT_DEVICE_ID                                 设备唯一 ID
  AGENT_NAME                                      上报端名称
  AGENT_CONFIG_PATH                               配置文件路径
  EYES_ON_ME_SCREENSHOTS                          1/true 开启截图，0/false 关闭
  EYES_ON_ME_SCREENSHOT_COOLDOWN_SECS             截图冷却秒数

示例:
  eyes-on-me-cli --server https://eyes.example.com --device-id my-mac --save
  eyes-on-me-cli --server http://127.0.0.1:5010 --screenshots --screenshot-cooldown 120
"
    );
}

pub fn load_from_process() -> Result<ParseOutcome> {
    let args: Vec<String> = env::args().skip(1).collect();
    let env_map: HashMap<String, String> = env::vars().collect();
    resolve_with_inputs(&args, &env_map, default_base_dir())
}

fn resolve_with_inputs(
    args: &[String],
    env_map: &HashMap<String, String>,
    base_dir: PathBuf,
) -> Result<ParseOutcome> {
    let overrides = match parse_args(args)? {
        RawParseResult::Help => return Ok(ParseOutcome::Help),
        RawParseResult::Version => return Ok(ParseOutcome::Version),
        RawParseResult::Parsed(o) => o,
    };

    let explicit_config = overrides
        .config_path
        .clone()
        .or_else(|| non_empty_map(env_map, "AGENT_CONFIG_PATH").map(PathBuf::from));
    let config_path = explicit_config
        .clone()
        .unwrap_or_else(|| resolve_default_config_path(&base_dir));

    let (stored, loaded_from) = if explicit_config.is_some() {
        if config_path.exists() {
            (read_config_file(&config_path)?, Some(config_path.clone()))
        } else if overrides.save {
            (StoredCliConfig::default(), None)
        } else {
            bail!("指定的配置文件不存在: {}", config_path.display());
        }
    } else if config_path.is_file() {
        (read_config_file(&config_path)?, Some(config_path.clone()))
    } else {
        (StoredCliConfig::default(), None)
    };

    let env_server = non_empty_map(env_map, "EYES_ON_ME_SERVER")
        .or_else(|| non_empty_map(env_map, "AGENT_SERVER_API_BASE_URL"))
        .or_else(|| non_empty_map(env_map, "AGENT_SERVER_WS_URL"));
    let env_token = non_empty_map(env_map, "EYES_ON_ME_AGENT_API_TOKEN")
        .or_else(|| non_empty_map(env_map, "AGENT_API_TOKEN"));
    let env_device_id = non_empty_map(env_map, "AGENT_DEVICE_ID");
    let env_agent_name = non_empty_map(env_map, "AGENT_NAME");
    let env_screenshots = non_empty_map(env_map, "EYES_ON_ME_SCREENSHOTS")
        .and_then(|v| parse_bool_flag(&v));
    let env_cooldown = non_empty_map(env_map, "EYES_ON_ME_SCREENSHOT_COOLDOWN_SECS")
        .and_then(|v| v.parse::<u64>().ok());

    // Priority: CLI > Env > Config file > Default
    let raw_server = overrides
        .server
        .or(env_server)
        .or(stored.server_api_base_url)
        .unwrap_or_else(|| DEFAULT_SERVER_URL.to_string());
    let server_api_base_url = normalize_server_api_base_url(&raw_server)?;

    let token_from_cli = overrides.token.is_some();
    let api_token = overrides
        .token
        .or(env_token)
        .or(stored.api_token)
        .unwrap_or_else(|| DEFAULT_API_TOKEN.to_string());
    let api_token = api_token.trim().to_string();
    if api_token.is_empty() {
        bail!("api_token 不能为空");
    }

    let agent_name = overrides
        .agent_name
        .or(env_agent_name)
        .or(stored.agent_name)
        .unwrap_or_else(|| DEFAULT_AGENT_NAME.to_string());
    let agent_name = if agent_name.trim().is_empty() {
        DEFAULT_AGENT_NAME.to_string()
    } else {
        agent_name.trim().to_string()
    };

    let default_data_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| base_dir.clone())
        .join(DEFAULT_DATA_DIR);

    let spool_dir = overrides
        .spool_dir
        .or(stored.spool_dir)
        .unwrap_or_else(|| default_data_dir.join("spool"));

    let device_id = match overrides
        .device_id
        .or(env_device_id)
        .or(stored.device_id)
        .and_then(|v| {
            let t = v.trim().to_string();
            (!t.is_empty()).then_some(t)
        }) {
        Some(id) => id,
        None => {
            let id_path = default_data_dir.join(DEFAULT_IDENTITY_FILE);
            ensure_stable_identity(&id_path)?.device_id
        }
    };

    let mut capture_filters = stored.capture_filters;
    capture_filters.normalize();

    let mut screenshots = stored.screenshots;
    if let Some(enabled) = overrides.screenshots.or(env_screenshots) {
        screenshots.enabled = enabled;
    }
    if let Some(cooldown) = overrides.screenshot_cooldown_secs.or(env_cooldown) {
        screenshots.cooldown_secs = cooldown;
    }
    screenshots.normalize();

    let mut spool = stored.spool;
    spool.max_bytes = spool
        .max_bytes
        .clamp(16 * 1024 * 1024, 64 * 1024 * 1024 * 1024);

    let heartbeat_secs = overrides
        .heartbeat_secs
        .or(stored.heartbeat_secs)
        .unwrap_or(DEFAULT_HEARTBEAT_SECS)
        .clamp(5, 600);
    let idle_timeout_secs = overrides
        .idle_timeout_secs
        .or(stored.idle_timeout_secs)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_SECS)
        .clamp(30, 3_600);
    let tab_fallback_secs = overrides
        .tab_fallback_secs
        .or(stored.tab_fallback_secs)
        .unwrap_or(DEFAULT_TAB_FALLBACK_SECS)
        .clamp(2, 300);

    let saved_to = if overrides.save {
        let to_save = StoredCliConfig {
            version: CONFIG_VERSION,
            server_api_base_url: Some(server_api_base_url.clone()),
            api_token: Some(api_token.clone()),
            device_id: Some(device_id.clone()),
            agent_name: Some(agent_name.clone()),
            spool_dir: Some(spool_dir.clone()),
            heartbeat_secs: Some(heartbeat_secs),
            idle_timeout_secs: Some(idle_timeout_secs),
            tab_fallback_secs: Some(tab_fallback_secs),
            capture_filters: capture_filters.clone(),
            screenshots: screenshots.clone(),
            spool: spool.clone(),
        };
        write_config_atomic(&config_path, &to_save)?;
        Some(config_path.clone())
    } else {
        None
    };

    Ok(ParseOutcome::Run(Box::new(CliConfig {
        server_api_base_url,
        api_token,
        device_id,
        agent_name,
        config_loaded_from: loaded_from,
        spool_dir,
        capture_filters,
        screenshots,
        spool,
        heartbeat_secs,
        idle_timeout_secs,
        tab_fallback_secs,
        token_from_cli,
        saved_to,
        quiet: overrides.quiet,
    })))
}

enum RawParseResult {
    Parsed(Box<CliOverrides>),
    Help,
    Version,
}

fn parse_args(args: &[String]) -> Result<RawParseResult> {
    let mut out = CliOverrides::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let (flag, inline_val) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with('-') => (k, Some(v)),
            _ => (arg, None),
        };
        let mut take_value = |name: &str| -> Result<String> {
            if let Some(v) = inline_val {
                return Ok(v.to_string());
            }
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| anyhow!("参数 {name} 缺少取值，请运行 --help 查看用法"))
        };

        match flag {
            "-h" | "--help" => return Ok(RawParseResult::Help),
            "-V" | "--version" => return Ok(RawParseResult::Version),
            "-s" | "--server" => out.server = Some(take_value(flag)?),
            "-t" | "--token" => out.token = Some(take_value(flag)?),
            "-d" | "--device-id" => out.device_id = Some(take_value(flag)?),
            "--agent-name" => out.agent_name = Some(take_value(flag)?),
            "-c" | "--config" => out.config_path = Some(PathBuf::from(take_value(flag)?)),
            "--spool-dir" => out.spool_dir = Some(PathBuf::from(take_value(flag)?)),
            "--heartbeat" => {
                let raw = take_value(flag)?;
                out.heartbeat_secs = Some(raw.parse::<u64>().context("--heartbeat 必须是正整数秒")?);
            }
            "--idle-timeout" => {
                let raw = take_value(flag)?;
                out.idle_timeout_secs =
                    Some(raw.parse::<u64>().context("--idle-timeout 必须是正整数秒")?);
            }
            "--tab-fallback" => {
                let raw = take_value(flag)?;
                out.tab_fallback_secs =
                    Some(raw.parse::<u64>().context("--tab-fallback 必须是正整数秒")?);
            }
            "--screenshots" => out.screenshots = Some(true),
            "--no-screenshots" => out.screenshots = Some(false),
            "--screenshot-cooldown" => {
                let raw = take_value(flag)?;
                out.screenshot_cooldown_secs = Some(
                    raw.parse::<u64>()
                        .context("--screenshot-cooldown 必须是正整数秒")?,
                );
            }
            "--save" => out.save = true,
            "-q" | "--quiet" => out.quiet = true,
            other => bail!("未知参数: {other}（运行 --help 查看可用参数）"),
        }
        i += 1;
    }
    Ok(RawParseResult::Parsed(Box::new(out)))
}

pub fn normalize_server_api_base_url(url: &str) -> Result<String> {
    let trimmed = url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("后端服务地址不能为空");
    }
    for suffix in ["/api/agent/activity", "/api/agent/status"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            return validate_server_url(prefix);
        }
    }
    for suffix in ["/ws/agent", "/ws/dashboard"] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            return validate_server_url(&to_http_base(prefix));
        }
    }
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        return validate_server_url(&to_http_base(trimmed));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return validate_server_url(trimmed);
    }
    validate_server_url(&format!("http://{trimmed}"))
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

fn validate_server_url(raw: &str) -> Result<String> {
    let mut parsed = Url::parse(raw).map_err(|err| anyhow!("无效的后端地址 '{raw}': {err}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        bail!("后端地址仅支持 http:// 或 https://");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        bail!("后端根地址不能包含 query 或 fragment");
    }
    let path = parsed.path().trim_end_matches('/');
    if path == "/api" {
        bail!("请填写服务端根地址，不要带 /api 后缀");
    }
    if path.is_empty() || path == "/" {
        parsed.set_path("");
    }
    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

fn default_base_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn resolve_default_config_path(base_dir: &Path) -> PathBuf {
    let exe_candidate = base_dir.join(DEFAULT_CONFIG_FILE);
    if exe_candidate.is_file() {
        return exe_candidate;
    }
    let cwd_candidate = env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(DEFAULT_CONFIG_FILE);
    if cwd_candidate.is_file() {
        return cwd_candidate;
    }
    exe_candidate
}

fn read_config_file(path: &Path) -> Result<StoredCliConfig> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("读取配置文件失败: {}", path.display()))?;
    serde_json::from_str::<StoredCliConfig>(&raw)
        .with_context(|| format!("解析配置文件失败: {}", path.display()))
}

fn write_config_atomic(path: &Path, config: &StoredCliConfig) -> Result<()> {
    let raw = serde_json::to_string_pretty(config)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    write_atomic(path, &format!("{raw}\n"))
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let temp = path.with_extension(format!("tmp-{}", Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let res: io::Result<()> = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    res.with_context(|| format!("写入文件失败: {}", path.display()))
}

fn ensure_stable_identity(path: &Path) -> Result<StoredIdentity> {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(identity) = serde_json::from_str::<StoredIdentity>(&raw)
        && !identity.device_id.trim().is_empty()
    {
        return Ok(identity);
    }
    let identity = StoredIdentity {
        device_id: generate_device_id(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let raw = serde_json::to_string_pretty(&identity)?;
    let _ = write_atomic(path, &format!("{raw}\n"));
    Ok(identity)
}

fn generate_device_id() -> String {
    let base = hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_else(|| std::env::consts::OS.to_string());
    let slug: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let prefix = if slug.is_empty() {
        std::env::consts::OS
    } else {
        slug
    };
    let suffix = &Uuid::new_v4().simple().to_string()[..6];
    format!("{prefix}-{suffix}")
}

fn non_empty_map(map: &HashMap<String, String>, key: &str) -> Option<String> {
    map.get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let p = env::temp_dir().join(format!("eom-cli-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn precedence_cli_beats_env_beats_file() {
        let dir = temp_dir();
        let cfg_file = dir.join("custom.json");
        fs::write(
            &cfg_file,
            r#"{
                "serverApiBaseUrl": "http://from-file:5010",
                "apiToken": "file-token",
                "deviceId": "file-device",
                "heartbeatSecs": 90
            }"#,
        )
        .unwrap();

        let mut env_map = HashMap::new();
        env_map.insert(
            "EYES_ON_ME_SERVER".to_string(),
            "http://from-env:5010".to_string(),
        );
        env_map.insert("AGENT_API_TOKEN".to_string(), "env-token".to_string());

        let args = vec![
            "--config".into(),
            cfg_file.to_string_lossy().into_owned(),
            "--server=https://from-cli.example.com/".into(),
            "--device-id".into(),
            "cli-dev".into(),
        ];

        let ParseOutcome::Run(cfg) = resolve_with_inputs(&args, &env_map, dir.clone()).unwrap()
        else {
            panic!("expected Run outcome");
        };
        assert_eq!(cfg.server_api_base_url, "https://from-cli.example.com");
        assert_eq!(cfg.api_token, "env-token");
        assert_eq!(cfg.device_id, "cli-dev");
        assert_eq!(cfg.heartbeat_secs, 90);
        assert!(!cfg.token_from_cli);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_writes_reusable_config_file() {
        let dir = temp_dir();
        let cfg_file = dir.join("saved.json");
        let args = vec![
            "--config".into(),
            cfg_file.to_string_lossy().into_owned(),
            "--server".into(),
            "127.0.0.1:5010".into(),
            "--device-id".into(),
            "desk-01".into(),
            "--screenshots".into(),
            "--screenshot-cooldown".into(),
            "180".into(),
            "--save".into(),
        ];

        let ParseOutcome::Run(first) =
            resolve_with_inputs(&args, &HashMap::new(), dir.clone()).unwrap()
        else {
            panic!("expected Run outcome");
        };
        assert_eq!(first.saved_to.as_deref(), Some(cfg_file.as_path()));
        assert!(first.screenshots.enabled);
        assert_eq!(first.screenshots.cooldown_secs, 180);

        let reload_args = vec!["--config".into(), cfg_file.to_string_lossy().into_owned()];
        let ParseOutcome::Run(second) =
            resolve_with_inputs(&reload_args, &HashMap::new(), dir.clone()).unwrap()
        else {
            panic!("expected Run outcome");
        };
        assert_eq!(second.server_api_base_url, "http://127.0.0.1:5010");
        assert_eq!(second.device_id, "desk-01");
        assert!(second.screenshots.enabled);
        assert_eq!(second.screenshots.cooldown_secs, 180);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_urls_and_rejects_api_suffix() {
        assert_eq!(
            normalize_server_api_base_url("ws://192.168.1.9:5010/ws/agent").unwrap(),
            "http://192.168.1.9:5010"
        );
        assert_eq!(
            normalize_server_api_base_url("127.0.0.1:5010").unwrap(),
            "http://127.0.0.1:5010"
        );
        assert!(normalize_server_api_base_url("http://127.0.0.1:5010/api").is_err());
    }
}
