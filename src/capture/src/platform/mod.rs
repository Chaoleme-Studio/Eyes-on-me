use std::{
    sync::atomic::Ordering,
    thread,
    time::Duration,
};

use eyes_on_me_shared::{ActivityApp, ActivityEvent, ActivityKind, BrowserContext, Platform, PresenceState};
use time::OffsetDateTime;
use tokio::sync::mpsc::{self, error::TrySendError};
use tracing::warn;
use uuid::Uuid;

use crate::CaptureMetrics;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod macos_native;
#[cfg(target_os = "windows")]
pub mod windows;
#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "macos")]
pub use macos::run_foreground_watcher;
#[cfg(target_os = "windows")]
pub use windows::run_foreground_watcher;
#[cfg(target_os = "linux")]
pub use linux::run_foreground_watcher;

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub fn run_foreground_watcher(
    _config: crate::CaptureConfig,
    _recording_enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _stop_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _metrics: CaptureMetrics,
    _tx: mpsc::Sender<ActivityEvent>,
) -> anyhow::Result<()> {
    anyhow::bail!("foreground watcher is not implemented for this platform")
}

#[cfg(not(test))]
const CHANNEL_BACKPRESSURE_RETRY: Duration = Duration::from_millis(150);
#[cfg(test)]
const CHANNEL_BACKPRESSURE_RETRY: Duration = Duration::from_millis(1);
#[cfg(not(test))]
const CHANNEL_BACKPRESSURE_MAX_RETRIES: u32 = 15;
#[cfg(test)]
const CHANNEL_BACKPRESSURE_MAX_RETRIES: u32 = 2;

pub fn send_activity(
    tx: &mpsc::Sender<ActivityEvent>,
    metrics: &CaptureMetrics,
    mut event: ActivityEvent,
) -> bool {
    for _ in 0..CHANNEL_BACKPRESSURE_MAX_RETRIES {
        match tx.try_send(event) {
            Ok(()) => {
                metrics.events_emitted.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            Err(TrySendError::Full(returned)) => {
                event = returned;
                thread::sleep(CHANNEL_BACKPRESSURE_RETRY);
            }
            Err(TrySendError::Closed(_)) => {
                metrics.events_dropped.fetch_add(1, Ordering::Relaxed);
                warn!("event channel closed, dropping event");
                return false;
            }
        }
    }
    metrics.events_dropped.fetch_add(1, Ordering::Relaxed);
    warn!("event channel full after retries, dropping event");
    false
}

pub fn accessibility_permission_status() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if macos_native::accessibility_is_trusted() {
            "granted"
        } else {
            "missing"
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        "not_required"
    }
}

#[allow(clippy::too_many_arguments)]
pub fn make_event(
    device_id: &str,
    agent_name: &str,
    platform: Platform,
    source: &str,
    kind: ActivityKind,
    mut app: ActivityApp,
    window_title: Option<String>,
    browser: Option<BrowserContext>,
    presence: PresenceState,
) -> ActivityEvent {
    if app.title.is_none() {
        app.title = window_title.clone();
    }
    ActivityEvent {
        event_id: Uuid::new_v4().to_string(),
        ts: OffsetDateTime::now_utc(),
        device_id: device_id.to_string(),
        agent_name: agent_name.to_string(),
        platform,
        kind,
        app,
        window_title,
        browser,
        presence,
        source: source.to_string(),
    }
}

/// Emits a non-active boundary event so pauses, skipped private windows, suspend gaps,
/// or clean shutdown never cause the server to extend the preceding active event by 120s.
pub fn make_boundary_event(
    device_id: &str,
    agent_name: &str,
    platform: Platform,
    id: &str,
    name: &str,
    source: &str,
    presence: PresenceState,
) -> ActivityEvent {
    make_event(
        device_id,
        agent_name,
        platform,
        source,
        ActivityKind::PresenceChanged,
        ActivityApp {
            id: id.to_string(),
            name: name.to_string(),
            title: Some(name.to_string()),
            pid: None,
        },
        None,
        None,
        presence,
    )
}

pub fn normalize_app_info(mut app: ActivityApp) -> ActivityApp {
    let original_name = app.name.trim().to_string();
    let normalized_name = eyes_on_me_core::privacy::normalize_display_app_name(&original_name);
    if app.title.as_deref().map(str::trim) == Some(original_name.as_str()) {
        app.title = Some(normalized_name.clone());
    }
    app.name = normalized_name;
    app
}
