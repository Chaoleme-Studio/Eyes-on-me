use eyes_on_me_shared::{ActivityEvent, CategoryRule, CategoryTarget};

use crate::knowledge::{builtin_app_category, builtin_domain_category};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryMatch {
    pub key: String,
    pub label: String,
    pub color: String,
}

pub fn built_in_category_meta(key: &str) -> (&'static str, &'static str) {
    match key {
        "development" => ("开发工具", "#17795e"),
        "browser" => ("网页浏览", "#3d6f91"),
        "communication" => ("沟通协作", "#d3604c"),
        "productivity" => ("文档效率", "#b8871b"),
        "creative" => ("设计创作", "#7866a9"),
        "media" => ("影音娱乐", "#a05b7a"),
        "system" => ("系统工具", "#6d7470"),
        _ => ("其他", "#9aa19d"),
    }
}

/// Classifies an activity using priority order:
/// 1. User custom `CategoryRule`s (caller should pass sorted by descending priority)
/// 2. Built-in domain knowledge base (longest suffix match)
/// 3. Browser fallback (`browser`)
/// 4. Hardcoded app category patterns
/// 5. Built-in app knowledge base (word-boundary match)
/// 6. Fallback (`other`)
pub fn classify_activity(activity: &ActivityEvent, rules: &[CategoryRule]) -> CategoryMatch {
    let mut sorted_refs: Vec<&CategoryRule> = rules.iter().collect();
    sorted_refs.sort_by(|a, b| b.priority.cmp(&a.priority));

    for rule in sorted_refs {
        let candidate = match rule.target {
            CategoryTarget::App => format!("{} {}", activity.app.name, activity.app.id),
            CategoryTarget::Domain => activity
                .browser
                .as_ref()
                .and_then(|browser| browser.domain.as_deref())
                .or_else(|| {
                    activity
                        .browser
                        .as_ref()
                        .and_then(|browser| browser.url.as_deref())
                })
                .unwrap_or_default()
                .to_string(),
        };
        if pattern_matches(&candidate, &rule.pattern) {
            return CategoryMatch {
                key: rule.id.clone(),
                label: rule.name.clone(),
                color: rule.color.clone(),
            };
        }
    }

    if let Some(browser) = activity.browser.as_ref() {
        let target = browser.domain.as_deref().or(browser.url.as_deref());
        if let Some(target) = target
            && let Some((key, _semantic)) = builtin_domain_category(target)
        {
            let (label, color) = built_in_category_meta(key);
            return CategoryMatch {
                key: key.to_string(),
                label: label.to_string(),
                color: color.to_string(),
            };
        }
        let (label, color) = built_in_category_meta("browser");
        return CategoryMatch {
            key: "browser".to_string(),
            label: label.to_string(),
            color: color.to_string(),
        };
    }

    let key = built_in_app_category(activity);
    let (label, color) = built_in_category_meta(key);
    CategoryMatch {
        key: key.to_string(),
        label: label.to_string(),
        color: color.to_string(),
    }
}

pub fn pattern_matches(candidate: &str, pattern: &str) -> bool {
    let candidate = candidate.to_ascii_lowercase();
    let pattern = pattern.trim().to_ascii_lowercase();
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('*') {
        return candidate.contains(&pattern);
    }
    let mut remaining = candidate.as_str();
    for token in pattern.split('*').filter(|token| !token.is_empty()) {
        let Some(index) = remaining.find(token) else {
            return false;
        };
        remaining = &remaining[index + token.len()..];
    }
    true
}

fn built_in_app_category(activity: &ActivityEvent) -> &'static str {
    let identity = format!("{} {}", activity.app.name, activity.app.id).to_ascii_lowercase();
    let contains_any = |candidates: &[&str]| candidates.iter().any(|item| identity.contains(item));
    if contains_any(&[
        "terminal",
        "iterm",
        "warp",
        "wezterm",
        "alacritty",
        "kitty",
        "powershell",
        "cmd.exe",
        "code",
        "cursor",
        "xcode",
        "intellij",
        "idea",
        "pycharm",
        "webstorm",
        "goland",
        "clion",
        "rider",
        "zed",
        "vim",
        "nvim",
        "emacs",
        "docker",
        "postman",
        "tableplus",
        "navicat",
    ]) {
        return "development";
    }
    if contains_any(&[
        "slack", "teams", "discord", "zoom", "wechat", "wecom", "lark", "feishu", "ding", "mail",
        "outlook", "telegram",
    ]) {
        return "communication";
    }
    if contains_any(&[
        "figma",
        "sketch",
        "photoshop",
        "illustrator",
        "affinity",
        "blender",
        "cinema 4d",
        "premiere",
        "davinci",
        "final cut",
    ]) {
        return "creative";
    }
    if contains_any(&[
        "notion",
        "obsidian",
        "word",
        "excel",
        "powerpoint",
        "pages",
        "numbers",
        "keynote",
        "preview",
        "acrobat",
    ]) {
        return "productivity";
    }
    if let Some(key) = builtin_app_category(&identity) {
        return key;
    }
    "other"
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{
        ActivityApp, ActivityEvent, ActivityKind, BrowserContext, Platform, PresenceState,
    };
    use time::OffsetDateTime;

    use super::*;

    fn event(app: &str, domain: Option<&str>) -> ActivityEvent {
        ActivityEvent {
            event_id: "e1".into(),
            ts: OffsetDateTime::now_utc(),
            device_id: "d1".into(),
            agent_name: "agent".into(),
            platform: Platform::Macos,
            kind: ActivityKind::ForegroundChanged,
            app: ActivityApp {
                id: app.into(),
                name: app.into(),
                title: None,
                pid: None,
            },
            window_title: None,
            browser: domain.map(|d| BrowserContext {
                family: "chromium".into(),
                name: "Chrome".into(),
                page_title: None,
                url: Some(format!("https://{d}")),
                domain: Some(d.into()),
                source: "test".into(),
                confidence: 1.0,
            }),
            presence: PresenceState::Active,
            source: "test".into(),
        }
    }

    #[test]
    fn wildcard_rules_match_in_order() {
        assert!(pattern_matches("com.apple.Safari", "*safari"));
        assert!(pattern_matches("github.com", "git*com"));
        assert!(!pattern_matches("example.com", "git*com"));
    }

    #[test]
    fn classifies_domains_via_builtin_knowledge_and_custom_rules_win() {
        let gh = event("Google Chrome", Some("github.com"));
        assert_eq!(classify_activity(&gh, &[]).key, "development");

        let custom = vec![CategoryRule {
            id: "my-gh".into(),
            name: "代码审阅".into(),
            color: "#112233".into(),
            target: CategoryTarget::Domain,
            pattern: "*github.com".into(),
            priority: 100,
        }];
        let matched = classify_activity(&gh, &custom);
        assert_eq!(matched.key, "my-gh");
        assert_eq!(matched.color, "#112233");

        let obsidian = event("Obsidian", None);
        assert_eq!(classify_activity(&obsidian, &[]).key, "productivity");
        assert_eq!(classify_activity(&obsidian, &[]).color, "#b8871b");
    }
}
