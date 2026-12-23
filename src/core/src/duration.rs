//! Single source of truth for activity segment duration calculation.
//! Fixes multi-device interleaving, custom work schedule consistency, and clamping.

use std::collections::HashMap;

use eyes_on_me_shared::{ActivityEvent, PresenceState, WorkScheduleSegment};
use time::{Duration, OffsetDateTime, UtcOffset};

pub const MAX_ACTIVITY_CONTINUITY: Duration = Duration::seconds(120);

pub fn default_work_schedule() -> Vec<WorkScheduleSegment> {
    (1..=5)
        .map(|weekday| WorkScheduleSegment {
            id: format!("weekday-{weekday}"),
            weekday,
            start_minute: 9 * 60,
            end_minute: 18 * 60,
        })
        .collect()
}

pub fn effective_segment_bounds(
    start: OffsetDateTime,
    end: OffsetDateTime,
    window_start: Option<OffsetDateTime>,
    window_end: OffsetDateTime,
) -> Option<(OffsetDateTime, OffsetDateTime)> {
    let continuity_end = start + MAX_ACTIVITY_CONTINUITY;
    let effective_start = match window_start {
        Some(cutoff) if start < cutoff => cutoff,
        _ => start,
    };
    let effective_end = end.min(window_end).min(continuity_end);
    (effective_end > effective_start).then_some((effective_start, effective_end))
}

pub fn duration_between_ms(start: OffsetDateTime, end: OffsetDateTime) -> u64 {
    (end - start)
        .whole_milliseconds()
        .max(0)
        .try_into()
        .unwrap_or(0)
}

/// Computes per-event durations grouped strictly by `device_id` so interleaved
/// events from multiple devices never truncate or extend each other.
pub fn compute_activity_durations(
    activities: &[ActivityEvent],
    window_start: Option<OffsetDateTime>,
    window_end: OffsetDateTime,
) -> HashMap<String, u64> {
    let mut by_device: HashMap<&str, Vec<&ActivityEvent>> = HashMap::new();
    for activity in activities {
        by_device
            .entry(activity.device_id.as_str())
            .or_default()
            .push(activity);
    }

    let mut result = HashMap::with_capacity(activities.len());
    for events in by_device.into_values() {
        let mut sorted = events;
        sorted.sort_by_key(|event| event.ts);
        for (idx, event) in sorted.iter().enumerate() {
            let next_ts = sorted.get(idx + 1).map(|next| next.ts).unwrap_or(window_end);
            let ms = effective_segment_bounds(event.ts, next_ts, window_start, window_end)
                .map(|(s, e)| duration_between_ms(s, e))
                .unwrap_or(0);
            result.insert(event.event_id.clone(), ms);
        }
    }
    result
}

/// Computes `(activity, start, end, duration_ms)` segments for active events only,
/// while letting Idle/Locked events properly terminate the preceding active segment.
pub fn compute_active_segments<'a>(
    activities: &'a [ActivityEvent],
    window_start: Option<OffsetDateTime>,
    window_end: OffsetDateTime,
) -> Vec<(&'a ActivityEvent, OffsetDateTime, OffsetDateTime, u64)> {
    let mut by_device: HashMap<&str, Vec<&'a ActivityEvent>> = HashMap::new();
    for activity in activities {
        by_device
            .entry(activity.device_id.as_str())
            .or_default()
            .push(activity);
    }

    let mut segments = Vec::new();
    for mut events in by_device.into_values() {
        events.sort_by_key(|e| e.ts);
        for (idx, event) in events.iter().enumerate() {
            if event.presence != PresenceState::Active {
                continue;
            }
            let next_ts = events.get(idx + 1).map(|next| next.ts).unwrap_or(window_end);
            if let Some((start, end)) =
                effective_segment_bounds(event.ts, next_ts, window_start, window_end)
            {
                let ms = duration_between_ms(start, end);
                if ms > 0 {
                    segments.push((*event, start, end, ms));
                }
            }
        }
    }
    segments.sort_by_key(|(_, start, _, _)| *start);
    segments
}

pub fn duration_within_schedule(
    start: OffsetDateTime,
    end: OffsetDateTime,
    local_offset: UtcOffset,
    schedule: &[WorkScheduleSegment],
) -> u64 {
    let start_local = start.to_offset(local_offset);
    let end_local = end.to_offset(local_offset);
    let mut date = start_local.date();
    let mut total = 0_u64;
    while date <= end_local.date() {
        let weekday = date.weekday().number_from_monday();
        for segment in schedule.iter().filter(|item| item.weekday == weekday) {
            let midnight = date.midnight().assume_offset(local_offset);
            let segment_start = midnight + Duration::minutes(i64::from(segment.start_minute));
            let segment_end = midnight + Duration::minutes(i64::from(segment.end_minute));
            let overlap_start = start_local.max(segment_start);
            let overlap_end = end_local.min(segment_end);
            if overlap_end > overlap_start {
                total = total.saturating_add(duration_between_ms(overlap_start, overlap_end));
            }
        }
        let Some(next) = date.next_day() else {
            break;
        };
        date = next;
    }
    total
}

#[cfg(test)]
mod tests {
    use eyes_on_me_shared::{ActivityApp, ActivityKind, Platform};

    use super::*;

    fn ev(id: &str, device: &str, ts: OffsetDateTime, presence: PresenceState) -> ActivityEvent {
        ActivityEvent {
            event_id: id.into(),
            ts,
            device_id: device.into(),
            agent_name: "agent".into(),
            platform: Platform::Macos,
            kind: ActivityKind::ForegroundChanged,
            app: ActivityApp {
                id: "app".into(),
                name: "App".into(),
                title: None,
                pid: None,
            },
            window_title: None,
            browser: None,
            presence,
            source: "test".into(),
        }
    }

    #[test]
    fn isolates_durations_across_interleaved_devices() {
        let base = OffsetDateTime::now_utc() - Duration::minutes(10);
        let events = vec![
            ev("a1", "dev-a", base, PresenceState::Active),
            ev("b1", "dev-b", base + Duration::seconds(5), PresenceState::Active),
            ev("a2", "dev-a", base + Duration::seconds(60), PresenceState::Active),
            ev("b2", "dev-b", base + Duration::seconds(65), PresenceState::Active),
        ];
        let durations = compute_activity_durations(&events, None, base + Duration::seconds(90));
        assert_eq!(durations["a1"], 60_000);
        assert_eq!(durations["b1"], 60_000);
        assert_eq!(durations["a2"], 30_000);
        assert_eq!(durations["b2"], 25_000);
    }

    #[test]
    fn truncates_segment_straddling_window_start() {
        let now = OffsetDateTime::now_utc();
        let start = now - Duration::seconds(90);
        let end = now;
        let cutoff = Some(now - Duration::seconds(60));
        let (eff_s, eff_e) = effective_segment_bounds(start, end, cutoff, now).unwrap();
        assert_eq!(duration_between_ms(eff_s, eff_e), 60_000);
    }

    #[test]
    fn idle_event_terminates_preceding_active_segment() {
        let base = OffsetDateTime::now_utc() - Duration::minutes(5);
        let events = vec![
            ev("a1", "dev-a", base, PresenceState::Active),
            ev("idle", "dev-a", base + Duration::seconds(20), PresenceState::Idle),
            ev("a2", "dev-a", base + Duration::seconds(100), PresenceState::Active),
        ];
        let segments = compute_active_segments(&events, None, base + Duration::seconds(130));
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].3, 20_000);
        assert_eq!(segments[1].3, 30_000);
    }
}
