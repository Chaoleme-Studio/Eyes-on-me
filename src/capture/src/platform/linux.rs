//! Linux X11/Wayland watcher with PATH probing (never spawns no-arg binaries),
//! thread-drained command runner (prevents `swaymsg -t get_tree` pipe deadlock),
//! real lock-screen detection, and activity clock continuity.

use std::env;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use eyes_on_me_core::activity_clock::ActivityClock;
use eyes_on_me_core::browser::{
    SessionStoreCache, build_browser_context, is_browser_app, page_signature,
    stabilize_browser_context,
};
use eyes_on_me_core::command::{command_in_path, run_command_stdout};
use eyes_on_me_core::privacy::{
    PrivacyMode, UnknownUrlFallback, apply_capture_filters, is_system_process,
};
use eyes_on_me_shared::{
    ActivityApp, ActivityEvent, ActivityKind, BrowserContext, Platform, PresenceState,
};
use serde_json::Value;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::idle::IdleMonitor;
use crate::platform::{make_boundary_event, make_event, normalize_app_info, send_activity};
use crate::{CaptureConfig, CaptureMetrics, screen_lock};

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const COMMAND_TIMEOUT: Duration = Duration::from_millis(1200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinuxDesktopSession {
    X11,
    Wayland,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinuxDesktopEnvironment {
    Gnome,
    Kde,
    Sway,
    Hyprland,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LastApp {
    window_id: String,
    pid: Option<u32>,
    page_signature: Option<String>,
}

#[derive(Debug, Clone)]
struct ForegroundApp {
    window_id: String,
    app: ActivityApp,
    window_title: Option<String>,
    source: &'static str,
}

#[derive(Debug, Clone)]
struct LastSentState {
    marker: LastApp,
    app: ActivityApp,
    window_title: Option<String>,
    browser: Option<BrowserContext>,
    presence: PresenceState,
    sent_at: Instant,
    source: &'static str,
    skipped: bool,
}

pub fn run_foreground_watcher(
    config: CaptureConfig,
    recording_enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    metrics: CaptureMetrics,
    tx: mpsc::Sender<ActivityEvent>,
) -> Result<()> {
    let session = current_linux_desktop_session()
        .ok_or_else(|| anyhow!("Linux watcher requires an active X11 or Wayland session"))?;
    let desktop_env = current_linux_desktop_environment();

    match session {
        LinuxDesktopSession::X11 => {
            if !command_in_path("xprop") {
                bail!("Linux X11 watcher requires `xprop` in PATH");
            }
        }
        LinuxDesktopSession::Wayland => {
            if available_wayland_provider(desktop_env).is_none() {
                bail!(
                    "Linux Wayland watcher requires one of gdbus, kdotool, swaymsg, or hyprctl in PATH"
                );
            }
        }
    }

    let heartbeat_interval = Duration::from_secs(config.heartbeat_secs);
    let strict_unknown = config.capture_filters.effective_unknown_url_fallback()
        == UnknownUrlFallback::Anonymize;
    let mut last_sent = None::<LastSentState>;
    let mut last_read_error_at = None::<Instant>;
    let mut idle_monitor = IdleMonitor::new();
    let mut session_cache = SessionStoreCache::new();
    let mut clock = ActivityClock::new(0);
    let mut was_recording = recording_enabled.load(Ordering::Acquire);

    info!(
        session = ?session,
        desktop_env = ?desktop_env,
        provider = available_wayland_provider(desktop_env).unwrap_or("xprop"),
        "Linux foreground watcher started"
    );

    while !stop_flag.load(Ordering::Acquire) {
        let is_recording = recording_enabled.load(Ordering::Acquire);
        if !is_recording {
            if was_recording {
                flush_boundary(
                    &config,
                    &metrics,
                    &tx,
                    &mut last_sent,
                    "system.paused",
                    "Paused",
                    "capture-pause",
                );
            }
            was_recording = false;
            clock.reset(0);
            thread::sleep(POLL_INTERVAL);
            continue;
        }
        was_recording = true;

        if !clock.observe_now(0)
            && last_sent
                .as_ref()
                .is_some_and(|s| !s.skipped && s.presence == PresenceState::Active)
        {
            flush_boundary(
                &config,
                &metrics,
                &tx,
                &mut last_sent,
                "system.gap",
                "Standby / Gap",
                "activity-clock",
            );
        }

        let presence = if screen_lock::is_locked() {
            PresenceState::Locked
        } else if idle_monitor.is_idle(config.idle_timeout_secs) {
            PresenceState::Idle
        } else {
            PresenceState::Active
        };

        let mut current = match current_foreground_app(session, desktop_env) {
            Some(cur) => {
                last_read_error_at = None;
                cur
            }
            None => {
                let now = Instant::now();
                if last_read_error_at
                    .map(|at| now.duration_since(at) >= Duration::from_secs(30))
                    .unwrap_or(true)
                {
                    warn!(session = ?session, desktop_env = ?desktop_env, "cannot read frontmost app on Linux");
                    last_read_error_at = Some(now);
                }
                last_sent
                    .as_ref()
                    .map(previous_as_foreground)
                    .unwrap_or_else(|| synthetic_foreground_app(presence))
            }
        };
        if is_system_process(&current.app.name) {
            current = synthetic_foreground_app(presence);
        }

        let is_browser = is_browser_app(&current.app);
        let browser = stabilize_browser_context(
            build_browser_context(
                &current.app,
                current.window_title.as_deref(),
                None,
                Some(&mut session_cache),
            ),
            last_sent.as_ref().map(|s| s.app.id.as_str()),
            last_sent.as_ref().and_then(|s| s.window_title.as_deref()),
            last_sent.as_ref().and_then(|s| s.browser.as_ref()),
            &current.app,
            current.window_title.as_deref(),
            strict_unknown,
        );

        let filtered = apply_capture_filters(
            &config.capture_filters,
            current.app.clone(),
            current.window_title.clone(),
            browser,
            is_browser,
        );
        let marker = LastApp {
            window_id: current.window_id.clone(),
            pid: filtered.app.pid,
            page_signature: page_signature(
                filtered.browser.as_ref(),
                filtered.window_title.as_deref(),
            ),
        };

        let now = Instant::now();
        if filtered.mode == PrivacyMode::Skip {
            if last_sent
                .as_ref()
                .is_some_and(|s| !s.skipped && s.presence == PresenceState::Active)
            {
                let boundary = make_boundary_event(
                    &config.device_id,
                    &config.agent_name,
                    Platform::Linux,
                    "system.private",
                    "Private",
                    "privacy-skip",
                    PresenceState::Idle,
                );
                let _ = send_activity(&tx, &metrics, boundary);
            }
            last_sent = Some(LastSentState {
                marker,
                app: filtered.app,
                window_title: None,
                browser: None,
                presence,
                sent_at: now,
                source: current.source,
                skipped: true,
            });
            thread::sleep(POLL_INTERVAL);
            continue;
        }

        let marker_changed = last_sent
            .as_ref()
            .map(|s| s.skipped || s.marker != marker)
            .unwrap_or(true);
        let presence_changed = last_sent
            .as_ref()
            .map(|s| s.presence != presence)
            .unwrap_or(true);
        let sample_due = last_sent
            .as_ref()
            .map(|s| now.duration_since(s.sent_at) >= heartbeat_interval)
            .unwrap_or(true);

        if marker_changed || presence_changed || sample_due {
            let kind = if marker_changed {
                ActivityKind::ForegroundChanged
            } else if presence_changed {
                ActivityKind::PresenceChanged
            } else {
                ActivityKind::ActivitySample
            };
            let event = make_event(
                &config.device_id,
                &config.agent_name,
                Platform::Linux,
                current.source,
                kind,
                filtered.app.clone(),
                filtered.window_title.clone(),
                filtered.browser.clone(),
                presence,
            );
            if !send_activity(&tx, &metrics, event) {
                return Ok(());
            }
            last_sent = Some(LastSentState {
                marker,
                app: filtered.app,
                window_title: filtered.window_title,
                browser: filtered.browser,
                presence,
                sent_at: now,
                source: current.source,
                skipped: false,
            });
        }
        thread::sleep(POLL_INTERVAL);
    }

    flush_boundary(
        &config,
        &metrics,
        &tx,
        &mut last_sent,
        "system.stopped",
        "Stopped",
        "capture-stop",
    );
    Ok(())
}

fn flush_boundary(
    config: &CaptureConfig,
    metrics: &CaptureMetrics,
    tx: &mpsc::Sender<ActivityEvent>,
    last_sent: &mut Option<LastSentState>,
    id: &str,
    name: &str,
    source: &str,
) {
    if last_sent
        .as_ref()
        .is_some_and(|s| !s.skipped && s.presence == PresenceState::Active)
    {
        let event = make_boundary_event(
            &config.device_id,
            &config.agent_name,
            Platform::Linux,
            id,
            name,
            source,
            PresenceState::Idle,
        );
        let _ = send_activity(tx, metrics, event);
    }
    *last_sent = None;
}

fn current_foreground_app(
    session: LinuxDesktopSession,
    desktop_env: LinuxDesktopEnvironment,
) -> Option<ForegroundApp> {
    match session {
        LinuxDesktopSession::X11 => current_foreground_app_x11(),
        LinuxDesktopSession::Wayland => current_foreground_app_wayland(desktop_env),
    }
}

fn current_foreground_app_x11() -> Option<ForegroundApp> {
    let window_id = run_command_stdout("xprop", &["-root", "_NET_ACTIVE_WINDOW"], COMMAND_TIMEOUT)?
        .split('#')
        .nth(1)?
        .trim()
        .to_string();
    if window_id.is_empty() || window_id == "0x0" {
        return None;
    }
    let title = run_command_stdout(
        "xprop",
        &["-id", &window_id, "_NET_WM_NAME", "WM_NAME"],
        COMMAND_TIMEOUT,
    )
    .and_then(|out| out.lines().find_map(quoted_value));
    let pid = run_command_stdout("xprop", &["-id", &window_id, "_NET_WM_PID"], COMMAND_TIMEOUT)
        .and_then(|out| out.split('=').nth(1)?.trim().parse::<u32>().ok());

    let (app_id, app_name, pid) = if let Some(pid) = pid {
        let app_id = process_commandline(pid)
            .or_else(|| process_name(pid))
            .unwrap_or_else(|| format!("pid:{pid}"));
        let app_name = process_name(pid).unwrap_or_else(|| fallback_name(&app_id));
        (app_id, app_name, Some(pid))
    } else {
        let class = run_command_stdout("xprop", &["-id", &window_id, "WM_CLASS"], COMMAND_TIMEOUT)
            .and_then(|out| parse_wm_class(&out))?;
        (class.clone(), fallback_name(&class), None)
    };

    Some(ForegroundApp {
        window_id,
        app: normalize_app_info(ActivityApp {
            id: app_id,
            name: app_name,
            title: title.clone(),
            pid,
        }),
        window_title: title,
        source: "xprop",
    })
}

fn current_foreground_app_wayland(desktop_env: LinuxDesktopEnvironment) -> Option<ForegroundApp> {
    let providers: &[fn() -> Option<ForegroundApp>] = match desktop_env {
        LinuxDesktopEnvironment::Gnome => &[
            wayland_gnome,
            wayland_sway,
            wayland_hyprland,
            wayland_kde,
        ],
        LinuxDesktopEnvironment::Kde => &[
            wayland_kde,
            wayland_gnome,
            wayland_sway,
            wayland_hyprland,
        ],
        LinuxDesktopEnvironment::Sway => &[
            wayland_sway,
            wayland_hyprland,
            wayland_gnome,
            wayland_kde,
        ],
        _ => &[
            wayland_hyprland,
            wayland_sway,
            wayland_gnome,
            wayland_kde,
        ],
    };
    providers.iter().find_map(|p| p())
}

fn wayland_gnome() -> Option<ForegroundApp> {
    let output = run_command_stdout(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.gnome.Shell",
            "--object-path",
            "/org/gnome/shell/extensions/FocusedWindow",
            "--method",
            "org.gnome.shell.extensions.FocusedWindow.Get",
        ],
        COMMAND_TIMEOUT,
    )?;
    let start = output.find('{')?;
    let end = output.rfind('}')?;
    let value: Value = serde_json::from_str(&output[start..=end]).ok()?;
    let title = value.get("title")?.as_str()?.trim();
    let app_name = value
        .get("wm_class")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| value.get("wm_class_instance").and_then(Value::as_str))?;
    let pid = value
        .get("pid")
        .and_then(Value::as_i64)
        .filter(|&p| p > 0)
        .and_then(|p| u32::try_from(p).ok());
    build_wayland_foreground(None, title, app_name, pid, "gdbus")
}

fn wayland_kde() -> Option<ForegroundApp> {
    let window_id = run_command_stdout("kdotool", &["getactivewindow"], COMMAND_TIMEOUT)?;
    let title = run_command_stdout("kdotool", &["getwindowname", &window_id], COMMAND_TIMEOUT)?;
    let class = run_command_stdout(
        "kdotool",
        &["getwindowclassname", &window_id],
        COMMAND_TIMEOUT,
    )?;
    let pid = run_command_stdout("kdotool", &["getwindowpid", &window_id], COMMAND_TIMEOUT)
        .and_then(|s| s.parse::<u32>().ok());
    build_wayland_foreground(Some(window_id), &title, &class, pid, "kdotool")
}

fn wayland_sway() -> Option<ForegroundApp> {
    let output = run_command_stdout("swaymsg", &["-t", "get_tree", "-r"], COMMAND_TIMEOUT)?;
    let tree: Value = serde_json::from_str(&output).ok()?;
    let focused = find_focused_sway_node(&tree)?;
    let title = focused.get("name")?.as_str()?;
    let app_name = focused
        .get("app_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            focused
                .get("window_properties")
                .and_then(|v| v.get("class"))
                .and_then(Value::as_str)
        })?;
    let pid = focused
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    build_wayland_foreground(None, title, app_name, pid, "swaymsg")
}

fn wayland_hyprland() -> Option<ForegroundApp> {
    let output = run_command_stdout("hyprctl", &["activewindow", "-j"], COMMAND_TIMEOUT)?;
    let value: Value = serde_json::from_str(&output).ok()?;
    let title = value.get("title")?.as_str()?;
    let app_name = value.get("class")?.as_str()?;
    let pid = value
        .get("pid")
        .and_then(Value::as_i64)
        .filter(|&p| p > 0)
        .and_then(|p| u32::try_from(p).ok());
    build_wayland_foreground(None, title, app_name, pid, "hyprctl")
}

fn build_wayland_foreground(
    window_id: Option<String>,
    window_title: &str,
    raw_app_name: &str,
    pid: Option<u32>,
    source: &'static str,
) -> Option<ForegroundApp> {
    let title = window_title.trim();
    let raw_app = raw_app_name.trim();
    if title.is_empty() || raw_app.is_empty() {
        return None;
    }
    let app_id = pid
        .and_then(process_commandline)
        .or_else(|| pid.and_then(process_name))
        .unwrap_or_else(|| raw_app.to_string());
    let app_name = pid
        .and_then(process_name)
        .unwrap_or_else(|| raw_app.to_string());
    Some(ForegroundApp {
        window_id: window_id.unwrap_or_else(|| {
            format!(
                "{source}:{}:{raw_app}:{title}",
                pid.map(|p| p.to_string()).unwrap_or_else(|| "none".into())
            )
        }),
        app: normalize_app_info(ActivityApp {
            id: app_id,
            name: app_name,
            title: Some(title.to_string()),
            pid,
        }),
        window_title: Some(title.to_string()),
        source,
    })
}

fn find_focused_sway_node(value: &Value) -> Option<&Value> {
    if value.get("focused").and_then(Value::as_bool).unwrap_or(false)
        && (value.get("pid").is_some() || value.get("app_id").is_some())
    {
        return Some(value);
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(nodes) = value.get(key).and_then(Value::as_array) {
            for node in nodes {
                if let Some(found) = find_focused_sway_node(node) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn available_wayland_provider(desktop_env: LinuxDesktopEnvironment) -> Option<&'static str> {
    let order: &[&str] = match desktop_env {
        LinuxDesktopEnvironment::Gnome => &["gdbus", "swaymsg", "hyprctl", "kdotool"],
        LinuxDesktopEnvironment::Kde => &["kdotool", "gdbus", "swaymsg", "hyprctl"],
        LinuxDesktopEnvironment::Sway => &["swaymsg", "hyprctl", "gdbus", "kdotool"],
        _ => &["hyprctl", "swaymsg", "gdbus", "kdotool"],
    };
    order.iter().copied().find(|cmd| command_in_path(cmd))
}

fn current_linux_desktop_session() -> Option<LinuxDesktopSession> {
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        Some(LinuxDesktopSession::Wayland)
    } else if env::var_os("DISPLAY").is_some() {
        Some(LinuxDesktopSession::X11)
    } else {
        None
    }
}

fn current_linux_desktop_environment() -> LinuxDesktopEnvironment {
    let value = env::var("XDG_CURRENT_DESKTOP")
        .or_else(|_| env::var("DESKTOP_SESSION"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if value.contains("gnome") {
        LinuxDesktopEnvironment::Gnome
    } else if value.contains("kde") || value.contains("plasma") {
        LinuxDesktopEnvironment::Kde
    } else if value.contains("sway") {
        LinuxDesktopEnvironment::Sway
    } else if value.contains("hypr") {
        LinuxDesktopEnvironment::Hyprland
    } else {
        LinuxDesktopEnvironment::Unknown
    }
}

fn previous_as_foreground(previous: &LastSentState) -> ForegroundApp {
    ForegroundApp {
        window_id: previous.marker.window_id.clone(),
        app: previous.app.clone(),
        window_title: previous.window_title.clone(),
        source: previous.source,
    }
}

fn synthetic_foreground_app(presence: PresenceState) -> ForegroundApp {
    let (id, name) = match presence {
        PresenceState::Locked => ("system.locked", "Locked Screen"),
        PresenceState::Idle => ("system.idle", "Idle"),
        PresenceState::Active => ("system.unknown", "Unknown"),
    };
    ForegroundApp {
        window_id: id.to_string(),
        app: ActivityApp {
            id: id.to_string(),
            name: name.to_string(),
            title: Some(name.to_string()),
            pid: None,
        },
        window_title: None,
        source: "linux-monitor",
    }
}

fn quoted_value(line: &str) -> Option<String> {
    let start = line.find('"')?;
    let end = line.rfind('"')?;
    (end > start)
        .then(|| line[start + 1..end].trim().replace("\\\"", "\""))
        .filter(|s| !s.is_empty())
}

fn parse_wm_class(output: &str) -> Option<String> {
    let parts: Vec<&str> = output.split('"').collect();
    if parts.len() >= 4 {
        Some(parts[3].to_string())
    } else if parts.len() >= 2 {
        Some(parts[1].to_string())
    } else {
        None
    }
}

fn process_commandline(pid: u32) -> Option<String> {
    let output = run_command_stdout("ps", &["-p", &pid.to_string(), "-o", "args="], COMMAND_TIMEOUT)?;
    output
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().next())
        .map(str::to_string)
}

fn process_name(pid: u32) -> Option<String> {
    let output = run_command_stdout("ps", &["-p", &pid.to_string(), "-o", "comm="], COMMAND_TIMEOUT)?;
    output
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(fallback_name)
}

fn fallback_name(value: &str) -> String {
    Path::new(value)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(value)
        .to_string()
}
