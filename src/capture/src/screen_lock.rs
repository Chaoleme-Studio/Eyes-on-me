//! Cross-platform screen lock detection (macOS CGSession, Windows OpenInputDesktop,
//! Linux loginctl + active locker pgrep + D-Bus GetActive).

#[cfg(target_os = "macos")]
pub fn is_locked() -> bool {
    use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionaryRef;
    use core_foundation::string::CFString;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    }

    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        if dict.is_null() {
            return true;
        }

        let key = CFString::new("CGSSessionScreenIsLocked");
        let mut value_ref: CFTypeRef = std::ptr::null();
        let found = core_foundation::dictionary::CFDictionaryGetValueIfPresent(
            dict,
            key.as_CFTypeRef() as *const _,
            &mut value_ref,
        );

        let session_locked = if found != 0 && !value_ref.is_null() {
            let cf_bool = CFBoolean::wrap_under_get_rule(value_ref as _);
            cf_bool == CFBoolean::true_value()
        } else {
            false
        };

        CFRelease(dict as _);
        session_locked
    }
}

#[cfg(target_os = "windows")]
pub fn is_locked() -> bool {
    use winapi::um::winuser::{CloseDesktop, OpenInputDesktop, DESKTOP_SWITCHDESKTOP};

    unsafe {
        // Request minimal right instead of GENERIC_ALL to avoid false "locked" reports
        // under restricted tokens or non-elevated Windows sessions.
        let desktop = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if desktop.is_null() {
            return true;
        }
        CloseDesktop(desktop);
        false
    }
}

#[cfg(target_os = "linux")]
pub fn is_locked() -> bool {
    use std::time::Duration;

    use eyes_on_me_core::command::run_command_stdout;

    if let Some(stdout) = run_command_stdout(
        "loginctl",
        &[
            "show-session",
            "auto",
            "--property=LockedHint",
            "--value",
            "--no-legend",
        ],
        Duration::from_secs(2),
    ) {
        return loginctl_reports_locked(&stdout);
    }

    // Only match active locker front-end processes (never persistent screensaver daemons).
    if run_command_stdout(
        "pgrep",
        &["-f", LINUX_ACTIVE_LOCKER_PGREP_PATTERN],
        Duration::from_secs(2),
    )
    .is_some()
    {
        return true;
    }

    const DBUS_SCREENSAVERS: &[(&str, &str, &str)] = &[
        (
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
            "org.freedesktop.ScreenSaver.GetActive",
        ),
        (
            "org.gnome.ScreenSaver",
            "/org/gnome/ScreenSaver",
            "org.gnome.ScreenSaver.GetActive",
        ),
        (
            "org.cinnamon.ScreenSaver",
            "/org/cinnamon/ScreenSaver",
            "org.cinnamon.ScreenSaver.GetActive",
        ),
    ];

    for (dest, path, method) in DBUS_SCREENSAVERS {
        if let Some(stdout) = run_command_stdout(
            "dbus-send",
            &[
                "--session",
                &format!("--dest={dest}"),
                "--type=method_call",
                "--print-reply",
                path,
                method,
            ],
            Duration::from_secs(2),
        ) {
            return parse_dbus_screensaver_active(&stdout);
        }
    }

    false
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub fn is_locked() -> bool {
    false
}

#[cfg(target_os = "linux")]
const LINUX_ACTIVE_LOCKER_PGREP_PATTERN: &str = "^(i3lock|swaylock|hyprlock)( .*)?$";

#[cfg(any(target_os = "linux", test))]
fn loginctl_reports_locked(stdout: &str) -> bool {
    matches!(stdout.trim(), "yes" | "LockedHint=yes")
}

#[cfg(any(target_os = "linux", test))]
fn parse_dbus_screensaver_active(stdout: &str) -> bool {
    stdout.contains("boolean true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_lock_outputs() {
        assert!(loginctl_reports_locked("yes\n"));
        assert!(loginctl_reports_locked("LockedHint=yes"));
        assert!(!loginctl_reports_locked("no"));
        assert!(parse_dbus_screensaver_active("   boolean true\n"));
        assert!(!parse_dbus_screensaver_active("   boolean false\n"));
    }
}
