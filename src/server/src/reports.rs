use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, bail, ensure};
use eyes_on_me_core::{
    duration::compute_active_segments,
    focus::compute_focus_metrics,
    git_commits::{collect_git_commits_for_date, format_git_commits_markdown},
    project::ProjectResolver,
};
use eyes_on_me_shared::{
    ActivityEvent, DailyReport, FocusMetrics, PeriodComparisonDelta, PeriodReview, PresenceState,
    ProjectUsageBucket, ReportPreferences, ReviewGranularity, ReviewSettings, ScreenshotRecord,
    WeeklyEffortBucket,
};
use serde::Deserialize;
use time::{
    Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset, format_description,
};

use crate::app_state::AppState;

const BLOCK_START_MARKER: &str = "<!-- eyes-on-me:start -->";
const BLOCK_END_MARKER: &str = "<!-- eyes-on-me:end -->";

pub async fn generate(state: &AppState, date: &str, use_ai: bool) -> anyhow::Result<DailyReport> {
    let (start, end) = date_bounds(date)?;
    let activities = crate::db::load_activities_between(&state.pool(), start, end).await?;
    let screenshots = crate::db::load_screenshots_between(&state.pool(), start, end).await?;
    let settings = crate::governance::effective_settings(&state.pool()).await?;
    let preferences = &settings.report_preferences;
    let deterministic =
        deterministic_markdown(date, &activities, &screenshots, &settings, state.ocr_redact_terms());
    let now = OffsetDateTime::now_utc();

    let mut report = DailyReport {
        date: date.to_string(),
        content: deterministic.clone(),
        generation_mode: "deterministic".to_string(),
        model_name: None,
        fallback_reason: None,
        created_at: now,
        updated_at: now,
    };

    if use_ai {
        match polish_with_ai(state, &deterministic).await {
            Ok((content, model)) => {
                report.content = apply_markdown_preferences(date, &content, preferences);
                report.generation_mode = "ai_polished".to_string();
                report.model_name = Some(model);
            }
            Err(err) => report.fallback_reason = Some(err.to_string()),
        }
    }

    if let Some(existing) = crate::db::load_daily_report(&state.pool(), date).await? {
        report.created_at = existing.created_at;
    }
    crate::db::save_daily_report(&state.pool(), &report).await?;
    let _ = crate::db::mark_memory_date_dirty(&state.pool(), date).await;
    maybe_auto_export(&report, preferences).await?;
    Ok(report)
}

pub async fn save_manual(
    state: &AppState,
    date: &str,
    content: String,
) -> anyhow::Result<DailyReport> {
    date_bounds(date)?;
    if content.trim().is_empty() {
        bail!("report content cannot be empty");
    }
    let now = OffsetDateTime::now_utc();
    let existing = crate::db::load_daily_report(&state.pool(), date).await?;
    let report = DailyReport {
        date: date.to_string(),
        content,
        generation_mode: "manual".to_string(),
        model_name: None,
        fallback_reason: None,
        created_at: existing.map(|item| item.created_at).unwrap_or(now),
        updated_at: now,
    };
    crate::db::save_daily_report(&state.pool(), &report).await?;
    let _ = crate::db::mark_memory_date_dirty(&state.pool(), date).await;
    let preferences = crate::governance::effective_settings(&state.pool())
        .await?
        .report_preferences;
    maybe_auto_export(&report, &preferences).await?;
    Ok(report)
}

pub fn date_bounds(date: &str) -> anyhow::Result<(OffsetDateTime, OffsetDateTime)> {
    let format = format_description::parse("[year]-[month]-[day]")?;
    let date = Date::parse(date, &format).context("date must use YYYY-MM-DD")?;
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let start = PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_offset(offset);
    Ok((
        start.to_offset(UtcOffset::UTC),
        (start + Duration::days(1)).to_offset(UtcOffset::UTC),
    ))
}

fn deterministic_markdown(
    date: &str,
    activities: &[ActivityEvent],
    screenshots: &[ScreenshotRecord],
    settings: &ReviewSettings,
    redact_terms: &[String],
) -> String {
    let (_, date_end) = date_bounds(date).unwrap_or_else(|_| {
        let now = OffsetDateTime::now_utc();
        (now - Duration::days(1), now)
    });
    let effective_end = OffsetDateTime::now_utc().min(date_end);
    // Uses multi-device-safe segmentation (fixes bug where interleaved devices truncated each other).
    let active_segments = compute_active_segments(activities, None, effective_end);

    let mut app_ms: HashMap<String, u64> = HashMap::new();
    let mut domain_ms: HashMap<String, u64> = HashMap::new();
    let mut tracked_ms = 0_u64;
    let mut pairs = Vec::with_capacity(active_segments.len());

    for (activity, _, _, duration) in active_segments {
        tracked_ms = tracked_ms.saturating_add(duration);
        *app_ms.entry(activity.app.name.clone()).or_default() += duration;
        if let Some(domain) = activity
            .browser
            .as_ref()
            .and_then(|value| value.domain.clone())
        {
            *domain_ms.entry(domain).or_default() += duration;
        }
        pairs.push((activity, duration));
    }

    let focus = compute_focus_metrics(activities, None, effective_end, &settings.category_rules);
    let projects =
        ProjectResolver::from_projects(&settings.project_rules).aggregate(&pairs, false);
    let git_summaries = collect_git_commits_for_date(
        &settings.git_repos,
        date,
        settings.git_author.as_deref(),
        redact_terms,
    );
    let git_md = format_git_commits_markdown(&git_summaries);

    let active_events = activities
        .iter()
        .filter(|item| item.presence == PresenceState::Active)
        .count();

    let top_apps = ranked_lines(app_ms, tracked_ms, 8);
    let top_domains = ranked_lines(domain_ms, tracked_ms, 6);
    let project_lines: Vec<String> = projects
        .iter()
        .take(8)
        .map(|p| {
            format!(
                "- {}：{}（{} 条事件）",
                p.name,
                format_duration(p.total_tracked_ms),
                p.activity_count
            )
        })
        .collect();
    let ocr_notes = screenshots
        .iter()
        .filter_map(|item| item.ocr_text.as_deref())
        .map(collapse_text)
        .filter(|item| !item.is_empty())
        .take(8)
        .map(|item| format!("- {}", truncate_chars(&item, 180)))
        .collect::<Vec<_>>();

    let mut overview_lines = format!(
        "## 概览\n\n- 可归属活动时长：{}\n- 活动事件：{active_events}\n- 专注度评分：{}/100（最长连续专注 {}，深度专注 {} 段，上下文切换 {} 次）\n- 截图：{} 张，其中 {} 张已有 OCR",
        format_duration(tracked_ms),
        focus.focus_score,
        format_duration(focus.longest_focus_ms),
        focus.deep_focus_sessions,
        focus.context_switches,
        screenshots.len(),
        screenshots
            .iter()
            .filter(|item| item.ocr_text.is_some())
            .count(),
    );
    if !project_lines.is_empty() {
        overview_lines.push_str("\n\n### 项目投入\n\n");
        overview_lines.push_str(&project_lines.join("\n"));
    }
    if !git_md.is_empty() {
        overview_lines.push_str("\n\n");
        overview_lines.push_str(git_md.trim());
    }

    let blocks = HashMap::from([
        ("overview".to_string(), overview_lines),
        (
            "applications".to_string(),
            format!("## 应用使用\n\n{}", list_or_empty(top_apps)),
        ),
        (
            "websites".to_string(),
            format!("## 浏览站点\n\n{}", list_or_empty(top_domains)),
        ),
        (
            "screenshots".to_string(),
            format!("## 截图线索\n\n{}", list_or_empty(ocr_notes)),
        ),
    ]);
    let body = render_report_blocks(date, blocks, &settings.report_preferences);
    if settings.report_preferences.frontmatter_enabled {
        let total_commits: usize = git_summaries.iter().map(|r| r.commits.len()).sum();
        format!(
            "---\ndate: {date}\ntracked_minutes: {}\nfocus_score: {}\ngit_commits: {total_commits}\n---\n\n{body}",
            tracked_ms / 60_000,
            focus.focus_score,
        )
    } else {
        body
    }
}

pub async fn generate_period_review(
    state: &AppState,
    granularity: ReviewGranularity,
    period_key: &str,
    force: bool,
) -> anyhow::Result<PeriodReview> {
    let (start_date, end_date, prev_start, prev_end, title) =
        parse_period_bounds(granularity, period_key)?;
    let cache_key = format!(
        "{}:{period_key}",
        match granularity {
            ReviewGranularity::Week => "week",
            ReviewGranularity::Month => "month",
        }
    );
    if !force
        && let Some(cached) = crate::db::load_period_review_cache(&state.pool(), &cache_key).await?
        && let Ok(review) = serde_json::from_str::<PeriodReview>(&cached)
    {
        return Ok(review);
    }

    let settings = crate::governance::effective_settings(&state.pool()).await?;
    let (start_ts, _) = date_bounds(&start_date.to_string())?;
    let (_, end_ts) = date_bounds(&end_date.to_string())?;
    let effective_end = end_ts.min(OffsetDateTime::now_utc());
    let activities = crate::db::load_activities_between(&state.pool(), start_ts, end_ts).await?;
    let segments = compute_active_segments(&activities, Some(start_ts), effective_end);

    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let mut total_tracked_ms = 0_u64;
    let mut active_days_set = BTreeSet::new();
    let mut pairs = Vec::with_capacity(segments.len());
    let mut by_week: HashMap<String, (Date, Date, u64, BTreeSet<Date>)> = HashMap::new();
    let mut app_ms: HashMap<String, u64> = HashMap::new();

    for (ev, seg_start, _, ms) in segments {
        let local_date = seg_start.to_offset(offset).date();
        total_tracked_ms = total_tracked_ms.saturating_add(ms);
        active_days_set.insert(local_date);
        *app_ms.entry(ev.app.name.clone()).or_default() += ms;
        pairs.push((ev, ms));

        let (iso_year, iso_week, _) = local_date.to_iso_week_date();
        let wkey = format!("{iso_year}-W{iso_week:02}");
        let entry = by_week
            .entry(wkey)
            .or_insert_with(|| (local_date, local_date, 0, BTreeSet::new()));
        if local_date < entry.0 {
            entry.0 = local_date;
        }
        if local_date > entry.1 {
            entry.1 = local_date;
        }
        entry.2 = entry.2.saturating_add(ms);
        entry.3.insert(local_date);
    }

    let mut weekly_buckets: Vec<WeeklyEffortBucket> = by_week
        .into_iter()
        .map(|(week_key, (d_from, d_to, ms, days))| WeeklyEffortBucket {
            week_key,
            date_from: d_from.to_string(),
            date_to: d_to.to_string(),
            total_tracked_ms: ms,
            active_days: days.len(),
        })
        .collect();
    weekly_buckets.sort_by(|a, b| a.week_key.cmp(&b.week_key));

    let focus_metrics: FocusMetrics =
        compute_focus_metrics(&activities, Some(start_ts), effective_end, &settings.category_rules);
    let project_usage: Vec<ProjectUsageBucket> =
        ProjectResolver::from_projects(&settings.project_rules).aggregate(&pairs, true);

    let (p_start_ts, _) = date_bounds(&prev_start.to_string())?;
    let (_, p_end_ts) = date_bounds(&prev_end.to_string())?;
    let prev_activities =
        crate::db::load_activities_between(&state.pool(), p_start_ts, p_end_ts).await?;
    let prev_segments = compute_active_segments(&prev_activities, Some(p_start_ts), p_end_ts);
    let prev_total: u64 = prev_segments.iter().map(|(_, _, _, ms)| *ms).sum();
    let prev_days: BTreeSet<Date> = prev_segments
        .iter()
        .map(|(_, s, _, _)| s.to_offset(offset).date())
        .collect();
    let comparison = if prev_total > 0 {
        let delta = total_tracked_ms as i64 - prev_total as i64;
        Some(PeriodComparisonDelta {
            prev_total_tracked_ms: prev_total,
            duration_delta_ms: delta,
            duration_delta_pct: Some(delta as f64 / prev_total as f64 * 100.0),
            prev_active_days: prev_days.len(),
        })
    } else {
        None
    };

    let top_apps = ranked_lines(app_ms, total_tracked_ms, 8);
    let proj_lines: Vec<String> = project_usage
        .iter()
        .take(8)
        .map(|p| format!("- {}：{}", p.name, format_duration(p.total_tracked_ms)))
        .collect();
    let delta_text = comparison
        .as_ref()
        .map(|c| {
            format!(
                "\n- 环比上一周期：{}{:.1}%",
                if c.duration_delta_ms >= 0 { "+" } else { "" },
                c.duration_delta_pct.unwrap_or(0.0)
            )
        })
        .unwrap_or_default();
    let markdown = format!(
        "# {title}\n\n- 覆盖范围：{start_date} 至 {end_date}\n- 活跃总时长：{}\n- 活跃天数：{} 天\n- 专注度评分：{}/100（深度专注 {} 段）{delta_text}\n\n## 主要应用\n\n{}\n\n## 项目分布\n\n{}\n",
        format_duration(total_tracked_ms),
        active_days_set.len(),
        focus_metrics.focus_score,
        focus_metrics.deep_focus_sessions,
        list_or_empty(top_apps),
        list_or_empty(proj_lines),
    );

    let review = PeriodReview {
        granularity,
        period_key: period_key.to_string(),
        date_from: start_date.to_string(),
        date_to: end_date.to_string(),
        title,
        markdown,
        total_tracked_ms,
        active_days: active_days_set.len(),
        focus_metrics,
        project_usage,
        weekly_buckets,
        comparison,
        updated_at: OffsetDateTime::now_utc(),
    };
    if let Ok(json) = serde_json::to_string(&review) {
        let _ = crate::db::save_period_review_cache(
            &state.pool(),
            &cache_key,
            &review.date_from,
            &review.date_to,
            &json,
        )
        .await;
    }
    Ok(review)
}

fn parse_period_bounds(
    granularity: ReviewGranularity,
    key: &str,
) -> anyhow::Result<(Date, Date, Date, Date, String)> {
    match granularity {
        ReviewGranularity::Week => {
            let (year_str, week_str) = key
                .split_once("-W")
                .context("week key must use YYYY-Www format")?;
            let year: i32 = year_str.parse()?;
            let week: u8 = week_str.parse()?;
            let start = Date::from_iso_week_date(year, week, time::Weekday::Monday)?;
            let end = start + Duration::days(6);
            let prev_start = start - Duration::days(7);
            let prev_end = start - Duration::days(1);
            Ok((start, end, prev_start, prev_end, format!("{key} 周报")))
        }
        ReviewGranularity::Month => {
            let (year_str, month_str) = key
                .split_once('-')
                .context("month key must use YYYY-MM format")?;
            let year: i32 = year_str.parse()?;
            let month_num: u8 = month_str.parse()?;
            let month = Month::try_from(month_num)?;
            let start = Date::from_calendar_date(year, month, 1)?;
            let next_month = if month == Month::December {
                Date::from_calendar_date(year + 1, Month::January, 1)?
            } else {
                Date::from_calendar_date(year, month.next(), 1)?
            };
            let end = next_month - Duration::days(1);
            let prev_end = start - Duration::days(1);
            let prev_start = Date::from_calendar_date(prev_end.year(), prev_end.month(), 1)?;
            Ok((start, end, prev_start, prev_end, format!("{key} 月报")))
        }
    }
}

fn render_report_blocks(
    date: &str,
    mut blocks: HashMap<String, String>,
    preferences: &ReportPreferences,
) -> String {
    let mut order = Vec::new();
    for id in preferences
        .pinned_blocks
        .iter()
        .chain(preferences.block_order.iter())
    {
        if !preferences.hidden_blocks.contains(id) && !order.contains(id) && blocks.contains_key(id)
        {
            order.push(id.clone());
        }
    }
    for id in ["overview", "applications", "websites", "screenshots"] {
        let id = id.to_string();
        if !preferences.hidden_blocks.contains(&id)
            && !order.contains(&id)
            && blocks.contains_key(&id)
        {
            order.push(id);
        }
    }
    let body = order
        .into_iter()
        .filter_map(|id| blocks.remove(&id))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("# {date} 活动日报\n\n{body}\n")
}

fn apply_markdown_preferences(
    date: &str,
    markdown: &str,
    preferences: &ReportPreferences,
) -> String {
    let mut blocks = HashMap::new();
    let mut current_id = None::<String>;
    let mut current = Vec::new();
    let flush =
        |id: &mut Option<String>, lines: &mut Vec<&str>, blocks: &mut HashMap<String, String>| {
            if let Some(id) = id.take() {
                blocks.insert(id, lines.join("\n").trim().to_string());
            }
            lines.clear();
        };
    for line in markdown.lines() {
        let next_id = match line.trim() {
            "## 概览" => Some("overview"),
            "## 应用使用" => Some("applications"),
            "## 浏览站点" => Some("websites"),
            "## 截图线索" => Some("screenshots"),
            _ => None,
        };
        if let Some(id) = next_id {
            flush(&mut current_id, &mut current, &mut blocks);
            current_id = Some(id.to_string());
            current.push(line);
        } else if current_id.is_some() {
            current.push(line);
        }
    }
    flush(&mut current_id, &mut current, &mut blocks);
    if blocks.is_empty() {
        return markdown.to_string();
    }
    render_report_blocks(date, blocks, preferences)
}

async fn maybe_auto_export(
    report: &DailyReport,
    preferences: &ReportPreferences,
) -> anyhow::Result<()> {
    if !preferences.auto_export_enabled {
        return Ok(());
    }
    let directory = preferences
        .auto_export_directory
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .context("auto-export directory is required when auto export is enabled")?;
    let directory = std::path::Path::new(directory);
    tokio::fs::create_dir_all(directory).await?;
    let destination = directory.join(format!("eyes-on-me-{}.md", report.date));
    // Reject symlink targets (security invariant ported from Work-Review Obsidian export).
    if let Ok(meta) = tokio::fs::symlink_metadata(&destination).await {
        ensure!(
            !meta.file_type().is_symlink(),
            "refusing to write auto-export to symlink path"
        );
    }
    let output_content = if let Some(section) = preferences
        .target_section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let existing = tokio::fs::read_to_string(&destination)
            .await
            .unwrap_or_default();
        upsert_section_block(&existing, section, &report.content)
    } else {
        report.content.clone()
    };
    let temporary = destination.with_extension("md.tmp");
    tokio::fs::write(&temporary, output_content.as_bytes()).await?;
    tokio::fs::rename(temporary, destination).await?;
    Ok(())
}

/// Idempotently replaces the anchored section block while preserving user notes outside markers.
pub fn upsert_section_block(existing: &str, heading: &str, body: &str) -> String {
    let block = format!("{BLOCK_START_MARKER}\n{body}\n{BLOCK_END_MARKER}");
    if let (Some(start), Some(end)) = (
        existing.find(BLOCK_START_MARKER),
        existing.find(BLOCK_END_MARKER),
    ) && end > start
    {
        let before = &existing[..start];
        let after = &existing[end + BLOCK_END_MARKER.len()..];
        return format!("{before}{block}{after}");
    }
    if let Some(pos) = existing.find(heading) {
        let insert_at = existing[pos..]
            .find('\n')
            .map(|rel| pos + rel + 1)
            .unwrap_or(existing.len());
        return format!(
            "{}\n{block}\n{}",
            existing[..insert_at].trim_end(),
            existing[insert_at..].trim_start()
        );
    }
    if existing.trim().is_empty() {
        format!("{heading}\n\n{block}\n")
    } else {
        format!("{}\n\n{heading}\n\n{block}\n", existing.trim_end())
    }
}

fn ranked_lines(values: HashMap<String, u64>, total: u64, limit: usize) -> Vec<String> {
    let mut values = values.into_iter().collect::<Vec<_>>();
    values.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    values
        .into_iter()
        .take(limit)
        .map(|(label, duration)| {
            let share = if total == 0 {
                0.0
            } else {
                duration as f64 / total as f64 * 100.0
            };
            format!("- {label}：{}（{share:.1}%）", format_duration(duration))
        })
        .collect()
}

async fn polish_with_ai(state: &AppState, source: &str) -> anyhow::Result<(String, String)> {
    let config = state
        .ai_config()
        .context("AI report generation is not configured")?;
    let model = config
        .chat_model
        .as_deref()
        .context("AI chat model is not configured")?;
    #[derive(Deserialize)]
    struct ChatMessage {
        content: String,
    }
    #[derive(Deserialize)]
    struct ChatChoice {
        message: ChatMessage,
    }
    #[derive(Deserialize)]
    struct ChatResponse {
        choices: Vec<ChatChoice>,
    }

    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(45))
        .build()?
        .post(format!("{}/chat/completions", config.base_url))
        .bearer_auth(&config.api_key)
        .json(&serde_json::json!({
            "model": model,
            "temperature": 0.2,
            "messages": [
                {"role": "system", "content": "你是活动日报编辑。只重写用户提供的事实，不推断、不补造事项，保留 Markdown。"},
                {"role": "user", "content": source}
            ]
        }))
        .send()
        .await?
        .error_for_status()?
        .json::<ChatResponse>()
        .await?;
    let content = response
        .choices
        .into_iter()
        .next()
        .map(|choice| choice.message.content)
        .filter(|value| !value.trim().is_empty())
        .context("AI returned an empty report")?;
    Ok((content, model.to_string()))
}

fn list_or_empty(lines: Vec<String>) -> String {
    if lines.is_empty() {
        "- 暂无可用数据".to_string()
    } else {
        lines.join("\n")
    }
}

fn collapse_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let prefix = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn format_duration(milliseconds: u64) -> String {
    let minutes = milliseconds / 60_000;
    if minutes >= 60 {
        format!("{} 小时 {} 分钟", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} 分钟")
    }
}

#[cfg(test)]
mod tests {
    use super::{date_bounds, parse_period_bounds, upsert_section_block};
    use eyes_on_me_shared::ReviewGranularity;

    #[test]
    fn validates_iso_dates() {
        assert!(date_bounds("2026-07-26").is_ok());
        assert!(date_bounds("2026/07/26").is_err());
        assert!(date_bounds("2026-02-30").is_err());
    }

    #[test]
    fn updates_anchored_section_preserving_notes() {
        let existing = "# Daily Note\n\n## Work Review\n<!-- eyes-on-me:start -->\nold\n<!-- eyes-on-me:end -->\n\nMy manual note";
        let updated = upsert_section_block(existing, "## Work Review", "new content");
        assert!(updated.contains("new content"));
        assert!(!updated.contains("\nold\n"));
        assert!(updated.contains("My manual note"));
    }

    #[test]
    fn parses_week_and_month_period_keys() {
        assert!(parse_period_bounds(ReviewGranularity::Week, "2026-W50").is_ok());
        assert!(parse_period_bounds(ReviewGranularity::Month, "2026-12").is_ok());
        assert!(parse_period_bounds(ReviewGranularity::Month, "2026-13").is_err());
    }
}
