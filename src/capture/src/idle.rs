//! Cross-platform input idle detection with per-instance short TTL cache.

use std::time::{Duration, Instant};

const IDLE_CACHE_TTL: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub struct IdleMonitor {
    last_sample: Option<(Instant, u64)>,
}

impl IdleMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn idle_seconds(&mut self) -> u64 {
        let now = Instant::now();
        if let Some((at, value)) = self.last_sample
            && now.duration_since(at) < IDLE_CACHE_TTL
        {
            return value;
        }
        let value = query_idle_seconds();
        self.last_sample = Some((now, value));
        value
    }

    pub fn is_idle(&mut self, timeout_secs: u64) -> bool {
        self.idle_seconds() >= timeout_secs
    }
}

#[cfg(target_os = "windows")]
pub fn query_idle_seconds() -> u64 {
    use std::mem::size_of;
    use winapi::um::sysinfoapi::GetTickCount;
    use winapi::um::winuser::{GetLastInputInfo, LASTINPUTINFO};

    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii) == 0 {
            return 0;
        }
        let current_tick = GetTickCount();
        let idle_ms = if current_tick >= lii.dwTime {
            current_tick - lii.dwTime
        } else {
            (u32::MAX - lii.dwTime) + current_tick + 1
        };
        (idle_ms / 1000) as u64
    }
}

#[cfg(target_os = "macos")]
pub fn query_idle_seconds() -> u64 {
    use core_graphics::event_source::CGEventSourceStateID;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(
            state_id: CGEventSourceStateID,
            event_type: u32,
        ) -> f64;
    }

    const K_CG_ANY_INPUT_EVENT_TYPE: u32 = !0u32;

    let idle_time = unsafe {
        CGEventSourceSecondsSinceLastEventType(
            CGEventSourceStateID::HIDSystemState,
            K_CG_ANY_INPUT_EVENT_TYPE,
        )
    };
    if idle_time.is_sign_negative() || !idle_time.is_finite() {
        0
    } else {
        idle_time as u64
    }
}

#[cfg(target_os = "linux")]
pub fn query_idle_seconds() -> u64 {
    use std::env;
    use std::time::Duration;

    use eyes_on_me_core::command::run_command_stdout;

    let is_wayland = env::var_os("WAYLAND_DISPLAY").is_some();
    if is_wayland {
        // GNOME Mutter answers GetSessionIdleTime with NotSupported; query IdleMonitor first.
        let candidates: [&[&str]; 2] = [
            &[
                "--session",
                "--print-reply",
                "--dest=org.gnome.Mutter.IdleMonitor",
                "/org/gnome/Mutter/IdleMonitor/Core",
                "org.gnome.Mutter.IdleMonitor.GetIdletime",
            ],
            &[
                "--session",
                "--print-reply",
                "--dest=org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver.GetSessionIdleTime",
            ],
        ];
        for args in candidates {
            if let Some(stdout) = run_command_stdout("dbus-send", args, Duration::from_secs(2))
                && let Some(idle_ms) = parse_dbus_idle_ms(&stdout)
            {
                return idle_ms / 1000;
            }
        }
    }

    run_command_stdout("xprintidle", &[], Duration::from_secs(2))
        .and_then(|stdout| stdout.trim().parse::<u64>().ok())
        .map(|idle_ms| idle_ms / 1000)
        .unwrap_or(0)
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn query_idle_seconds() -> u64 {
    0
}

#[cfg(any(target_os = "linux", test))]
fn parse_dbus_idle_ms(stdout: &str) -> Option<u64> {
    stdout
        .split_whitespace()
        .collect::<Vec<_>>()
        .windows(2)
        .find_map(|parts| match parts {
            ["uint32", value] | ["uint64", value] => value.parse::<u64>().ok(),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::parse_dbus_idle_ms;

    #[test]
    fn parses_mutter_and_screensaver_dbus_replies() {
        assert_eq!(parse_dbus_idle_ms("method return\n   uint64 42000\n"), Some(42_000));
        assert_eq!(parse_dbus_idle_ms("   uint32 15000\n"), Some(15_000));
        assert_eq!(parse_dbus_idle_ms("error"), None);
    }
}
