//! Query-time project attribution engine (ported from Work-Review).
//! Privacy rules always execute prior to project resolution.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail, ensure};
use eyes_on_me_shared::{
    ActivityEvent, ProjectDefinition, ProjectRule, ProjectRuleField, ProjectRuleOp,
    ProjectUsageBucket,
};
use regex::{Regex, RegexBuilder};
use uuid::Uuid;

use crate::privacy::{domain_matches, normalize_display_app_name, normalize_domain_rule};

pub const UNASSIGNED_PROJECT_KEY: &str = "__unassigned__";
pub const UNASSIGNED_PROJECT_NAME: &str = "未归属";
pub const UNASSIGNED_PROJECT_COLOR: &str = "#94A3B8";
pub const MAX_PROJECT_COUNT: usize = 128;
pub const MAX_RULES_PER_PROJECT: usize = 64;
const PROJECT_REGEX_SIZE_LIMIT: usize = 256 * 1024;
const PROJECT_REGEX_DFA_SIZE_LIMIT: usize = 256 * 1024;

pub fn compile_project_regex(pattern: &str) -> Result<Regex> {
    let trimmed = pattern.trim();
    ensure!(!trimmed.is_empty(), "project regex pattern cannot be empty");
    ensure!(
        trimmed.chars().count() <= 256,
        "project regex pattern is too long (max 256 chars)"
    );
    RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .size_limit(PROJECT_REGEX_SIZE_LIMIT)
        .dfa_size_limit(PROJECT_REGEX_DFA_SIZE_LIMIT)
        .build()
        .map_err(|err| anyhow::anyhow!("invalid project regex: {err}"))
}

pub fn validate_project_rule(rule: &ProjectRule) -> Result<()> {
    let trimmed = rule.value.trim();
    ensure!(!trimmed.is_empty(), "project rule value cannot be empty");
    ensure!(
        trimmed.chars().count() <= 512,
        "project rule value is too long (max 512 chars)"
    );
    if rule.op == ProjectRuleOp::Regex {
        compile_project_regex(trimmed)?;
    }
    Ok(())
}

pub fn slugify_project_key(raw: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if matches!(ch, '-' | '_' | ' ' | '/' | '.') && !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() || slug == UNASSIGNED_PROJECT_KEY {
        format!(
            "project-{}",
            &Uuid::new_v4().simple().to_string()[..8].to_lowercase()
        )
    } else {
        slug.chars().take(48).collect()
    }
}

pub fn normalize_project_color(color: &str) -> String {
    let trimmed = color.trim();
    let valid = (trimmed.len() == 4 || trimmed.len() == 7)
        && trimmed.starts_with('#')
        && trimmed[1..].chars().all(|c| c.is_ascii_hexdigit());
    if valid {
        trimmed.to_uppercase()
    } else {
        "#3B82F6".to_string()
    }
}

fn sanitize_raw_key(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(48)
        .collect::<String>()
        .to_lowercase()
}

pub fn validate_and_normalize_projects(projects: &mut [ProjectDefinition]) -> Result<()> {
    ensure!(
        projects.len() <= MAX_PROJECT_COUNT,
        "too many projects (max {MAX_PROJECT_COUNT})"
    );
    let mut seen_keys = HashSet::new();
    for project in projects.iter_mut() {
        project.name = project.name.trim().to_string();
        ensure!(!project.name.is_empty(), "project name is required");
        ensure!(
            project.name.chars().count() <= 64,
            "project name is too long (max 64 chars)"
        );
        let sanitized = sanitize_raw_key(&project.key);
        if sanitized == UNASSIGNED_PROJECT_KEY {
            bail!("project key cannot use reserved name");
        }
        project.key = if sanitized.is_empty() {
            slugify_project_key(&project.name)
        } else {
            sanitized
        };
        ensure!(
            seen_keys.insert(project.key.clone()),
            "duplicate project key: {}",
            project.key
        );
        project.color = normalize_project_color(&project.color);
        ensure!(
            project.rules.len() <= MAX_RULES_PER_PROJECT,
            "too many rules in project {} (max {MAX_RULES_PER_PROJECT})",
            project.name
        );
        for rule in &mut project.rules {
            rule.value = rule.value.trim().to_string();
            validate_project_rule(rule)?;
        }
    }
    Ok(())
}

enum CompiledOp {
    Equals(String),
    Contains(String),
    Regex(Regex),
}

struct CompiledRule {
    field: ProjectRuleField,
    op: CompiledOp,
}

struct CompiledProject {
    definition: ProjectDefinition,
    rules: Vec<CompiledRule>,
}

#[derive(Default)]
pub struct ProjectResolver {
    projects: Vec<CompiledProject>,
}

impl ProjectResolver {
    pub fn from_projects(projects: &[ProjectDefinition]) -> Self {
        let mut compiled = Vec::new();
        for project in projects {
            if project.archived || project.rules.is_empty() {
                continue;
            }
            let mut rules = Vec::with_capacity(project.rules.len());
            for rule in &project.rules {
                let value = rule.value.trim();
                if value.is_empty() {
                    continue;
                }
                let op = match rule.op {
                    ProjectRuleOp::Equals => CompiledOp::Equals(value.to_lowercase()),
                    ProjectRuleOp::Contains => CompiledOp::Contains(value.to_lowercase()),
                    ProjectRuleOp::Regex => match compile_project_regex(value) {
                        Ok(re) => CompiledOp::Regex(re),
                        Err(_) => continue,
                    },
                };
                rules.push(CompiledRule {
                    field: rule.field,
                    op,
                });
            }
            if !rules.is_empty() {
                compiled.push(CompiledProject {
                    definition: project.clone(),
                    rules,
                });
            }
        }
        Self { projects: compiled }
    }

    pub fn is_empty(&self) -> bool {
        self.projects.is_empty()
    }

    pub fn resolve(&self, activity: &ActivityEvent) -> Option<&ProjectDefinition> {
        if self.projects.is_empty() {
            return None;
        }
        let normalized_app = normalize_display_app_name(&activity.app.name);
        let raw_app = activity.app.name.trim();
        let window_title = activity.window_title.as_deref().unwrap_or("");
        let browser = activity.browser.as_ref();
        let domain = browser
            .and_then(|b| b.domain.as_deref().or(b.url.as_deref()))
            .and_then(normalize_domain_rule);
        let url_value = browser.and_then(|b| b.url.as_deref()).unwrap_or("");
        let exe_raw = activity.app.id.trim();
        let exe_posix = exe_raw.replace('\\', "/");

        self.projects
            .iter()
            .find(|project| {
                project.rules.iter().any(|rule| {
                    rule_matches(
                        rule,
                        raw_app,
                        &normalized_app,
                        window_title,
                        domain.as_deref(),
                        url_value,
                        exe_raw,
                        &exe_posix,
                    )
                })
            })
            .map(|project| &project.definition)
    }

    /// Aggregates durations (in milliseconds) per project across `(activity, tracked_ms)` pairs.
    pub fn aggregate(
        &self,
        entries: &[(&ActivityEvent, u64)],
        include_unassigned: bool,
    ) -> Vec<ProjectUsageBucket> {
        if self.projects.is_empty() {
            return Vec::new();
        }
        let mut buckets: HashMap<String, ProjectUsageBucket> = HashMap::new();
        for &(activity, tracked_ms) in entries {
            if tracked_ms == 0 {
                continue;
            }
            if let Some(project) = self.resolve(activity) {
                let entry = buckets
                    .entry(project.key.clone())
                    .or_insert_with(|| ProjectUsageBucket {
                        key: project.key.clone(),
                        name: project.name.clone(),
                        color: project.color.clone(),
                        total_tracked_ms: 0,
                        activity_count: 0,
                    });
                entry.total_tracked_ms = entry.total_tracked_ms.saturating_add(tracked_ms);
                entry.activity_count += 1;
            } else if include_unassigned {
                let entry = buckets
                    .entry(UNASSIGNED_PROJECT_KEY.to_string())
                    .or_insert_with(|| ProjectUsageBucket {
                        key: UNASSIGNED_PROJECT_KEY.to_string(),
                        name: UNASSIGNED_PROJECT_NAME.to_string(),
                        color: UNASSIGNED_PROJECT_COLOR.to_string(),
                        total_tracked_ms: 0,
                        activity_count: 0,
                    });
                entry.total_tracked_ms = entry.total_tracked_ms.saturating_add(tracked_ms);
                entry.activity_count += 1;
            }
        }
        let mut list: Vec<ProjectUsageBucket> = buckets.into_values().collect();
        list.sort_by_key(|item| {
            (
                item.key == UNASSIGNED_PROJECT_KEY,
                Reverse(item.total_tracked_ms),
                item.name.clone(),
            )
        });
        list
    }
}

#[allow(clippy::too_many_arguments)]
fn rule_matches(
    rule: &CompiledRule,
    raw_app: &str,
    normalized_app: &str,
    window_title: &str,
    domain: Option<&str>,
    url_value: &str,
    exe_raw: &str,
    exe_posix: &str,
) -> bool {
    match rule.field {
        ProjectRuleField::App => {
            op_matches_text(&rule.op, normalized_app) || op_matches_text(&rule.op, raw_app)
        }
        ProjectRuleField::Title => op_matches_text(&rule.op, window_title),
        ProjectRuleField::Domain => {
            let Some(domain) = domain else {
                return false;
            };
            match &rule.op {
                CompiledOp::Equals(target) => {
                    let pattern = normalize_domain_rule(target).unwrap_or_else(|| target.clone());
                    !pattern.is_empty() && domain_matches(domain, &pattern)
                }
                CompiledOp::Contains(target) => domain.to_lowercase().contains(target),
                CompiledOp::Regex(re) => re.is_match(domain),
            }
        }
        ProjectRuleField::UrlPath => !url_value.is_empty() && op_matches_text(&rule.op, url_value),
        ProjectRuleField::ExecutablePath => {
            if exe_raw.is_empty() {
                return false;
            }
            match &rule.op {
                CompiledOp::Equals(target) => {
                    let norm_target = target.replace('\\', "/");
                    exe_raw.eq_ignore_ascii_case(target)
                        || exe_posix.eq_ignore_ascii_case(&norm_target)
                }
                CompiledOp::Contains(target) => {
                    let norm_target = target.replace('\\', "/");
                    exe_raw.to_lowercase().contains(target)
                        || exe_posix.to_lowercase().contains(&norm_target)
                }
                CompiledOp::Regex(re) => re.is_match(exe_raw) || re.is_match(exe_posix),
            }
        }
    }
}

fn op_matches_text(op: &CompiledOp, text: &str) -> bool {
    match op {
        CompiledOp::Equals(target) => text.trim().to_lowercase() == *target,
        CompiledOp::Contains(target) => text.to_lowercase().contains(target),
        CompiledOp::Regex(re) => re.is_match(text),
    }
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{ActivityApp, ActivityKind, BrowserContext, Platform, PresenceState};
    use time::OffsetDateTime;

    use super::*;

    fn sample(app: &str, title: &str, url: Option<&str>) -> ActivityEvent {
        ActivityEvent {
            event_id: "p1".into(),
            ts: OffsetDateTime::now_utc(),
            device_id: "d1".into(),
            agent_name: "agent".into(),
            platform: Platform::Macos,
            kind: ActivityKind::ForegroundChanged,
            app: ActivityApp {
                id: app.into(),
                name: app.into(),
                title: Some(title.into()),
                pid: None,
            },
            window_title: Some(title.into()),
            browser: url.map(|u| BrowserContext {
                family: "chromium".into(),
                name: "Chrome".into(),
                page_title: Some(title.into()),
                url: Some(u.into()),
                domain: normalize_domain_rule(u),
                source: "test".into(),
                confidence: 1.0,
            }),
            presence: PresenceState::Active,
            source: "test".into(),
        }
    }

    #[test]
    fn resolves_and_aggregates_projects() {
        let projects = vec![ProjectDefinition {
            key: "eyes".into(),
            name: "Eyes on Me".into(),
            color: "#17795E".into(),
            archived: false,
            rules: vec![
                ProjectRule {
                    field: ProjectRuleField::Title,
                    op: ProjectRuleOp::Contains,
                    value: "Eyes_on_me".into(),
                },
                ProjectRule {
                    field: ProjectRuleField::UrlPath,
                    op: ProjectRuleOp::Regex,
                    value: r"github\.com/.+/Eyes_on_me".into(),
                },
            ],
        }];
        let resolver = ProjectResolver::from_projects(&projects);
        let a = sample("Cursor", "lib.rs - Eyes_on_me", None);
        let b = sample("Chrome", "PR", Some("https://github.com/u/Eyes_on_me/pull/1"));
        let c = sample("Finder", "Downloads", None);

        let usage = resolver.aggregate(&[(&a, 60_000), (&b, 30_000), (&c, 15_000)], true);
        assert_eq!(usage.len(), 2);
        assert_eq!(usage[0].key, "eyes");
        assert_eq!(usage[0].total_tracked_ms, 90_000);
        assert_eq!(usage[1].key, UNASSIGNED_PROJECT_KEY);
        assert_eq!(usage[1].total_tracked_ms, 15_000);
    }
}
