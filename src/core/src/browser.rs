//! Browser recognition, URL normalization, strict domain inference, and
//! Firefox-family `mozlz4` sessionstore parsing with per-instance mtime/size cache.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eyes_on_me_shared::{ActivityApp, BrowserContext};
use serde_json::Value;
use url::Url;

const MAX_MOZLZ4_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct NativeBrowserPage {
    pub page_title: Option<String>,
    pub url: Option<String>,
    pub source: &'static str,
    pub confidence: f32,
}

#[derive(Debug, Clone)]
struct BrowserDefinition {
    family: &'static str,
    name: &'static str,
    bundle_ids: &'static [&'static str],
    processes: &'static [&'static str],
    app_names: &'static [&'static str],
}

const BROWSERS: &[BrowserDefinition] = &[
    BrowserDefinition {
        family: "chromium",
        name: "Google Chrome",
        bundle_ids: &[
            "com.google.chrome",
            "com.google.chrome.canary",
            "com.google.chrome.beta",
            "com.google.chrome.dev",
            "org.chromium.chromium",
        ],
        processes: &["chrome.exe", "chrome", "chromium.exe", "chromium"],
        app_names: &["google chrome", "chrome", "chromium"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Microsoft Edge",
        bundle_ids: &[
            "com.microsoft.edgemac",
            "com.microsoft.edgemac.beta",
            "com.microsoft.edgemac.dev",
            "com.microsoft.edge",
        ],
        processes: &["msedge.exe", "msedge"],
        app_names: &["microsoft edge", "edge"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Brave",
        bundle_ids: &[
            "com.brave.browser",
            "com.brave.browser.beta",
            "com.brave.browser.nightly",
        ],
        processes: &["brave.exe", "brave"],
        app_names: &["brave browser", "brave"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Opera",
        bundle_ids: &[
            "com.operasoftware.opera",
            "com.operasoftware.operanext",
            "com.operasoftware.operagx",
        ],
        processes: &["opera.exe", "launcher.exe", "opera", "launcher"],
        app_names: &["opera", "opera gx"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Vivaldi",
        bundle_ids: &["com.vivaldi.vivaldi"],
        processes: &["vivaldi.exe", "vivaldi"],
        app_names: &["vivaldi"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Arc",
        bundle_ids: &["company.thebrowser.browser"],
        processes: &["arc.exe", "arc"],
        app_names: &["arc"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Dia",
        bundle_ids: &["company.thebrowser.dia"],
        processes: &["dia.exe", "dia"],
        app_names: &["dia"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Comet",
        bundle_ids: &["ai.perplexity.comet"],
        processes: &["comet.exe", "comet"],
        app_names: &["comet"],
    },
    BrowserDefinition {
        family: "firefox",
        name: "Zen Browser",
        bundle_ids: &["app.zen-browser.zen"],
        processes: &["zen.exe", "zen"],
        app_names: &["zen browser", "zen"],
    },
    BrowserDefinition {
        family: "firefox",
        name: "Firefox",
        bundle_ids: &[
            "org.mozilla.firefox",
            "org.mozilla.firefoxdeveloperedition",
            "net.waterfox.waterfox",
            "io.gitlab.librewolf-community.librewolf",
        ],
        processes: &[
            "firefox.exe",
            "firefox",
            "waterfox.exe",
            "waterfox",
            "librewolf",
            "floorp",
        ],
        app_names: &[
            "mozilla firefox",
            "firefox",
            "waterfox",
            "librewolf",
            "floorp",
        ],
    },
    BrowserDefinition {
        family: "webkit",
        name: "Safari",
        bundle_ids: &["com.apple.safari"],
        processes: &["safari.exe", "safari"],
        app_names: &["safari"],
    },
    BrowserDefinition {
        family: "webkit",
        name: "Orion",
        bundle_ids: &["com.kagi.kagimacos"],
        processes: &["orion.exe", "orion"],
        app_names: &["orion"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "QQ Browser",
        bundle_ids: &[],
        processes: &["qqbrowser.exe", "qqbrowser"],
        app_names: &["qq browser", "qqbrowser", "qq浏览器"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "360 Browser",
        bundle_ids: &[],
        processes: &["360se.exe", "360chrome.exe", "360se", "360chrome"],
        app_names: &["360 browser", "360se", "360chrome", "360浏览器"],
    },
    BrowserDefinition {
        family: "chromium",
        name: "Sogou Browser",
        bundle_ids: &[],
        processes: &["sogouexplorer.exe", "sogouexplorer"],
        app_names: &["sogou browser", "sogouexplorer", "搜狗浏览器"],
    },
];

pub fn is_browser_app(app: &ActivityApp) -> bool {
    match_browser(app).is_some()
}

pub fn is_browser_name(app_name: &str) -> bool {
    let lower = normalize(app_name);
    BROWSERS.iter().any(|browser| {
        browser
            .app_names
            .iter()
            .any(|candidate| normalize(candidate) == lower)
            || browser
                .processes
                .iter()
                .any(|candidate| normalize(candidate) == lower)
    })
}

/// Per-instance sessionstore cache avoiding repeated decompression of multi-MB `recovery.jsonlz4`.
#[derive(Debug, Default)]
pub struct SessionStoreCache {
    entries: HashMap<PathBuf, (Option<SystemTime>, u64, Value)>,
}

impl SessionStoreCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lookup_firefox_url(&mut self, app_name: &str, window_title: &str) -> Option<String> {
        let app_lower = app_name.to_ascii_lowercase();
        let base_dir = firefox_family_session_store_base_dir(&app_lower)?;
        let ini_content = fs::read_to_string(base_dir.join("profiles.ini")).ok()?;
        let profile_dir = firefox_family_profile_dir_from_ini(&base_dir, &ini_content)?;

        for session_path in [
            profile_dir
                .join("sessionstore-backups")
                .join("recovery.jsonlz4"),
            profile_dir.join("sessionstore.jsonlz4"),
        ] {
            let Ok(meta) = fs::metadata(&session_path) else {
                continue;
            };
            let mtime = meta.modified().ok();
            let len = meta.len();
            let needs_reload = self
                .entries
                .get(&session_path)
                .is_none_or(|(cached_mtime, cached_len, _)| {
                    *cached_mtime != mtime || *cached_len != len
                });
            if needs_reload {
                let Ok(raw) = fs::read(&session_path) else {
                    continue;
                };
                let Ok(decoded) = decode_mozlz4_bytes(&raw) else {
                    continue;
                };
                let Ok(value) = serde_json::from_slice::<Value>(&decoded) else {
                    continue;
                };
                self.entries.insert(session_path.clone(), (mtime, len, value));
            }
            if let Some((_, _, value)) = self.entries.get(&session_path)
                && let Some(url) = extract_unique_tab_url_from_session_store(value, window_title)
            {
                return Some(url);
            }
        }
        None
    }
}

pub fn build_browser_context(
    app: &ActivityApp,
    window_title: Option<&str>,
    native_page: Option<NativeBrowserPage>,
    session_cache: Option<&mut SessionStoreCache>,
) -> Option<BrowserContext> {
    let browser = match_browser(app)?;
    let mut title = infer_page_title(window_title, browser);
    let mut url = None;
    let mut domain = None;
    let mut source = "window-title".to_string();
    let mut confidence: f32 = if title.is_some() { 0.42 } else { 0.18 };

    if let Some(native_page) = native_page {
        if let Some(page_title) = native_page.page_title {
            title = Some(page_title);
        }
        url = native_page
            .url
            .and_then(|value| normalize_possible_url(&value));
        domain = url.as_deref().and_then(url_domain);
        source = native_page.source.to_string();
        confidence = native_page.confidence;
    }

    if url.is_none()
        && browser.family == "firefox"
        && let Some(title_ref) = window_title
        && let Some(cache) = session_cache
        && let Some(sessionstore_url) = cache.lookup_firefox_url(&app.name, title_ref)
    {
        domain = url_domain(&sessionstore_url);
        url = Some(sessionstore_url);
        source = "firefox-sessionstore".to_string();
        confidence = confidence.max(0.94);
    }

    if url.is_none() {
        url = window_title.and_then(infer_url_from_title);
        if url.is_some() {
            source = "window-title-url".to_string();
            confidence = confidence.max(0.74);
        }
    }

    if domain.is_none() {
        domain = url.as_deref().and_then(url_domain);
    }

    if domain.is_none() {
        domain = title.as_deref().and_then(infer_domain_from_text);
        if domain.is_some() {
            source = "window-title-domain".to_string();
            confidence = confidence.max(0.56);
        }
    }

    Some(BrowserContext {
        family: browser.family.to_string(),
        name: browser.name.to_string(),
        page_title: title,
        url,
        domain,
        source,
        confidence,
    })
}

pub fn page_signature(
    browser: Option<&BrowserContext>,
    window_title: Option<&str>,
) -> Option<String> {
    let url = browser.and_then(|context| context.url.as_deref());
    let title = browser
        .and_then(|context| context.page_title.as_deref())
        .or(window_title);

    match (url, title) {
        (Some(url), Some(title)) => Some(format!("{url}\u{1f}{title}")),
        (Some(url), None) => Some(url.to_string()),
        (None, Some(title)) => Some(title.to_string()),
        (None, None) => None,
    }
}

/// Only stabilizes browser context when URL is missing AND the window title is non-empty
/// and matches — avoids bleeding an old tab's URL into an untitled or distinct tab.
/// When `strict_unknown` is true (e.g. restrictive domain rules configured), refuses
/// to inherit URL/domain from history.
pub fn stabilize_browser_context(
    browser: Option<BrowserContext>,
    prev_app_id: Option<&str>,
    prev_window_title: Option<&str>,
    prev_browser: Option<&BrowserContext>,
    app: &ActivityApp,
    window_title: Option<&str>,
    strict_unknown: bool,
) -> Option<BrowserContext> {
    if strict_unknown {
        return browser;
    }
    let non_empty_title = window_title.map(str::trim).filter(|t| !t.is_empty());
    let same_titled_window = prev_app_id == Some(app.id.as_str())
        && non_empty_title.is_some()
        && prev_window_title.map(str::trim) == non_empty_title
        && prev_browser.is_some();

    match (browser, prev_browser) {
        (Some(mut current), Some(prev)) if same_titled_window && current.url.is_none() => {
            current.url = prev.url.clone();
            if current.domain.is_none() {
                current.domain = prev.domain.clone();
            }
            if current.page_title.is_none() {
                current.page_title = prev.page_title.clone();
            }
            Some(current)
        }
        (Some(current), _) => Some(current),
        (None, Some(prev)) if same_titled_window => Some(prev.clone()),
        (None, _) => None,
    }
}

fn match_browser(app: &ActivityApp) -> Option<&'static BrowserDefinition> {
    let normalized_id = normalize(&app.id);
    let normalized_name = normalize(&app.name);
    let normalized_title = app.title.as_deref().map(normalize);
    let proc_name = process_name(&app.id);

    BROWSERS.iter().find(|browser| {
        browser
            .bundle_ids
            .iter()
            .any(|value| normalized_id == normalize(value))
            || browser
                .processes
                .iter()
                .any(|value| {
                    let v = normalize(value);
                    normalized_id.ends_with(&v) || proc_name == v
                })
            || browser.app_names.iter().any(|value| {
                let v = normalize(value);
                normalized_name == v || normalized_title.as_deref() == Some(v.as_str())
            })
    })
}

fn infer_page_title(window_title: Option<&str>, browser: &BrowserDefinition) -> Option<String> {
    let raw = window_title?.trim();
    if raw.is_empty() {
        return None;
    }

    for separator in [" - ", " — ", " – ", " | ", " · "] {
        if let Some((head, tail)) = raw.rsplit_once(separator)
            && tail_matches_browser(&normalize(tail), browser)
        {
            return clean_page_title(head);
        }
        if let Some((head, tail)) = raw.split_once(separator)
            && tail_matches_browser(&normalize(head), browser)
        {
            return clean_page_title(tail);
        }
    }

    clean_page_title(raw)
}

fn tail_matches_browser(value: &str, browser: &BrowserDefinition) -> bool {
    let name = normalize(browser.name);
    value == name
        || value.contains(&name)
        || browser
            .app_names
            .iter()
            .any(|candidate| value.contains(&normalize(candidate)))
}

fn clean_page_title(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || normalize_possible_url(trimmed).is_some() {
        return None;
    }
    Some(trimmed.to_string())
}

fn url_domain(value: &str) -> Option<String> {
    Url::parse(value)
        .ok()
        .and_then(|parsed| parsed.domain().or_else(|| parsed.host_str()).map(str::to_string))
}

fn infer_url_from_title(window_title: &str) -> Option<String> {
    let title = window_title.trim();
    if title.is_empty() {
        return None;
    }

    if let Some(url) = title
        .split_whitespace()
        .next()
        .and_then(normalize_possible_url)
    {
        return Some(url);
    }

    for separator in [" - ", " — ", " – ", " | ", " · "] {
        for part in title.rsplit(separator) {
            if let Some(url) = normalize_possible_url(part) {
                return Some(url);
            }
        }
    }

    infer_domain_from_text(title).and_then(|domain| normalize_possible_url(&domain))
}

fn infer_domain_from_text(value: &str) -> Option<String> {
    value
        .split(|ch: char| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '|' | '—' | '–' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
                )
        })
        .find_map(domain_from_candidate)
}

fn domain_from_candidate(candidate: &str) -> Option<String> {
    let trimmed = trim_url_candidate(candidate)
        .trim_matches(|ch: char| ch.is_control() || matches!(ch, '\u{200b}' | '\u{feff}' | '。'))
        .trim_end_matches('.');
    if trimmed.is_empty() || trimmed.contains(' ') {
        return None;
    }
    normalize_possible_url(trimmed).and_then(|url| url_domain(&url))
}

pub fn normalize_possible_url(value: &str) -> Option<String> {
    let candidate = trim_url_candidate(value)
        .trim_matches(|ch: char| ch.is_control() || matches!(ch, '\u{200b}' | '\u{feff}'))
        .trim_end_matches('.');

    if candidate.is_empty() || candidate.contains(' ') {
        return None;
    }

    let candidate_lower = candidate.to_ascii_lowercase();
    if candidate_lower.starts_with("http://")
        || candidate_lower.starts_with("https://")
        || candidate.contains("://")
        || candidate_lower.starts_with("about:")
        || candidate_lower.starts_with("chrome:")
        || candidate_lower.starts_with("edge:")
        || candidate_lower.starts_with("file:")
    {
        return Some(candidate.to_string());
    }

    let (host, _) = split_host_and_rest(candidate);
    if is_probable_host(host) {
        let host_without_port = split_host_port(host).0;
        let scheme = if host_without_port.eq_ignore_ascii_case("localhost")
            || is_probable_ipv4(host_without_port)
        {
            "http://"
        } else {
            "https://"
        };
        return Some(format!("{scheme}{}", candidate.trim_end_matches('/')));
    }

    None
}

fn trim_url_candidate(value: &str) -> &str {
    value.trim().trim_matches(|ch: char| {
        matches!(
            ch,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';'
        )
    })
}

fn split_host_and_rest(value: &str) -> (&str, &str) {
    if let Some(index) = value.find(|ch| ['/', '?', '#'].contains(&ch)) {
        (&value[..index], &value[index..])
    } else {
        (value, "")
    }
}

fn split_host_port(value: &str) -> (&str, Option<&str>) {
    if let Some(index) = value.rfind(':') {
        let host = &value[..index];
        let port = &value[index + 1..];
        if !host.is_empty() && !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()) {
            return (host, Some(port));
        }
    }
    (value, None)
}

fn is_probable_ipv4(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.chars().all(|ch| ch.is_ascii_digit())
                && part.parse::<u8>().is_ok()
        })
}

fn is_probable_host(value: &str) -> bool {
    let host = value.trim().trim_end_matches('.');
    if host.is_empty() || host.contains("://") || host.contains('@') {
        return false;
    }
    let (host_without_port, _) = split_host_port(host);
    host_without_port.eq_ignore_ascii_case("localhost")
        || is_probable_ipv4(host_without_port)
        || looks_like_domain(host_without_port)
}

/// Filters out common source/config/document/media/archive filenames (`server.log`,
/// `app.yaml`, `main.py`, `bundle.zip`) that previously got misclassified as domains.
fn looks_like_domain(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return false;
    }
    let suffix = parts.last().copied().unwrap_or_default().to_ascii_lowercase();
    if matches!(
        suffix.as_str(),
        "rs" | "vue"
            | "svelte"
            | "tsx"
            | "ts"
            | "jsx"
            | "js"
            | "mjs"
            | "cjs"
            | "py"
            | "rb"
            | "go"
            | "java"
            | "kt"
            | "swift"
            | "cs"
            | "cpp"
            | "hpp"
            | "c"
            | "h"
            | "sql"
            | "sh"
            | "zsh"
            | "bash"
            | "ps1"
            | "bat"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "ini"
            | "env"
            | "conf"
            | "cfg"
            | "lock"
            | "log"
            | "txt"
            | "md"
            | "csv"
            | "pdf"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "mp4"
            | "mov"
            | "mp3"
            | "wav"
            | "zip"
            | "tar"
            | "gz"
            | "rar"
            | "dmg"
            | "exe"
            | "dll"
            | "dylib"
            | "so"
            | "bak"
            | "tmp"
            | "db"
            | "sqlite"
            | "local"
            | "internal"
            | "example"
    ) {
        return false;
    }
    // Reject purely numeric labels like `v1.2` or `1.2`
    if parts.iter().all(|part| part.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    suffix.len() >= 2 && suffix.chars().all(|ch| ch.is_ascii_alphabetic())
}

fn normalize(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

fn process_name(value: &str) -> String {
    value
        .rsplit(['/', '\\'])
        .next()
        .map(normalize)
        .unwrap_or_default()
}

fn firefox_family_session_store_base_dir(app_lower: &str) -> Option<PathBuf> {
    let home_dir = env::var_os("HOME").map(PathBuf::from)?;
    #[cfg(target_os = "macos")]
    {
        let app_support = home_dir.join("Library").join("Application Support");
        if app_lower.contains("zen") {
            Some(app_support.join("Zen"))
        } else if app_lower.contains("waterfox") {
            Some(app_support.join("Waterfox"))
        } else if app_lower.contains("librewolf") {
            Some(app_support.join("LibreWolf"))
        } else if app_lower.contains("floorp") {
            Some(app_support.join("Floorp"))
        } else if app_lower.contains("firefox") {
            Some(app_support.join("Firefox"))
        } else {
            None
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if app_lower.contains("librewolf") {
            Some(home_dir.join(".librewolf"))
        } else if app_lower.contains("waterfox") {
            Some(home_dir.join(".waterfox"))
        } else if app_lower.contains("zen") {
            Some(home_dir.join(".zen"))
        } else if app_lower.contains("floorp") {
            Some(home_dir.join(".floorp"))
        } else if app_lower.contains("firefox") {
            Some(home_dir.join(".mozilla").join("firefox"))
        } else {
            None
        }
    }
}

pub fn firefox_family_profile_dir_from_ini(base_dir: &Path, ini_content: &str) -> Option<PathBuf> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SectionKind {
        Other,
        Install,
        Profile,
    }

    let mut section = SectionKind::Other;
    let mut install_default_path: Option<PathBuf> = None;
    let mut profile_path: Option<String> = None;
    let mut profile_is_relative = true;
    let mut profile_is_default = false;
    let mut default_profile_path: Option<PathBuf> = None;
    let mut first_profile_path: Option<PathBuf> = None;

    let finalize_profile = |profile_path: &mut Option<String>,
                            profile_is_relative: &mut bool,
                            profile_is_default: &mut bool,
                            default_profile_path: &mut Option<PathBuf>,
                            first_profile_path: &mut Option<PathBuf>| {
        let Some(path) = profile_path.take() else {
            *profile_is_relative = true;
            *profile_is_default = false;
            return;
        };
        let resolved = if *profile_is_relative {
            base_dir.join(&path)
        } else {
            PathBuf::from(&path)
        };
        if first_profile_path.is_none() {
            *first_profile_path = Some(resolved.clone());
        }
        if *profile_is_default {
            *default_profile_path = Some(resolved);
        }
        *profile_is_relative = true;
        *profile_is_default = false;
    };

    for raw_line in ini_content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if section == SectionKind::Profile {
                finalize_profile(
                    &mut profile_path,
                    &mut profile_is_relative,
                    &mut profile_is_default,
                    &mut default_profile_path,
                    &mut first_profile_path,
                );
            }
            let section_name = &line[1..line.len() - 1];
            section = if section_name.starts_with("Install") {
                SectionKind::Install
            } else if section_name.starts_with("Profile") {
                SectionKind::Profile
            } else {
                SectionKind::Other
            };
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match section {
            SectionKind::Install if key == "Default" => {
                install_default_path = Some(base_dir.join(value));
            }
            SectionKind::Profile => match key {
                "Path" => profile_path = Some(value.to_string()),
                "IsRelative" => profile_is_relative = value != "0",
                "Default" => profile_is_default = value == "1",
                _ => {}
            },
            _ => {}
        }
    }

    if section == SectionKind::Profile {
        finalize_profile(
            &mut profile_path,
            &mut profile_is_relative,
            &mut profile_is_default,
            &mut default_profile_path,
            &mut first_profile_path,
        );
    }

    install_default_path
        .or(default_profile_path)
        .or(first_profile_path)
}

pub fn decode_mozlz4_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    const HEADER: &[u8; 8] = b"mozLz40\0";

    if data.len() < 12 {
        return Err("mozlz4 data too short".to_string());
    }
    if &data[..8] != HEADER {
        return Err("invalid mozlz4 header".to_string());
    }

    let expected_len = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    if expected_len > MAX_MOZLZ4_DECOMPRESSED_BYTES {
        return Err(format!(
            "mozlz4 expected length {expected_len} exceeds safety limit"
        ));
    }
    let src = &data[12..];
    let mut out = Vec::with_capacity(expected_len.min(src.len().saturating_mul(8).max(4096)));
    let mut index = 0usize;

    while index < src.len() {
        let token = src[index];
        index += 1;

        let mut literal_len = (token >> 4) as usize;
        if literal_len == 15 {
            loop {
                let extra = *src
                    .get(index)
                    .ok_or_else(|| "mozlz4 literal length overflow".to_string())?;
                index += 1;
                literal_len = literal_len
                    .checked_add(extra as usize)
                    .ok_or_else(|| "mozlz4 literal length arithmetic overflow".to_string())?;
                if extra != 255 {
                    break;
                }
            }
        }

        let literal_end = index
            .checked_add(literal_len)
            .ok_or_else(|| "mozlz4 literal block overflow".to_string())?;
        if literal_end > src.len() {
            return Err("mozlz4 literal block overflow".to_string());
        }
        if out.len().saturating_add(literal_len) > MAX_MOZLZ4_DECOMPRESSED_BYTES {
            return Err("mozlz4 output exceeds safety limit".to_string());
        }
        out.extend_from_slice(&src[index..literal_end]);
        index = literal_end;

        if index >= src.len() {
            break;
        }

        let lo = *src
            .get(index)
            .ok_or_else(|| "mozlz4 offset overflow".to_string())?;
        let hi = *src
            .get(index + 1)
            .ok_or_else(|| "mozlz4 offset overflow".to_string())?;
        let offset = u16::from_le_bytes([lo, hi]) as usize;
        index += 2;

        if offset == 0 || offset > out.len() {
            return Err("invalid mozlz4 offset".to_string());
        }

        let mut match_len = (token & 0x0F) as usize;
        if match_len == 15 {
            loop {
                let extra = *src
                    .get(index)
                    .ok_or_else(|| "mozlz4 match length overflow".to_string())?;
                index += 1;
                match_len = match_len
                    .checked_add(extra as usize)
                    .ok_or_else(|| "mozlz4 match length arithmetic overflow".to_string())?;
                if extra != 255 {
                    break;
                }
            }
        }
        match_len = match_len
            .checked_add(4)
            .ok_or_else(|| "mozlz4 match length overflow".to_string())?;
        if out.len().saturating_add(match_len) > MAX_MOZLZ4_DECOMPRESSED_BYTES {
            return Err("mozlz4 output exceeds safety limit".to_string());
        }

        let mut match_index = out.len() - offset;
        for _ in 0..match_len {
            let value = *out
                .get(match_index)
                .ok_or_else(|| "mozlz4 match reference overflow".to_string())?;
            out.push(value);
            match_index += 1;
        }
    }

    if out.len() != expected_len {
        return Err(format!(
            "mozlz4 decoded length mismatch: expected={expected_len}, actual={}",
            out.len()
        ));
    }

    Ok(out)
}

fn normalize_session_store_title(value: &str) -> String {
    [
        " — Mozilla Firefox",
        " - Mozilla Firefox",
        " — Firefox",
        " - Firefox",
        " — Firefox Developer Edition",
        " - Firefox Developer Edition",
        " — Waterfox",
        " - Waterfox",
        " — LibreWolf",
        " - LibreWolf",
        " — Floorp",
        " - Floorp",
        " — Zen Browser",
        " - Zen Browser",
        " — Zen",
        " - Zen",
    ]
    .into_iter()
    .fold(value, |current, suffix| {
        current.strip_suffix(suffix).unwrap_or(current)
    })
    .trim()
    .to_string()
}

/// Strict unique exact-title match (Work-Review v1.2.2 hardening): avoids attributing
/// an ambiguous or unrelated tab URL when multiple tabs share similar substrings.
pub fn extract_unique_tab_url_from_session_store(
    value: &Value,
    window_title: &str,
) -> Option<String> {
    let windows = value.get("windows")?.as_array()?;
    let target_title = normalize_session_store_title(window_title);
    if target_title.is_empty() {
        return None;
    }

    let mut exact_urls: Vec<String> = Vec::new();
    for window in windows {
        let Some(tabs) = window.get("tabs").and_then(|v| v.as_array()) else {
            continue;
        };
        for tab in tabs {
            let Some(entries) = tab.get("entries").and_then(|v| v.as_array()) else {
                continue;
            };
            if entries.is_empty() {
                continue;
            }
            let selected_entry_index = tab
                .get("index")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .saturating_sub(1) as usize;
            let entry = entries
                .get(selected_entry_index)
                .or_else(|| entries.last())
                .unwrap_or(&entries[0]);

            let entry_title = entry
                .get("title")
                .and_then(|v| v.as_str())
                .map(normalize_session_store_title)
                .unwrap_or_default();
            if entry_title != target_title {
                continue;
            }
            let Some(raw_url) = entry.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(url) = normalize_possible_url(raw_url) else {
                continue;
            };
            if !exact_urls.contains(&url) {
                exact_urls.push(url);
            }
        }
    }

    (exact_urls.len() == 1).then(|| exact_urls.into_iter().next().unwrap())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rejects_filenames_as_domains() {
        assert_eq!(infer_domain_from_text("server.log"), None);
        assert_eq!(infer_domain_from_text("config.yaml"), None);
        assert_eq!(infer_domain_from_text("main.py"), None);
        assert_eq!(infer_domain_from_text("release.zip"), None);
        assert_eq!(infer_domain_from_text("v1.2"), None);
        assert_eq!(
            infer_domain_from_text("visit github.com now"),
            Some("github.com".to_string())
        );
    }

    #[test]
    fn decodes_mozlz4_and_rejects_huge_header() {
        let data = [
            b'm', b'o', b'z', b'L', b'z', b'4', b'0', 0, 9, 0, 0, 0, 0x32, b'a', b'b', b'c', 0x03,
            0x00,
        ];
        assert_eq!(decode_mozlz4_bytes(&data).unwrap(), b"abcabcabc");

        let huge = [b'm', b'o', b'z', b'L', b'z', b'4', b'0', 0, 0xFF, 0xFF, 0xFF, 0xFF];
        assert!(decode_mozlz4_bytes(&huge).is_err());
    }

    #[test]
    fn requires_unique_exact_title_in_sessionstore() {
        let unique = json!({
            "windows": [{
                "tabs": [{
                    "index": 1,
                    "entries": [{"url": "https://example.com/a", "title": "Unique Page"}]
                }]
            }]
        });
        assert_eq!(
            extract_unique_tab_url_from_session_store(&unique, "Unique Page — Zen Browser")
                .as_deref(),
            Some("https://example.com/a")
        );

        let ambiguous = json!({
            "windows": [{
                "tabs": [
                    {"index": 1, "entries": [{"url": "https://a.example/1", "title": "Docs"}]},
                    {"index": 1, "entries": [{"url": "https://b.example/2", "title": "Docs"}]}
                ]
            }]
        });
        assert_eq!(
            extract_unique_tab_url_from_session_store(&ambiguous, "Docs - Mozilla Firefox"),
            None
        );
    }

    #[test]
    fn stabilizes_only_when_not_strict_and_title_non_empty() {
        let app = ActivityApp {
            id: "com.google.Chrome".into(),
            name: "Google Chrome".into(),
            title: None,
            pid: Some(1),
        };
        let prev = BrowserContext {
            family: "chromium".into(),
            name: "Google Chrome".into(),
            page_title: Some("Tab".into()),
            url: Some("https://old.example".into()),
            domain: Some("old.example".into()),
            source: "ax".into(),
            confidence: 0.9,
        };
        let cur = BrowserContext {
            family: "chromium".into(),
            name: "Google Chrome".into(),
            page_title: None,
            url: None,
            domain: None,
            source: "title".into(),
            confidence: 0.4,
        };
        assert!(
            stabilize_browser_context(
                Some(cur.clone()),
                Some("com.google.Chrome"),
                Some("Tab"),
                Some(&prev),
                &app,
                Some("Tab"),
                true,
            )
            .unwrap()
            .url
            .is_none()
        );
        assert!(
            stabilize_browser_context(
                Some(cur),
                Some("com.google.Chrome"),
                Some(""),
                Some(&prev),
                &app,
                Some(""),
                false,
            )
            .unwrap()
            .url
            .is_none()
        );
    }

    #[test]
    fn resolves_default_profile_from_profiles_ini() {
        let base_dir = Path::new("/tmp/Firefox");
        let ini = "[Install123]\nDefault=Profiles/install-default\n\n[Profile0]\nIsRelative=1\nPath=Profiles/first\n";
        assert_eq!(
            firefox_family_profile_dir_from_ini(base_dir, ini).unwrap(),
            base_dir.join("Profiles/install-default")
        );
    }
}
