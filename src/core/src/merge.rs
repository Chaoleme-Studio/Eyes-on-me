//! Pure activity merge, idle hard-stop, and tail-backfill decisions
//! (ported from Work-Review `recording/merge.rs`).

pub const ACTIVITY_INPUT_IDLE_HARD_STOP_SECS: u64 = 10 * 60;
pub const ACTIVITY_MERGE_GAP_SECS: i64 = 600;

/// Confirms idle state. Never uses screenshot visual similarity as an idle signal
/// because creative tools (PS/Blender/CAD) or reading docs can remain static while active.
pub fn should_confirm_idle(
    input_idle: bool,
    input_idle_seconds: u64,
    screenshots_enabled: bool,
) -> bool {
    if !input_idle {
        return false;
    }
    if input_idle_seconds >= ACTIVITY_INPUT_IDLE_HARD_STOP_SECS {
        return true;
    }
    !screenshots_enabled
}

pub fn previous_app_backfill_duration(
    app_changed: bool,
    duration_to_record: i64,
    was_input_idle: bool,
    is_confirmed_idle: bool,
) -> i64 {
    if !app_changed || duration_to_record <= 0 || was_input_idle || is_confirmed_idle {
        0
    } else {
        duration_to_record
    }
}

/// Only merges an observed tail slice when the prior record ended right before it (<= 1s rounding).
pub fn should_merge_observed_tail(
    latest_timestamp: i64,
    observed_timestamp: i64,
    duration: i64,
) -> bool {
    duration > 0
        && latest_timestamp <= observed_timestamp
        && latest_timestamp.abs_diff(observed_timestamp.saturating_sub(duration)) <= 1
}

pub fn should_merge_contiguous_activity(
    app_changed: bool,
    app_name: &str,
    current_timestamp: i64,
    latest_timestamp: i64,
) -> bool {
    !app_changed
        && app_name != "Unknown"
        && current_timestamp >= latest_timestamp
        && current_timestamp - latest_timestamp <= ACTIVITY_MERGE_GAP_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_hard_stop_and_tail_continuity() {
        assert!(!should_confirm_idle(true, 120, true));
        assert!(should_confirm_idle(true, ACTIVITY_INPUT_IDLE_HARD_STOP_SECS, true));
        assert!(should_confirm_idle(true, 120, false));
        assert!(should_merge_observed_tail(100, 160, 60));
        assert!(!should_merge_observed_tail(50, 160, 60));
        assert!(should_merge_contiguous_activity(false, "Cursor", 500, 100));
        assert!(!should_merge_contiguous_activity(true, "Cursor", 120, 100));
    }
}
