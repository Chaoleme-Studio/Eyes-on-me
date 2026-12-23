//! Privacy filtering, incognito/private window detection, domain normalization,
//! and credential/PII redaction. Zero global mutable state outside immutable Regex caches.

use std::collections::HashSet;

use eyes_on_me_shared::{ActivityApp, BrowserContext};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::knowledge::contains_ascii_word;

pub const ANONYMIZED_WINDOW_TITLE: &str = "Private Activity";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    #[default]
    Record,
    Anonymize,
    Skip,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnknownUrlFallback {
    #[default]
    Record,
    Anonymize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrivacyRule {
    pub pattern: String,
    #[serde(default)]
    pub mode: PrivacyMode,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CaptureFilters {
    #[serde(default)]
    pub default_mode: PrivacyMode,
    #[serde(default)]
    pub app_rules: Vec<PrivacyRule>,
    #[serde(default)]
    pub domain_rules: Vec<PrivacyRule>,
    #[serde(default = "default_true")]
    pub skip_private_windows: bool,
    #[serde(default)]
    pub unknown_url_fallback: Option<UnknownUrlFallback>,
    #[serde(default, skip_serializing)]
    pub ignored_apps: Vec<String>,
    #[serde(default, skip_serializing)]
    pub ignored_domains: Vec<String>,
}

impl Default for CaptureFilters {
    fn default() -> Self {
        Self {
            default_mode: PrivacyMode::Record,
            app_rules: Vec::new(),
            domain_rules: Vec::new(),
            skip_private_windows: true,
            unknown_url_fallback: None,
            ignored_apps: Vec::new(),
            ignored_domains: Vec::new(),
        }
    }
}

impl CaptureFilters {
    /// Migrates legacy `ignored_*` entries and deduplicates/normalizes rule lists.
    pub fn normalize(&mut self) {
        self.app_rules.extend(
            normalize_string_list(std::mem::take(&mut self.ignored_apps), false)
                .into_iter()
                .map(|pattern| PrivacyRule {
                    pattern,
                    mode: PrivacyMode::Anonymize,
                }),
        );
        self.domain_rules.extend(
            normalize_string_list(std::mem::take(&mut self.ignored_domains), true)
                .into_iter()
                .map(|pattern| PrivacyRule {
                    pattern,
                    mode: PrivacyMode::Anonymize,
                }),
        );
        normalize_privacy_rules(&mut self.app_rules, false);
        normalize_privacy_rules(&mut self.domain_rules, true);
    }

    pub fn effective_unknown_url_fallback(&self) -> UnknownUrlFallback {
        if let Some(explicit) = self.unknown_url_fallback {
            return explicit;
        }
        let has_restrictive_domain_rule = self
            .domain_rules
            .iter()
            .any(|rule| matches!(rule.mode, PrivacyMode::Anonymize | PrivacyMode::Skip));
        if has_restrictive_domain_rule {
            UnknownUrlFallback::Anonymize
        } else {
            UnknownUrlFallback::Record
        }
    }
}

pub struct FilteredCapture {
    pub app: ActivityApp,
    pub window_title: Option<String>,
    pub browser: Option<BrowserContext>,
    pub mode: PrivacyMode,
}

/// Applies privacy rules in order of strictness:
/// incognito window skip > strictest matching app/domain rule > unknown URL fallback.
pub fn apply_capture_filters(
    filters: &CaptureFilters,
    mut app: ActivityApp,
    mut window_title: Option<String>,
    browser: Option<BrowserContext>,
    is_browser: bool,
) -> FilteredCapture {
    if filters.skip_private_windows
        && is_browser
        && window_title
            .as_deref()
            .is_some_and(|title| is_private_browser_window_title(&app.name, title))
    {
        app.title = None;
        return FilteredCapture {
            app,
            window_title: None,
            browser: None,
            mode: PrivacyMode::Skip,
        };
    }

    let app_mode = matching_app_mode(filters, &app).unwrap_or(filters.default_mode);
    let domain_mode = matching_domain_mode(filters, browser.as_ref()).unwrap_or(PrivacyMode::Record);
    let mut mode = most_private(app_mode, domain_mode);

    if mode == PrivacyMode::Record
        && is_browser
        && filters.effective_unknown_url_fallback() == UnknownUrlFallback::Anonymize
    {
        let domain_known = browser
            .as_ref()
            .and_then(|b| b.domain.as_deref().or(b.url.as_deref()))
            .and_then(normalize_domain_rule)
            .is_some();
        if !domain_known {
            mode = PrivacyMode::Anonymize;
        }
    }

    match mode {
        PrivacyMode::Record => FilteredCapture {
            app,
            window_title,
            browser,
            mode,
        },
        PrivacyMode::Anonymize => {
            let app_name = app.name.clone();
            app.id = format!("privacy.anonymized:{}", normalize_match_name(&app_name));
            app.title = None;
            app.pid = None;
            window_title = Some(ANONYMIZED_WINDOW_TITLE.to_string());
            FilteredCapture {
                app,
                window_title,
                browser: None,
                mode,
            }
        }
        PrivacyMode::Skip => {
            app.title = None;
            FilteredCapture {
                app,
                window_title: None,
                browser: None,
                mode,
            }
        }
    }
}

/// Fixed app rule matching: NEVER checks `rule.contains(app_name)` (which caused short
/// app names like `Go` or `Home` to match a rule for `Google Chrome`).
fn matching_app_mode(filters: &CaptureFilters, app: &ActivityApp) -> Option<PrivacyMode> {
    let normalized_name = normalize_match_name(&app.name);
    let raw_id_tail = app.id.rsplit(['/', '\\']).next().unwrap_or(app.id.as_str());
    let normalized_id = normalize_match_name(raw_id_tail);

    filters
        .app_rules
        .iter()
        .filter_map(|rule| {
            let normalized_rule = normalize_match_name(&rule.pattern);
            if normalized_rule.is_empty() {
                return None;
            }
            let name_hit = normalized_name == normalized_rule
                || contains_ascii_word(&normalized_name, &normalized_rule);
            let id_hit = !normalized_id.is_empty()
                && (normalized_id == normalized_rule
                    || (normalized_rule.len() >= 3 && normalized_id.contains(&normalized_rule)));
            (name_hit || id_hit).then_some(rule.mode)
        })
        .reduce(most_private)
}

fn matching_domain_mode(
    filters: &CaptureFilters,
    browser: Option<&BrowserContext>,
) -> Option<PrivacyMode> {
    let target_domain = browser.and_then(|b| {
        b.domain
            .as_deref()
            .and_then(normalize_domain_rule)
            .or_else(|| b.url.as_deref().and_then(normalize_domain_rule))
    })?;

    filters
        .domain_rules
        .iter()
        .filter_map(|rule| {
            let rule_domain = normalize_domain_rule(&rule.pattern)?;
            domain_matches(&target_domain, &rule_domain).then_some(rule.mode)
        })
        .reduce(most_private)
}

pub fn domain_matches(target: &str, rule: &str) -> bool {
    let target_host = target.split(':').next().unwrap_or(target);
    let rule_host = rule.split(':').next().unwrap_or(rule);
    !target_host.is_empty()
        && !rule_host.is_empty()
        && (target_host == rule_host || target_host.ends_with(&format!(".{rule_host}")))
}

pub fn most_private(left: PrivacyMode, right: PrivacyMode) -> PrivacyMode {
    match (left, right) {
        (PrivacyMode::Skip, _) | (_, PrivacyMode::Skip) => PrivacyMode::Skip,
        (PrivacyMode::Anonymize, _) | (_, PrivacyMode::Anonymize) => PrivacyMode::Anonymize,
        _ => PrivacyMode::Record,
    }
}

/// Single canonical domain normalizer used across config, privacy, browser, and categorization.
pub fn normalize_domain_rule(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(parsed) = Url::parse(trimmed)
        && let Some(host) = parsed
            .domain()
            .or_else(|| parsed.host_str())
            .map(|domain| domain.trim_matches('.').to_ascii_lowercase())
            .filter(|domain| !domain.is_empty())
    {
        return Some(host);
    }

    let without_scheme = trimmed
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let host = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = host
        .rsplit_once(':')
        .filter(|(_, port)| !port.is_empty() && port.chars().all(|ch| ch.is_ascii_digit()))
        .map(|(h, _)| h)
        .unwrap_or(host)
        .trim_matches('.');

    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

pub fn normalize_match_name(value: &str) -> String {
    normalize_display_app_name(value)
        .trim()
        .to_ascii_lowercase()
}

pub fn normalize_display_app_name(app_name: &str) -> String {
    let trimmed = app_name
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .trim();
    let normalized = trimmed.to_lowercase();

    match normalized.as_str() {
        "chrome" | "google chrome" => "Google Chrome".to_string(),
        "msedge" | "edge" | "microsoft edge" => "Microsoft Edge".to_string(),
        "brave" | "brave browser" => "Brave Browser".to_string(),
        "firefox" | "mozilla firefox" => "Firefox".to_string(),
        "safari" => "Safari".to_string(),
        "opera" | "opera gx" => "Opera".to_string(),
        "vivaldi" => "Vivaldi".to_string(),
        "chromium" => "Chromium".to_string(),
        "arc" => "Arc".to_string(),
        "zen browser" | "zen" => "Zen Browser".to_string(),
        "orion" => "Orion".to_string(),
        "qqbrowser" | "qq browser" | "qq浏览器" => "QQ Browser".to_string(),
        "360se" | "360chrome" | "360 browser" | "360浏览器" => "360 Browser".to_string(),
        "sogouexplorer" | "sogou browser" | "搜狗浏览器" => "Sogou Browser".to_string(),
        "code" | "visual studio code" => "Visual Studio Code".to_string(),
        "cursor" => "Cursor".to_string(),
        "wechat" => "WeChat".to_string(),
        _ => trimmed.to_string(),
    }
}

pub fn is_system_process(app_name: &str) -> bool {
    let name_lower = app_name.trim().to_lowercase();
    let name_lower = name_lower.trim_end_matches(".exe");

    matches!(
        name_lower,
        "desktop"
            | "lockapp"
            | "logonui"
            | "searchapp"
            | "searchhost"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "textinputhost"
            | "applicationframehost"
            | "dwm"
            | "csrss"
            | "taskmgr"
            | "loginwindow"
            | "screensaverengine"
            | "screensaver"
            | "cinnamon-session"
            | "cinnamon-screensaver"
            | "gnome-shell"
            | "gnome-screensaver"
            | "plasmashell"
            | "kscreenlocker"
            | "xscreensaver"
            | "i3lock"
            | "swaylock"
            | "hyprlock"
            | "xfce4-session"
    )
}

/// Detects incognito / private browser windows from raw window title (multilingual).
pub fn is_private_browser_window_title(app_name: &str, raw_window_title: &str) -> bool {
    if !crate::browser::is_browser_name(app_name) {
        return false;
    }
    let trimmed = raw_window_title.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    let segments: Vec<&str> = lower
        .split(" - ")
        .flat_map(|s| s.split(" — "))
        .flat_map(|s| s.split(" – "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    const BRACKETED_MARKERS: &[&str] = &[
        "(incognito)",
        "[incognito]",
        "(inprivate)",
        "[inprivate]",
        "(private browsing)",
        "(private window)",
        "(private)",
        "(无痕)",
        "（无痕）",
        "(无痕模式)",
        "（无痕模式）",
        "(無痕)",
        "（無痕）",
        "(無痕模式)",
        "（無痕模式）",
        "(隐私浏览)",
        "（隐私浏览）",
        "(隱私瀏覽)",
        "（隱私瀏覽）",
        "(私密浏览)",
        "（私密浏览）",
        "(私密瀏覽)",
        "（私密瀏覽）",
        "(隐私窗口)",
        "（隐私窗口）",
        "(隱私視窗)",
        "（隱私視窗）",
        "(navigation privée)",
        "(privates fenster)",
        "(navegación privada)",
        "(シークレット)",
        "（シークレット）",
        "(プライベート)",
        "（プライベート）",
    ];
    if let Some(last) = segments.last()
        && BRACKETED_MARKERS.iter().any(|m| last.contains(m))
    {
        return true;
    }
    if segments.len() >= 2 {
        let prev = segments[segments.len() - 2];
        if BRACKETED_MARKERS.contains(&prev)
            || (segments.len() >= 3 && BRACKETED_MARKERS.iter().any(|m| prev.ends_with(m)))
        {
            return true;
        }
    }

    const TRAILING_MARKERS: &[&str] = &[
        "incognito",
        "inprivate",
        "private browsing",
        "private window",
        "private window with tor",
        "无痕模式",
        "無痕模式",
        "隐私浏览",
        "隱私瀏覽",
        "私密浏览",
        "私密瀏覽",
        "隐私窗口",
        "隱私視窗",
        "navigation privée",
        "privates fenster",
        "navegación privada",
        "シークレット",
        "プライベート ブラウジング",
        "プライベートブラウジング",
    ];
    if let Some(last) = segments.last()
        && TRAILING_MARKERS.iter().any(|marker| {
            *last == *marker
                || last.ends_with(marker)
                || last.starts_with(marker)
                || last.contains(&format!(" {marker}"))
                || last.contains(&format!("{marker} "))
        })
    {
        return true;
    }
    if segments.len() == 1 {
        let only = segments[0];
        if only == "inprivate"
            || only.starts_with("inprivate ")
            || only.contains("private browsing")
            || only.contains("无痕")
            || only.contains("無痕")
            || only.contains("隐私浏览")
            || only.contains("隱私瀏覽")
            || only.contains("私密浏览")
            || only.contains("私密瀏覽")
            || only.contains("私密窗口")
            || only.contains("隐私窗口")
        {
            return true;
        }
    }
    if segments.len() >= 2 && TRAILING_MARKERS.contains(&segments[segments.len() - 2]) {
        return true;
    }
    false
}

fn normalize_privacy_rules(rules: &mut Vec<PrivacyRule>, domains: bool) {
    let mut seen = HashSet::new();
    rules.retain_mut(|rule| {
        rule.pattern = if domains {
            normalize_domain_rule(&rule.pattern).unwrap_or_default()
        } else {
            rule.pattern.trim().to_string()
        };
        let key = if domains {
            rule.pattern.to_ascii_lowercase()
        } else {
            normalize_match_name(&rule.pattern)
        };
        !key.is_empty() && seen.insert(key)
    });
}

fn normalize_string_list(values: Vec<String>, lowercase: bool) -> Vec<String> {
    let mut normalized = Vec::new();
    let mut seen = HashSet::new();
    for value in values {
        let mut candidate = value.trim().to_string();
        if candidate.is_empty() {
            continue;
        }
        if lowercase {
            candidate = candidate.to_ascii_lowercase();
        }
        if seen.insert(candidate.to_ascii_lowercase()) {
            normalized.push(candidate);
        }
    }
    normalized
}

// ── Secret & PII Redaction (ported from Work-Review) ─────────────────────────

static DIRECT_SECRET_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
        r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]{16,}",
        r"\bsk-[A-Za-z0-9_-]{16,}",
        r"\bgh[pousr]_[A-Za-z0-9]{20,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bglpat-[A-Za-z0-9_-]{16,}",
        r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
        r"\bxapp-\d-[A-Za-z0-9-]{16,}",
        r"\bAIza[0-9A-Za-z_-]{35}\b",
        r"\bya29\.[0-9A-Za-z_-]{20,}",
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("built-in secret regex"))
    .collect()
});

static CREDIT_CARD_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"([0-9]{4}(?:[\s-]?[0-9]{4}){3})(?:([\s-]?)[0-9]{1,3})?").expect("bank card regex")
});

static ID_CARD_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[1-9]\d{5}(?:18|19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx]")
        .expect("id card regex")
});

static PHONE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"1[3-9]\d{9}").expect("phone regex"));

static EMAIL_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").expect("email regex")
});

static KEY_VALUE_SECRET_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r#"(?i)(?:password|密码|pwd|passwd)["']?[\s:：=]+["']?[^\s"',;}\]]+"#,
        r#"(?i)(?:[A-Z0-9_]*(?:api[_-]?key|secret(?:[_-]?(?:access[_-]?)?key)?|access[_-]?token|auth[_-]?token)|token)["']?[\s:：=]+["']?[^\s"',;}\]]+"#,
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("key-value secret regex"))
    .collect()
});

/// Redacts credentials, tokens, private keys, ID numbers, bank cards, phones, emails,
/// and optionally lines matching any custom case-insensitive `redact_terms`.
pub fn redact_sensitive_text(text: &str, redact_terms: &[String]) -> String {
    let line_filtered = if redact_terms.is_empty() {
        text.to_string()
    } else {
        let lower_terms: Vec<String> = redact_terms
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        text.lines()
            .map(|line| {
                let lower = line.to_ascii_lowercase();
                if lower_terms.iter().any(|term| lower.contains(term)) {
                    "[redacted]"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let mut filtered = line_filtered;
    for pattern in DIRECT_SECRET_PATTERNS.iter() {
        filtered = pattern.replace_all(&filtered, "[redacted]").to_string();
    }
    filtered = replace_with_non_digit_boundary(&filtered, &ID_CARD_PATTERN, "[redacted]");
    filtered = replace_bank_cards(&filtered, "[redacted]");
    filtered = replace_with_non_digit_boundary(&filtered, &PHONE_PATTERN, "[redacted]");
    filtered = replace_emails_cjk_safe(&filtered, "[redacted]");
    for pattern in KEY_VALUE_SECRET_PATTERNS.iter() {
        filtered = pattern.replace_all(&filtered, "[redacted]").to_string();
    }
    filtered
}

fn skip_digit_or_hyphen_token(text: &str, start: usize) -> usize {
    let mut idx = start;
    while let Some(ch) = text[idx..].chars().next() {
        if ch.is_ascii_digit() || ch == '-' {
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    if idx == start {
        start + text[start..].chars().next().map_or(0, char::len_utf8)
    } else {
        idx
    }
}

fn replace_bank_cards(text: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_end = 0;
    let mut cursor = 0;
    while let Some(caps) = CREDIT_CARD_PATTERN.captures_at(text, cursor) {
        let matched = caps.get(0).expect("full match");
        cursor = matched.end();
        if text[..matched.start()].ends_with(|c: char| c.is_ascii_digit()) {
            cursor = skip_digit_or_hyphen_token(text, matched.start());
            continue;
        }
        if text[cursor..].starts_with(|c: char| c.is_ascii_digit()) {
            if !caps
                .get(2)
                .is_some_and(|sep| sep.as_str().starts_with(char::is_whitespace))
            {
                cursor = skip_digit_or_hyphen_token(text, matched.start());
                continue;
            }
            cursor = caps.get(1).expect("16-digit body").end();
        }
        out.push_str(&text[last_end..matched.start()]);
        out.push_str(replacement);
        last_end = cursor;
    }
    out.push_str(&text[last_end..]);
    out
}

fn replace_with_non_digit_boundary(text: &str, re: &Regex, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_end = 0;
    for m in re.find_iter(text) {
        let prev_is_digit = text[..m.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_digit());
        let next_is_digit = text[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());
        if prev_is_digit || next_is_digit {
            continue;
        }
        out.push_str(&text[last_end..m.start()]);
        out.push_str(replacement);
        last_end = m.end();
    }
    out.push_str(&text[last_end..]);
    out
}

fn replace_emails_cjk_safe(text: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_end = 0;
    for m in EMAIL_PATTERN.find_iter(text) {
        let prev_is_email = text[..m.start()]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-'));
        let next_is_domain = text[m.end()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '-');
        if prev_is_email || next_is_domain {
            continue;
        }
        out.push_str(&text[last_end..m.start()]);
        out.push_str(replacement);
        last_end = m.end();
    }
    out.push_str(&text[last_end..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_reverse_match_short_app_names() {
        let filters = CaptureFilters {
            app_rules: vec![PrivacyRule {
                pattern: "Google Chrome".to_string(),
                mode: PrivacyMode::Skip,
            }],
            ..CaptureFilters::default()
        };
        let short_app = ActivityApp {
            id: "dev.go".to_string(),
            name: "Go".to_string(),
            title: Some("Go".to_string()),
            pid: Some(10),
        };
        let res = apply_capture_filters(&filters, short_app, Some("main.go".into()), None, false);
        assert_eq!(res.mode, PrivacyMode::Record);

        let chrome = ActivityApp {
            id: "com.google.Chrome".to_string(),
            name: "Google Chrome".to_string(),
            title: Some("Chrome".to_string()),
            pid: Some(20),
        };
        let res2 = apply_capture_filters(
            &filters,
            chrome,
            Some("Docs".into()),
            Some(BrowserContext {
                family: "chromium".into(),
                name: "Google Chrome".into(),
                page_title: Some("Docs".into()),
                url: Some("https://example.com".into()),
                domain: Some("example.com".into()),
                source: "test".into(),
                confidence: 1.0,
            }),
            true,
        );
        assert_eq!(res2.mode, PrivacyMode::Skip);
    }

    #[test]
    fn skips_incognito_windows_and_falls_back_on_unknown_url() {
        let filters = CaptureFilters {
            domain_rules: vec![PrivacyRule {
                pattern: "bank.example".to_string(),
                mode: PrivacyMode::Skip,
            }],
            ..CaptureFilters::default()
        };
        let chrome = ActivityApp {
            id: "com.google.Chrome".into(),
            name: "Google Chrome".into(),
            title: None,
            pid: Some(1),
        };
        let incognito = apply_capture_filters(
            &filters,
            chrome.clone(),
            Some("Search - Google Chrome (Incognito)".into()),
            None,
            true,
        );
        assert_eq!(incognito.mode, PrivacyMode::Skip);

        let unknown_url = apply_capture_filters(
            &filters,
            chrome,
            Some("Settings".into()),
            None,
            true,
        );
        assert_eq!(unknown_url.mode, PrivacyMode::Anonymize);
    }

    #[test]
    fn normalizes_domains_with_userinfo_and_ports() {
        assert_eq!(
            normalize_domain_rule("user:pass@sub.Example.com:8443/path"),
            Some("sub.example.com".to_string())
        );
        assert_eq!(
            normalize_domain_rule("https://docs.github.com/en/actions"),
            Some("docs.github.com".to_string())
        );
    }

    #[test]
    fn redacts_secrets_and_pii() {
        let text = "safe\nCustom Secret line\nkey=sk-proj-abcdefghijklmnopqrstuvwx1234\nAuthorization: Bearer abcdefghijklmnopqrstuvwxyz123456\n手机13812345678 邮箱foo@bar.com";
        let redacted = redact_sensitive_text(text, &["custom secret".into()]);
        assert!(!redacted.contains("Custom Secret"));
        assert!(!redacted.contains("sk-proj-"));
        assert!(!redacted.contains("abcdefghijklmnopqrstuvwxyz"));
        assert!(!redacted.contains("13812345678"));
        assert!(!redacted.contains("foo@bar.com"));
        assert!(redacted.starts_with("safe\n"));
    }

    #[test]
    fn drops_empty_app_rules_like_dot_exe() {
        let mut filters = CaptureFilters {
            app_rules: vec![PrivacyRule {
                pattern: ".exe".into(),
                mode: PrivacyMode::Skip,
            }],
            ..CaptureFilters::default()
        };
        filters.normalize();
        assert!(filters.app_rules.is_empty());
    }
}
