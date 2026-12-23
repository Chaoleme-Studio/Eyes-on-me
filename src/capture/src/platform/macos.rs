use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use block2::RcBlock;
use eyes_on_me_core::activity_clock::ActivityClock;
use eyes_on_me_core::browser::{
    NativeBrowserPage, SessionStoreCache, build_browser_context, is_browser_app, page_signature,
    stabilize_browser_context,
};
use eyes_on_me_core::privacy::{
    CaptureFilters, PrivacyMode, UnknownUrlFallback, apply_capture_filters, is_system_process,
};
use eyes_on_me_shared::{
    ActivityApp, ActivityEvent, ActivityKind, BrowserContext, Platform, PresenceState,
};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSNotification, NSRunLoop};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::idle::IdleMonitor;
use crate::platform::macos_native::{
    AccessibilityEventMonitor, log_accessibility_status, read_window_snapshot,
};
use crate::platform::{make_boundary_event, make_event, normalize_app_info, send_activity};
use crate::{CaptureConfig, CaptureMetrics, screen_lock};

const PRESENCE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
const AX_EVENT_COALESCE_INTERVAL: Duration = Duration::from_millis(500);
const RUN_LOOP_SLICE_SECS: f64 = 0.2;
const LOG_THROTTLE_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LastApp {
    bundle_id: String,
    pid: Option<u32>,
    page_signature: Option<String>,
}

#[derive(Debug, Clone)]
struct ForegroundApp {
    app: ActivityApp,
    window_title: Option<String>,
    native_browser_page: Option<NativeBrowserPage>,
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
    let heartbeat_interval = Duration::from_secs(config.heartbeat_secs);
    let tab_fallback_interval = Duration::from_secs(config.tab_fallback_secs);
    let strict_unknown = config.capture_filters.effective_unknown_url_fallback()
        == UnknownUrlFallback::Anonymize;

    let mut last_sent = None::<LastSentState>;
    let mut last_read_error_at = None::<Instant>;
    let mut accessibility_monitor = AccessibilityEventMonitor::new();
    let mut idle_monitor = IdleMonitor::new();
    let mut session_cache = SessionStoreCache::new();
    let mut clock = ActivityClock::new(0);
    let workspace_event_pending = Arc::new(AtomicBool::new(true));

    log_accessibility_status();

    autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let notification_center = workspace.notificationCenter();

        let block_pending = Arc::clone(&workspace_event_pending);
        let observer = RcBlock::new(move |_notification: NonNull<NSNotification>| {
            block_pending.store(true, Ordering::Release);
        });
        let observer_token = unsafe {
            notification_center.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceDidActivateApplicationNotification),
                None,
                None,
                &observer,
            )
        };

        info!(
            tab_fallback_secs = tab_fallback_interval.as_secs(),
            heartbeat_secs = heartbeat_interval.as_secs(),
            "macOS native foreground watcher started"
        );

        let run_loop = NSRunLoop::currentRunLoop();
        let mut presence = current_presence(&mut idle_monitor, config.idle_timeout_secs);
        let mut next_presence_check = Instant::now();
        let mut next_fallback = Instant::now();
        let mut accessibility_event_deferred = false;
        let mut last_accessibility_sample_at = None::<Instant>;
        let mut was_recording = recording_enabled.load(Ordering::Acquire);

        while !stop_flag.load(Ordering::Acquire) {
            let until = NSDate::dateWithTimeIntervalSinceNow(RUN_LOOP_SLICE_SECS);
            let mode = unsafe { NSDefaultRunLoopMode };
            let _ = run_loop.runMode_beforeDate(mode, &until);

            if stop_flag.load(Ordering::Acquire) {
                break;
            }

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
                        PresenceState::Idle,
                    );
                    accessibility_monitor.bind(None);
                }
                was_recording = false;
                clock.reset(0);
                continue;
            }
            if !was_recording {
                workspace_event_pending.store(true, Ordering::Release);
                clock.reset(0);
            }
            was_recording = true;

            let now = Instant::now();
            let continuous = clock.observe_now(0);
            if !continuous && last_sent.as_ref().is_some_and(|s| s.presence == PresenceState::Active) {
                flush_boundary(
                    &config,
                    &metrics,
                    &tx,
                    &mut last_sent,
                    "system.gap",
                    "Standby / Gap",
                    "activity-clock",
                    PresenceState::Idle,
                );
                workspace_event_pending.store(true, Ordering::Release);
            }

            let workspace_changed = workspace_event_pending.swap(false, Ordering::AcqRel);
            accessibility_event_deferred |= accessibility_monitor.take_event();
            let accessibility_event_due = accessibility_event_deferred
                && last_accessibility_sample_at
                    .map(|sampled_at| now.duration_since(sampled_at) >= AX_EVENT_COALESCE_INTERVAL)
                    .unwrap_or(true);
            let mut should_sample = workspace_changed || accessibility_event_due;

            if now >= next_presence_check {
                let next_presence = current_presence(&mut idle_monitor, config.idle_timeout_secs);
                should_sample |= next_presence != presence;
                presence = next_presence;
                next_presence_check = now + PRESENCE_CHECK_INTERVAL;
            }

            let heartbeat_due = last_sent
                .as_ref()
                .map(|state| now.duration_since(state.sent_at) >= heartbeat_interval)
                .unwrap_or(true);
            let fallback_due = now >= next_fallback;
            should_sample |= heartbeat_due || fallback_due;

            if !should_sample {
                continue;
            }

            if accessibility_event_due {
                accessibility_event_deferred = false;
                last_accessibility_sample_at = Some(now);
            }

            let foreground_pid = emit_sample(
                &config.device_id,
                &config.agent_name,
                &config.capture_filters,
                heartbeat_interval,
                strict_unknown,
                &metrics,
                &tx,
                &mut last_sent,
                &mut last_read_error_at,
                &mut session_cache,
                presence,
            );
            accessibility_monitor.bind(foreground_pid);

            let fallback_interval = if last_sent
                .as_ref()
                .map(|state| needs_tab_fallback(&state.app))
                .unwrap_or(false)
            {
                tab_fallback_interval
            } else {
                heartbeat_interval
            };
            next_fallback = Instant::now() + fallback_interval;
        }

        // Flush boundary event on graceful stop so last app isn't credited an extra 120s.
        flush_boundary(
            &config,
            &metrics,
            &tx,
            &mut last_sent,
            "system.stopped",
            "Stopped",
            "capture-stop",
            PresenceState::Idle,
        );
        accessibility_monitor.bind(None);
        unsafe {
            notification_center.removeObserver((*observer_token).as_ref());
        }
        info!("macOS native foreground watcher stopped cleanly");
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
fn flush_boundary(
    config: &CaptureConfig,
    metrics: &CaptureMetrics,
    tx: &mpsc::Sender<ActivityEvent>,
    last_sent: &mut Option<LastSentState>,
    id: &str,
    name: &str,
    source: &str,
    presence: PresenceState,
) {
    if last_sent
        .as_ref()
        .is_some_and(|s| !s.skipped && s.presence == PresenceState::Active)
    {
        let event = make_boundary_event(
            &config.device_id,
            &config.agent_name,
            Platform::Macos,
            id,
            name,
            source,
            presence,
        );
        let _ = send_activity(tx, metrics, event);
    }
    *last_sent = None;
}

#[allow(clippy::too_many_arguments)]
fn emit_sample(
    device_id: &str,
    agent_name: &str,
    capture_filters: &CaptureFilters,
    heartbeat_interval: Duration,
    strict_unknown: bool,
    metrics: &CaptureMetrics,
    tx: &mpsc::Sender<ActivityEvent>,
    last_sent: &mut Option<LastSentState>,
    last_read_error_at: &mut Option<Instant>,
    session_cache: &mut SessionStoreCache,
    presence: PresenceState,
) -> Option<i32> {
    let previous = last_sent.clone();
    let now = Instant::now();

    let mut current = match current_foreground_app() {
        Some(current) => {
            *last_read_error_at = None;
            current
        }
        None => {
            throttle_read_error(last_read_error_at);
            previous
                .as_ref()
                .map(previous_as_foreground)
                .unwrap_or_else(|| synthetic_foreground_app(presence))
        }
    };
    let observer_pid = current.app.pid.and_then(|pid| i32::try_from(pid).ok());

    if is_system_process(&current.app.name) {
        current = synthetic_foreground_app(presence);
    }

    let is_browser = is_browser_app(&current.app);
    let app_changed = previous
        .as_ref()
        .map(|state| state.app.id != current.app.id || state.app.pid != current.app.pid)
        .unwrap_or(true);
    let browser = if app_changed || is_browser {
        stabilize_browser_context(
            build_browser_context(
                &current.app,
                current.window_title.as_deref(),
                current.native_browser_page.clone(),
                Some(session_cache),
            ),
            previous.as_ref().map(|s| s.app.id.as_str()),
            previous.as_ref().and_then(|s| s.window_title.as_deref()),
            previous.as_ref().and_then(|s| s.browser.as_ref()),
            &current.app,
            current.window_title.as_deref(),
            strict_unknown,
        )
    } else {
        previous.as_ref().and_then(|state| state.browser.clone())
    };

    let filtered = apply_capture_filters(
        capture_filters,
        current.app.clone(),
        current.window_title.clone(),
        browser,
        is_browser,
    );
    let marker = LastApp {
        bundle_id: filtered.app.id.clone(),
        pid: filtered.app.pid,
        page_signature: page_signature(filtered.browser.as_ref(), filtered.window_title.as_deref()),
    };

    if filtered.mode == PrivacyMode::Skip {
        // Emit a single privacy-safe boundary event when transitioning from an active
        // recorded app into a skipped app so the previous app isn't credited extra time.
        if previous
            .as_ref()
            .is_some_and(|s| !s.skipped && s.presence == PresenceState::Active)
        {
            let boundary = make_boundary_event(
                device_id,
                agent_name,
                Platform::Macos,
                "system.private",
                "Private",
                "privacy-skip",
                PresenceState::Idle,
            );
            let _ = send_activity(tx, metrics, boundary);
        }
        *last_sent = Some(LastSentState {
            marker,
            app: filtered.app,
            window_title: None,
            browser: None,
            presence,
            sent_at: now,
            source: current.source,
            skipped: true,
        });
        return observer_pid;
    }

    let marker_changed = previous
        .as_ref()
        .map(|state| state.skipped || state.marker != marker)
        .unwrap_or(true);
    let presence_changed = previous
        .as_ref()
        .map(|state| state.presence != presence)
        .unwrap_or(true);
    let heartbeat_due = previous
        .as_ref()
        .map(|state| now.duration_since(state.sent_at) >= heartbeat_interval)
        .unwrap_or(true);
    if !(marker_changed || presence_changed || heartbeat_due) {
        return observer_pid;
    }

    let kind = if marker_changed {
        ActivityKind::ForegroundChanged
    } else if presence_changed {
        ActivityKind::PresenceChanged
    } else {
        ActivityKind::ActivitySample
    };

    let event = make_event(
        device_id,
        agent_name,
        Platform::Macos,
        current.source,
        kind,
        filtered.app.clone(),
        filtered.window_title.clone(),
        filtered.browser.clone(),
        presence,
    );
    if !send_activity(tx, metrics, event) {
        return observer_pid;
    }

    *last_sent = Some(LastSentState {
        marker,
        app: filtered.app,
        window_title: filtered.window_title,
        browser: filtered.browser,
        presence,
        sent_at: now,
        source: current.source,
        skipped: false,
    });
    observer_pid
}

fn current_presence(idle_monitor: &mut IdleMonitor, idle_timeout_secs: u64) -> PresenceState {
    if screen_lock::is_locked() {
        PresenceState::Locked
    } else if idle_monitor.is_idle(idle_timeout_secs) {
        PresenceState::Idle
    } else {
        PresenceState::Active
    }
}

fn throttle_read_error(last_read_error_at: &mut Option<Instant>) {
    let now = Instant::now();
    let should_log = last_read_error_at
        .map(|at| now.duration_since(at) >= LOG_THROTTLE_INTERVAL)
        .unwrap_or(true);
    if should_log {
        warn!("cannot read frontmost app on macOS");
        *last_read_error_at = Some(now);
    }
}

fn current_foreground_app() -> Option<ForegroundApp> {
    autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let app = workspace.frontmostApplication()?;
        let pid = app.processIdentifier();
        if pid <= 0 {
            return None;
        }

        let app_info = app_from_running_app(&app, pid);
        let is_browser = is_browser_app(&app_info);
        let native = read_window_snapshot(pid, is_browser);
        let window_title = normalize_window_title(&app_info, native.window_title);
        let native_browser_page = is_browser.then(|| NativeBrowserPage {
            page_title: None,
            url: native.browser_url.clone(),
            source: native.source,
            confidence: if native.browser_url.is_some() {
                0.96
            } else {
                0.42
            },
        });

        Some(ForegroundApp {
            app: app_info,
            window_title,
            native_browser_page,
            source: native.source,
        })
    })
}

fn app_from_running_app(app: &NSRunningApplication, pid: i32) -> ActivityApp {
    let bundle_id = app
        .bundleIdentifier()
        .map(|id| id.to_string())
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| format!("pid:{pid}"));
    let name = app
        .localizedName()
        .map(|name| name.to_string())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| bundle_id.clone());

    normalize_app_info(ActivityApp {
        id: bundle_id,
        name: name.clone(),
        title: Some(name),
        pid: u32::try_from(pid).ok(),
    })
}

fn needs_tab_fallback(app: &ActivityApp) -> bool {
    is_browser_app(app) || is_terminal_app(app)
}

fn is_terminal_app(app: &ActivityApp) -> bool {
    let id = app.id.to_ascii_lowercase();
    if [
        "com.apple.terminal",
        "com.googlecode.iterm2",
        "dev.warp.warp-stable",
        "com.github.wez.wezterm",
        "net.kovidgoyal.kitty",
        "org.alacritty",
        "org.tabby",
    ]
    .iter()
    .any(|candidate| id == *candidate)
    {
        return true;
    }
    let name = app.name.to_ascii_lowercase();
    [
        "terminal",
        "iterm",
        "warp",
        "wezterm",
        "kitty",
        "alacritty",
        "tabby",
        "终端",
    ]
    .iter()
    .any(|candidate| name.contains(candidate))
}

fn normalize_window_title(app: &ActivityApp, title: Option<String>) -> Option<String> {
    let title = title?;
    if !is_terminal_app(app) {
        return Some(title);
    }
    let without_spinner: String = title
        .chars()
        .filter(|character| !matches!(*character, '\u{2800}'..='\u{28ff}'))
        .collect();
    let collapsed = without_spinner
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let without_dimensions = [" — ", " - ", " | "]
        .into_iter()
        .find_map(|separator| {
            let (head, suffix) = collapsed.rsplit_once(separator)?;
            terminal_dimensions(suffix).then(|| head.to_string())
        })
        .unwrap_or(collapsed);
    let normalized = without_dimensions.trim();
    (!normalized.is_empty()).then(|| normalized.to_string())
}

fn terminal_dimensions(value: &str) -> bool {
    let value = value.trim();
    let Some((columns, rows)) = value.split_once('×').or_else(|| value.split_once('x')) else {
        return false;
    };
    !columns.is_empty()
        && !rows.is_empty()
        && columns.chars().all(|c| c.is_ascii_digit())
        && rows.chars().all(|c| c.is_ascii_digit())
}

fn previous_as_foreground(previous: &LastSentState) -> ForegroundApp {
    ForegroundApp {
        app: previous.app.clone(),
        window_title: previous.window_title.clone(),
        native_browser_page: previous.browser.as_ref().map(|browser| NativeBrowserPage {
            page_title: browser.page_title.clone(),
            url: browser.url.clone(),
            source: "cached",
            confidence: browser.confidence,
        }),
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
        app: ActivityApp {
            id: id.to_string(),
            name: name.to_string(),
            title: Some(name.to_string()),
            pid: None,
        },
        window_title: None,
        native_browser_page: None,
        source: "macos-native",
    }
}
