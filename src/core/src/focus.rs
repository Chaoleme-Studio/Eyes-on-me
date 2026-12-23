//! Focus score, deep-focus streaks, context switches, and brief-interrupter metrics
//! (ported from Work-Review `work_intelligence.rs`).

use std::cmp::Reverse;
use std::collections::HashMap;

use eyes_on_me_shared::{
    ActivityEvent, CategoryRule, FocusMetrics, InterrupterStat,
};
use time::OffsetDateTime;

use crate::categorize::classify_activity;
use crate::duration::compute_active_segments;
use crate::privacy::normalize_display_app_name;

const FOCUS_STREAK_GAP_MS: i128 = 180_000;
const FOCUS_SWITCH_GAP_MS: i128 = 30 * 60 * 1_000;
const DEEP_FOCUS_MIN_MS: u64 = 25 * 60 * 1_000;
const SHORT_INTERRUPTION_MAX_MS: u64 = 180_000;

fn is_focus_work_category(category_key: &str) -> bool {
    !matches!(
        category_key.trim().to_ascii_lowercase().as_str(),
        "media" | "entertainment" | "communication" | "system"
    )
}

pub fn compute_focus_metrics(
    activities: &[ActivityEvent],
    window_start: Option<OffsetDateTime>,
    window_end: OffsetDateTime,
    category_rules: &[CategoryRule],
) -> FocusMetrics {
    let active_segments = compute_active_segments(activities, window_start, window_end);
    if active_segments.is_empty() {
        return FocusMetrics::default();
    }

    struct Slice {
        device_id: String,
        app_display: String,
        app_key: String,
        category_key: String,
        start_ms: i128,
        end_ms: i128,
        duration_ms: u64,
    }

    let mut by_device: HashMap<&str, Vec<Slice>> = HashMap::new();
    for (activity, start, end, duration_ms) in active_segments {
        let display = normalize_display_app_name(&activity.app.name);
        let display = if display.trim().is_empty() {
            activity.app.name.trim().to_string()
        } else {
            display
        };
        let category_key = classify_activity(activity, category_rules).key;
        by_device
            .entry(activity.device_id.as_str())
            .or_default()
            .push(Slice {
                device_id: activity.device_id.clone(),
                app_key: display.to_ascii_lowercase(),
                app_display: display,
                category_key,
                start_ms: start.unix_timestamp_nanos() / 1_000_000,
                end_ms: end.unix_timestamp_nanos() / 1_000_000,
                duration_ms,
            });
    }

    struct Run {
        _device_id: String,
        app_display: String,
        app_key: String,
        category_key: String,
        start_ms: i128,
        end_ms: i128,
        duration_ms: u64,
    }

    let mut total_tracked_ms = 0_u64;
    let mut context_switches = 0_usize;
    let mut interrupter_map: HashMap<String, (String, usize, u64)> = HashMap::new();
    let mut focus_streaks: Vec<u64> = Vec::new();

    for mut slices in by_device.into_values() {
        slices.sort_by_key(|s| (s.start_ms, s.end_ms));
        let mut runs: Vec<Run> = Vec::with_capacity(slices.len());
        for slice in slices {
            if let Some(last) = runs.last_mut()
                && last.app_key == slice.app_key
                && slice.start_ms - last.end_ms <= FOCUS_STREAK_GAP_MS
            {
                last.end_ms = last.end_ms.max(slice.end_ms);
                last.duration_ms = last.duration_ms.saturating_add(slice.duration_ms);
                continue;
            }
            runs.push(Run {
                _device_id: slice.device_id,
                app_display: slice.app_display,
                app_key: slice.app_key,
                category_key: slice.category_key,
                start_ms: slice.start_ms,
                end_ms: slice.end_ms,
                duration_ms: slice.duration_ms,
            });
        }

        total_tracked_ms = total_tracked_ms
            .saturating_add(runs.iter().map(|r| r.duration_ms).sum::<u64>());

        for pair in runs.windows(2) {
            let prev = &pair[0];
            let curr = &pair[1];
            if curr.app_key != prev.app_key && curr.start_ms - prev.end_ms <= FOCUS_SWITCH_GAP_MS {
                context_switches += 1;
                if curr.duration_ms <= SHORT_INTERRUPTION_MAX_MS {
                    let entry = interrupter_map
                        .entry(curr.app_key.clone())
                        .or_insert_with(|| (curr.app_display.clone(), 0, 0));
                    entry.1 += 1;
                    entry.2 = entry.2.saturating_add(curr.duration_ms);
                }
            }
        }

        let mut current_streak = 0_u64;
        let mut current_end: Option<i128> = None;
        for run in &runs {
            if !is_focus_work_category(&run.category_key) {
                if current_streak > 0 {
                    focus_streaks.push(current_streak);
                    current_streak = 0;
                    current_end = None;
                }
                continue;
            }
            match current_end {
                Some(prev_end) if run.start_ms - prev_end <= FOCUS_STREAK_GAP_MS => {
                    current_streak = current_streak.saturating_add(run.duration_ms);
                    current_end = Some(prev_end.max(run.end_ms));
                }
                _ => {
                    if current_streak > 0 {
                        focus_streaks.push(current_streak);
                    }
                    current_streak = run.duration_ms;
                    current_end = Some(run.end_ms);
                }
            }
        }
        if current_streak > 0 {
            focus_streaks.push(current_streak);
        }
    }

    let mut top_interrupters: Vec<InterrupterStat> = interrupter_map
        .into_values()
        .filter(|(_, count, _)| *count >= 2)
        .map(|(app_name, count, total_tracked_ms)| InterrupterStat {
            app_name,
            count,
            total_tracked_ms,
        })
        .collect();
    top_interrupters.sort_by_key(|item| (Reverse(item.count), Reverse(item.total_tracked_ms)));
    top_interrupters.truncate(3);

    let longest_focus_ms = focus_streaks.iter().copied().max().unwrap_or(0);
    let average_focus_ms = if focus_streaks.is_empty() {
        0
    } else {
        focus_streaks.iter().sum::<u64>() / focus_streaks.len() as u64
    };
    let deep_focus_sessions = focus_streaks
        .iter()
        .filter(|&&dur| dur >= DEEP_FOCUS_MIN_MS)
        .count();
    let deep_focus_ms: u64 = focus_streaks
        .iter()
        .filter(|&&dur| dur >= DEEP_FOCUS_MIN_MS)
        .sum();

    let effective_hours = (total_tracked_ms as f64 / 3_600_000.0).max(0.25);
    let switches_per_hour = (context_switches as f64 / effective_hours).round() as u32;

    let deep_ratio = (deep_focus_ms as f64 / total_tracked_ms.max(1) as f64).clamp(0.0, 1.0);
    let deep_component = deep_ratio * 50.0;
    let longest_component = ((longest_focus_ms as f64 / 3_600_000.0).clamp(0.0, 1.0)) * 25.0;
    let switch_penalty = ((switches_per_hour as f64 - 4.0).max(0.0) / 20.0).clamp(0.0, 1.0);
    let switch_component = (1.0 - switch_penalty) * 25.0;
    let focus_score = (deep_component + longest_component + switch_component)
        .round()
        .clamp(0.0, 100.0) as u8;

    FocusMetrics {
        total_tracked_ms,
        longest_focus_ms,
        average_focus_ms,
        deep_focus_sessions,
        context_switches,
        switches_per_hour,
        focus_score,
        top_interrupters,
    }
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{ActivityApp, ActivityKind, Platform, PresenceState};
    use time::Duration;

    use super::*;

    #[test]
    fn computes_deep_focus_and_interrupters() {
        let base = OffsetDateTime::now_utc() - Duration::minutes(40);
        let make = |id: &str, app: &str, offset_secs: i64| ActivityEvent {
            event_id: id.into(),
            ts: base + Duration::seconds(offset_secs),
            device_id: "mac".into(),
            agent_name: "agent".into(),
            platform: Platform::Macos,
            kind: ActivityKind::ActivitySample,
            app: ActivityApp {
                id: app.into(),
                name: app.into(),
                title: None,
                pid: None,
            },
            window_title: None,
            browser: None,
            presence: PresenceState::Active,
            source: "test".into(),
        };

        let mut events = Vec::new();
        for i in 0..30 {
            events.push(make(&format!("c{i}"), "Cursor", i * 60));
        }
        let metrics = compute_focus_metrics(&events, None, base + Duration::minutes(30), &[]);
        assert_eq!(metrics.deep_focus_sessions, 1);
        assert!(metrics.focus_score >= 80);
        assert_eq!(metrics.context_switches, 0);
    }
}
