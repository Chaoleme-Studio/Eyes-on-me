//! Windows polling watcher with bounded native UIA URL cache (no 1s PowerShell storm),
//! non-destructive lock check, activity clock continuity, and clean stop/boundary flushing.

use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use eyes_on_me_core::activity_clock::ActivityClock;
use eyes_on_me_core::browser::{
    NativeBrowserPage, build_browser_context, is_browser_app, normalize_possible_url,
    page_signature, stabilize_browser_context,
};
use eyes_on_me_core::privacy::{
    CaptureFilters, PrivacyMode, UnknownUrlFallback, apply_capture_filters, is_system_process,
};
use eyes_on_me_shared::{
    ActivityApp, ActivityEvent, ActivityKind, BrowserContext, Platform, PresenceState,
};
use tokio::sync::mpsc;
use tracing::info;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};

use crate::idle::IdleMonitor;
use crate::platform::{make_boundary_event, make_event, normalize_app_info, send_activity};
use crate::{CaptureConfig, CaptureMetrics, screen_lock};

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const URL_CACHE_TTL: Duration = Duration::from_secs(4);
const URL_CACHE_TTL_SAME_TITLE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LastApp {
    process_path: String,
    pid: Option<u32>,
    page_signature: Option<String>,
}

#[derive(Debug, Clone)]
struct ForegroundApp {
    app: ActivityApp,
    window_title: Option<String>,
    hwnd: isize,
}

#[derive(Debug, Clone)]
struct LastSentState {
    marker: LastApp,
    app: ActivityApp,
    window_title: Option<String>,
    browser: Option<BrowserContext>,
    presence: PresenceState,
    sent_at: Instant,
    skipped: bool,
}

struct WindowsUrlCache {
    automation: Option<uiautomation::UIAutomation>,
    last_hwnd: isize,
    last_title: Option<String>,
    last_url: Option<String>,
    cached_at: Option<Instant>,
}

impl WindowsUrlCache {
    fn new() -> Self {
        Self {
            automation: uiautomation::UIAutomation::new().ok(),
            last_hwnd: 0,
            last_title: None,
            last_url: None,
            cached_at: None,
        }
    }

    fn read_url(&mut self, hwnd: isize, window_title: Option<&str>) -> Option<String> {
        if hwnd == 0 {
            return None;
        }
        let now = Instant::now();
        let same_hwnd = self.last_hwnd == hwnd;
        let same_title = self.last_title.as_deref() == window_title;
        let ttl = if same_title {
            URL_CACHE_TTL_SAME_TITLE
        } else {
            URL_CACHE_TTL
        };
        if same_hwnd
            && same_title
            && self
                .cached_at
                .is_some_and(|at| now.duration_since(at) < ttl)
        {
            return self.last_url.clone();
        }

        let url = self.probe_uia(hwnd);
        self.last_hwnd = hwnd;
        self.last_title = window_title.map(str::to_string);
        self.last_url = url.clone();
        self.cached_at = Some(now);
        url
    }

    fn probe_uia(&mut self, hwnd: isize) -> Option<String> {
        use uiautomation::patterns::{UILegacyIAccessiblePattern, UIValuePattern};
        use uiautomation::types::{ControlType, Handle};

        if self.automation.is_none() {
            self.automation = uiautomation::UIAutomation::new().ok();
        }
        let automation = self.automation.as_ref()?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let window = automation.element_from_handle(Handle::from(hwnd)).ok()?;
            let mut best: Option<(i32, String)> = None;
            let edits = automation
                .create_matcher()
                .from(window)
                .control_type(ControlType::Edit)
                .depth(12)
                .timeout(250)
                .find_all()
                .ok()?;

            for edit in edits {
                let name = edit.get_name().unwrap_or_default();
                let class_name = edit.get_classname().unwrap_or_default();
                let name_lower = name.to_lowercase();
                let class_lower = class_name.to_lowercase();
                let address_like = name_lower.contains("address")
                    || name_lower.contains("地址")
                    || name_lower.contains("location")
                    || name_lower.contains("omnibox")
                    || class_lower.contains("omnibox")
                    || class_lower.contains("address");
                if !address_like {
                    continue;
                }
                let mut candidates = Vec::new();
                if let Ok(vp) = edit.get_pattern::<UIValuePattern>()
                    && let Ok(v) = vp.get_value()
                {
                    candidates.push(v);
                }
                if let Ok(lp) = edit.get_pattern::<UILegacyIAccessiblePattern>()
                    && let Ok(v) = lp.get_value()
                {
                    candidates.push(v);
                }
                for raw in candidates {
                    if let Some(url) = normalize_possible_url(&raw) {
                        let score = if raw.starts_with("http://") || raw.starts_with("https://") {
                            95
                        } else {
                            80
                        };
                        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                            best = Some((score, url));
                        }
                    }
                }
            }
            best.map(|(_, url)| url)
        }));
        result.unwrap_or(None)
    }
}

pub fn run_foreground_watcher(
    config: CaptureConfig,
    recording_enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    metrics: CaptureMetrics,
    tx: mpsc::Sender<ActivityEvent>,
) -> Result<()> {
    let heartbeat_interval = Duration::from_secs(config.heartbeat_secs);
    let strict_unknown = config.capture_filters.effective_unknown_url_fallback()
        == UnknownUrlFallback::Anonymize;
    let mut last_sent: Option<LastSentState> = None;
    let mut idle_monitor = IdleMonitor::new();
    let mut url_cache = WindowsUrlCache::new();
    let mut clock = ActivityClock::new(0);
    let mut was_recording = recording_enabled.load(Ordering::Acquire);

    info!("Windows foreground watcher started (native UIA cache, no PowerShell polling)");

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

        emit_sample(
            &config,
            heartbeat_interval,
            strict_unknown,
            &metrics,
            &tx,
            &mut last_sent,
            &mut idle_monitor,
            &mut url_cache,
        );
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
            Platform::Windows,
            id,
            name,
            source,
            PresenceState::Idle,
        );
        let _ = send_activity(tx, metrics, event);
    }
    *last_sent = None;
}

#[allow(clippy::too_many_arguments)]
fn emit_sample(
    config: &CaptureConfig,
    heartbeat_interval: Duration,
    strict_unknown: bool,
    metrics: &CaptureMetrics,
    tx: &mpsc::Sender<ActivityEvent>,
    last_sent: &mut Option<LastSentState>,
    idle_monitor: &mut IdleMonitor,
    url_cache: &mut WindowsUrlCache,
) {
    let presence = if screen_lock::is_locked() {
        PresenceState::Locked
    } else if idle_monitor.is_idle(config.idle_timeout_secs) {
        PresenceState::Idle
    } else {
        PresenceState::Active
    };

    let mut current = current_foreground_app()
        .or_else(|| last_sent.as_ref().map(previous_as_foreground))
        .unwrap_or_else(|| synthetic_foreground_app(presence));
    if is_system_process(&current.app.name) {
        current = synthetic_foreground_app(presence);
    }

    let is_browser = is_browser_app(&current.app);
    let native_page = is_browser.then(|| {
        let url = url_cache.read_url(current.hwnd, current.window_title.as_deref());
        let confidence = if url.is_some() { 0.95 } else { 0.42 };
        NativeBrowserPage {
            page_title: None,
            url,
            source: "uiautomation",
            confidence,
        }
    });

    let browser = stabilize_browser_context(
        build_browser_context(
            &current.app,
            current.window_title.as_deref(),
            native_page,
            None,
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
        process_path: filtered.app.id.clone(),
        pid: filtered.app.pid,
        page_signature: page_signature(filtered.browser.as_ref(), filtered.window_title.as_deref()),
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
                Platform::Windows,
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
            skipped: true,
        });
        return;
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
    if !(marker_changed || presence_changed || sample_due) {
        return;
    }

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
        Platform::Windows,
        "win32-uia",
        kind,
        filtered.app.clone(),
        filtered.window_title.clone(),
        filtered.browser.clone(),
        presence,
    );
    if !send_activity(tx, metrics, event) {
        return;
    }
    *last_sent = Some(LastSentState {
        marker,
        app: filtered.app,
        window_title: filtered.window_title,
        browser: filtered.browser,
        presence,
        sent_at: now,
        skipped: false,
    });
}

fn current_foreground_app() -> Option<ForegroundApp> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let pid = process_id_from_hwnd(hwnd)?;
    let path = process_path(pid).unwrap_or_else(|| format!("pid:{pid}"));
    let app_name = Path::new(&path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("pid-{pid}"));
    let title = window_title(hwnd);
    Some(ForegroundApp {
        app: normalize_app_info(ActivityApp {
            id: path,
            name: app_name,
            title: title.clone(),
            pid: Some(pid),
        }),
        window_title: title,
        hwnd: hwnd as isize,
    })
}

fn previous_as_foreground(previous: &LastSentState) -> ForegroundApp {
    ForegroundApp {
        app: previous.app.clone(),
        window_title: previous.window_title.clone(),
        hwnd: 0,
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
        hwnd: 0,
    }
}

fn process_id_from_hwnd(hwnd: HWND) -> Option<u32> {
    let mut pid = 0_u32;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    (pid != 0).then_some(pid)
}

fn process_path(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let path = query_process_image_name(handle);
    let _ = unsafe { CloseHandle(handle) };
    path
}

fn query_process_image_name(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0_u16; 32768];
    let mut len = buffer.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) };
    (ok != 0 && len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

fn window_title(hwnd: HWND) -> Option<String> {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return None;
    }
    let mut buffer = vec![0_u16; len as usize + 1];
    let written = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if written <= 0 {
        return None;
    }
    let raw = String::from_utf16_lossy(&buffer[..written as usize]);
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}
