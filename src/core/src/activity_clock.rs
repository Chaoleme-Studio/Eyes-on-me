//! Sampling continuity guard independent of screenshot intervals and input idle.
//! Detects suspend/resume, display-off, large sample gaps, and wall-clock jumps so
//! sleep duration is never misattributed as active foreground time.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MAX_SAMPLE_GAP: Duration = Duration::from_secs(60);
pub const DEFAULT_MAX_CLOCK_DRIFT: Duration = Duration::from_secs(5);
pub const POWER_SUSPENDED: u64 = 1;
pub const POWER_DISPLAY_OFF: u64 = 2;
pub const POWER_FLAGS_MASK: u64 = POWER_SUSPENDED | POWER_DISPLAY_OFF;

#[derive(Debug, Clone, Copy)]
pub struct ClockSample {
    pub instant: Instant,
    pub wall: SystemTime,
    pub power_state: u64,
}

impl ClockSample {
    pub fn capture(power_state: u64) -> Self {
        Self {
            instant: Instant::now(),
            wall: SystemTime::now(),
            power_state,
        }
    }

    pub fn unix_secs(self) -> i64 {
        self.wall
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
    }

    /// Returns true if `self` is a continuous active observation following `previous`
    /// without suspend/display-off transitions, excessive gap, or clock drift.
    pub fn follows(
        self,
        previous: Self,
        max_sample_gap: Duration,
        max_clock_drift: Duration,
    ) -> bool {
        if self.power_state != previous.power_state || (self.power_state & POWER_FLAGS_MASK) != 0 {
            return false;
        }
        match (
            self.instant.checked_duration_since(previous.instant),
            self.wall.duration_since(previous.wall),
        ) {
            (Some(monotonic), Ok(wall)) => {
                monotonic <= max_sample_gap
                    && wall <= max_sample_gap
                    && monotonic.abs_diff(wall) <= max_clock_drift
            }
            _ => false,
        }
    }
}

/// Encodes a power transition into a generation-tagged atomic state word so even a
/// fast `display off -> display on` cycle between two polls changes the generation.
pub fn next_power_state(previous: u64, suspended: Option<bool>, display_off: Option<bool>) -> u64 {
    let flags = previous & POWER_FLAGS_MASK;
    let mut next_flags = flags;
    if let Some(flag) = suspended {
        if flag {
            next_flags |= POWER_SUSPENDED;
        } else {
            next_flags &= !POWER_SUSPENDED;
        }
    }
    if let Some(flag) = display_off {
        if flag {
            next_flags |= POWER_DISPLAY_OFF;
        } else {
            next_flags &= !POWER_DISPLAY_OFF;
        }
    }
    if next_flags == flags {
        return previous;
    }
    (previous.wrapping_add(POWER_FLAGS_MASK + 1) & !POWER_FLAGS_MASK) | next_flags
}

/// Per-instance continuity tracker (zero global state).
#[derive(Debug, Clone)]
pub struct ActivityClock {
    previous: ClockSample,
    max_sample_gap: Duration,
    max_clock_drift: Duration,
}

impl ActivityClock {
    pub fn new(power_state: u64) -> Self {
        Self::with_limits(
            power_state,
            DEFAULT_MAX_SAMPLE_GAP,
            DEFAULT_MAX_CLOCK_DRIFT,
        )
    }

    pub fn with_limits(
        power_state: u64,
        max_sample_gap: Duration,
        max_clock_drift: Duration,
    ) -> Self {
        Self {
            previous: ClockSample::capture(power_state),
            max_sample_gap,
            max_clock_drift,
        }
    }

    /// Observes the current sample and returns `true` if continuous with the previous one.
    pub fn observe_now(&mut self, power_state: u64) -> bool {
        self.observe(ClockSample::capture(power_state))
    }

    pub fn observe(&mut self, now: ClockSample) -> bool {
        let previous = std::mem::replace(&mut self.previous, now);
        now.follows(previous, self.max_sample_gap, self.max_clock_drift)
    }

    pub fn reset(&mut self, power_state: u64) {
        self.previous = ClockSample::capture(power_state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_gap_clock_drift_and_power_generation_change() {
        let base_instant = Instant::now();
        let base_wall = SystemTime::now();
        let s0 = ClockSample {
            instant: base_instant,
            wall: base_wall,
            power_state: 0,
        };
        let ok = ClockSample {
            instant: base_instant + Duration::from_secs(15),
            wall: base_wall + Duration::from_secs(15),
            power_state: 0,
        };
        assert!(ok.follows(s0, DEFAULT_MAX_SAMPLE_GAP, DEFAULT_MAX_CLOCK_DRIFT));

        let big_gap = ClockSample {
            instant: base_instant + Duration::from_secs(90),
            wall: base_wall + Duration::from_secs(90),
            power_state: 0,
        };
        assert!(!big_gap.follows(s0, DEFAULT_MAX_SAMPLE_GAP, DEFAULT_MAX_CLOCK_DRIFT));

        let drift = ClockSample {
            instant: base_instant + Duration::from_secs(15),
            wall: base_wall + Duration::from_secs(40),
            power_state: 0,
        };
        assert!(!drift.follows(s0, DEFAULT_MAX_SAMPLE_GAP, DEFAULT_MAX_CLOCK_DRIFT));

        let off = next_power_state(0, None, Some(true));
        let back_on = next_power_state(off, None, Some(false));
        assert_ne!(back_on, 0);
        let bounced = ClockSample {
            instant: base_instant + Duration::from_secs(10),
            wall: base_wall + Duration::from_secs(10),
            power_state: back_on,
        };
        assert!(!bounced.follows(s0, DEFAULT_MAX_SAMPLE_GAP, DEFAULT_MAX_CLOCK_DRIFT));
    }
}
