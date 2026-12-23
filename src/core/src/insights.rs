//! Higher-order behavioral analytics dimensions:
//! - Semantic intent breakdown (`coding`, `code_review`, `ai_collab`, `reading`, ...)
//! - Top app-to-app context transition pairs
//! - Daily/weekly rhythm summary (peak hour, workday vs weekend, first/last active time)

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use eyes_on_me_shared::{
    ActivityEvent, AppTransitionStat, CategoryRule, RhythmSummary, SemanticUsageBucket,
};
use time::{OffsetDateTime, UtcOffset, Weekday};

use crate::{
    categorize::classify_activity,
    privacy::normalize_display_app_name,
    semantic::classify_event_semantic,
};

const MAX_TRANSITION_GAP_SECS: i64 = 30 * 60;

pub fn compute_semantic_usage(
    active_segments: &[(&ActivityEvent, u64)],
    category_rules: &[CategoryRule],
) -> Vec<SemanticUsageBucket> {
    let mut map: HashMap<String, SemanticUsageBucket> = HashMap::new();
    for &(event, tracked_ms) in active_segments {
        if tracked_ms == 0 {
            continue;
        }
        let base = classify_activity(event, category_rules);
        let semantic = classify_event_semantic(event, &base.key);
        let entry = map
            .entry(semantic.key.clone())
            .or_insert_with(|| SemanticUsageBucket {
                key: semantic.key,
                label: semantic.label,
                total_tracked_ms: 0,
                event_count: 0,
            });
        entry.total_tracked_ms = entry.total_tracked_ms.saturating_add(tracked_ms);
        entry.event_count += 1;
    }
    let mut list: Vec<SemanticUsageBucket> = map.into_values().collect();
    list.sort_by_key(|item| (Reverse(item.total_tracked_ms), item.key.clone()));
    list
}

/// Counts direct cross-app switches per device within a 30-minute continuity gap.
pub fn compute_top_transitions(
    segments: &[(&ActivityEvent, OffsetDateTime, OffsetDateTime, u64)],
    limit: usize,
) -> Vec<AppTransitionStat> {
    let mut by_device: HashMap<&str, Vec<(&ActivityEvent, OffsetDateTime, OffsetDateTime)>> =
        HashMap::new();
    for &(event, start, end, ms) in segments {
        if ms == 0 {
            continue;
        }
        by_device
            .entry(event.device_id.as_str())
            .or_default()
            .push((event, start, end));
    }

    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    for mut list in by_device.into_values() {
        list.sort_by_key(|(_, start, _)| *start);
        for pair in list.windows(2) {
            let (prev_ev, _, prev_end) = pair[0];
            let (next_ev, next_start, _) = pair[1];
            if (next_start - prev_end).whole_seconds() > MAX_TRANSITION_GAP_SECS {
                continue;
            }
            let from = clean_app_label(&prev_ev.app.name);
            let to = clean_app_label(&next_ev.app.name);
            if !from.is_empty() && !to.is_empty() && !from.eq_ignore_ascii_case(&to) {
                *counts.entry((from, to)).or_insert(0) += 1;
            }
        }
    }

    let mut ranked: Vec<AppTransitionStat> = counts
        .into_iter()
        .map(|((from_app, to_app), count)| AppTransitionStat {
            from_app,
            to_app,
            count,
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.from_app.cmp(&b.from_app))
            .then_with(|| a.to_app.cmp(&b.to_app))
    });
    ranked.truncate(limit);
    ranked
}

pub fn compute_rhythm_summary(
    segments: &[(&ActivityEvent, OffsetDateTime, OffsetDateTime, u64)],
    local_offset: UtcOffset,
) -> RhythmSummary {
    if segments.is_empty() {
        return RhythmSummary::default();
    }

    let mut hourly = [0u64; 24];
    let mut weekday_ms = 0u64;
    let mut weekend_ms = 0u64;
    let mut active_dates = BTreeSet::new();
    let mut first_min: Option<u32> = None;
    let mut last_min: Option<u32> = None;
    let mut total_ms = 0u64;

    for &(_, start, end, ms) in segments {
        if ms == 0 {
            continue;
        }
        let local_start = start.to_offset(local_offset);
        let local_end = end.to_offset(local_offset);
        total_ms = total_ms.saturating_add(ms);
        hourly[usize::from(local_start.hour())] =
            hourly[usize::from(local_start.hour())].saturating_add(ms);

        match local_start.weekday() {
            Weekday::Saturday | Weekday::Sunday => weekend_ms = weekend_ms.saturating_add(ms),
            _ => weekday_ms = weekday_ms.saturating_add(ms),
        }
        active_dates.insert(local_start.date());

        let start_min = u32::from(local_start.hour()) * 60 + u32::from(local_start.minute());
        let end_min = u32::from(local_end.hour()) * 60 + u32::from(local_end.minute());
        first_min = Some(first_min.map_or(start_min, |cur| cur.min(start_min)));
        last_min = Some(last_min.map_or(end_min, |cur| cur.max(end_min)));
    }

    let (peak_hour, peak_hour_ms) = hourly
        .iter()
        .enumerate()
        .max_by_key(|&(_, ms)| *ms)
        .filter(|&(_, ms)| *ms > 0)
        .map(|(h, ms)| (Some(h as u8), *ms))
        .unwrap_or((None, 0));

    let active_days = active_dates.len();
    let avg_daily_ms = if active_days > 0 {
        total_ms / active_days as u64
    } else {
        0
    };

    RhythmSummary {
        peak_hour,
        peak_hour_ms,
        weekday_ms,
        weekend_ms,
        active_days,
        avg_daily_ms,
        first_active_local: first_min.map(format_hhmm),
        last_active_local: last_min.map(format_hhmm),
    }
}

fn clean_app_label(raw: &str) -> String {
    let norm = normalize_display_app_name(raw);
    if norm.trim().is_empty() {
        raw.trim().to_string()
    } else {
        norm
    }
}

fn format_hhmm(minutes: u32) -> String {
    format!("{:02}:{:02}", (minutes / 60).min(23), minutes % 60)
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{ActivityApp, ActivityKind, BrowserContext, Platform, PresenceState};
    use time::macros::datetime;

    use super::*;

    fn ev(id: &str, app: &str, title: &str, url: Option<&str>, ts: OffsetDateTime) -> ActivityEvent {
        ActivityEvent {
            event_id: id.into(),
            ts,
            device_id: "d1".into(),
            agent_name: "a".into(),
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
                domain: None,
                source: "test".into(),
                confidence: 1.0,
            }),
            presence: PresenceState::Active,
            source: "test".into(),
        }
    }

    #[test]
    fn computes_semantic_transitions_and_rhythm() {
        let e1 = ev("1", "Cursor", "lib.rs", None, datetime!(2026-12-23 09:15:00 UTC));
        let e2 = ev(
            "2",
            "Chrome",
            "Pull Request #7",
            Some("https://github.com/org/repo/pull/7"),
            datetime!(2026-12-23 09:30:00 UTC),
        );
        let e3 = ev("3", "Cursor", "main.rs", None, datetime!(2026-12-23 09:40:00 UTC));
        let segs = vec![
            (&e1, e1.ts, e2.ts, 900_000),
            (&e2, e2.ts, e3.ts, 600_000),
            (&e3, e3.ts, datetime!(2026-12-23 10:00:00 UTC), 1_200_000),
        ];
        let pairs: Vec<_> = segs.iter().map(|&(e, _, _, ms)| (e, ms)).collect();
        let sem = compute_semantic_usage(&pairs, &[]);
        assert_eq!(sem[0].key, "coding");
        assert_eq!(sem[1].key, "code_review");

        let tr = compute_top_transitions(&segs, 5);
        assert_eq!(tr.len(), 2);

        let r = compute_rhythm_summary(&segs, UtcOffset::UTC);
        assert_eq!(r.peak_hour, Some(9));
        assert_eq!(r.active_days, 1);
        assert_eq!(r.first_active_local.as_deref(), Some("09:15"));
        assert_eq!(r.last_active_local.as_deref(), Some("10:00"));
        assert_eq!(r.weekend_ms, 0);
        assert_eq!(r.weekday_ms, 2_700_000);
    }
}
