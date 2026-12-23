use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::Result;
use eyes_on_me_core::privacy::CaptureFilters;
use eyes_on_me_shared::ActivityEvent;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

pub mod idle;
pub mod platform;
pub mod screen_lock;

pub const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;
pub const DEFAULT_HEARTBEAT_SECS: u64 = 60;
pub const DEFAULT_TAB_FALLBACK_SECS: u64 = 30;
pub const DEFAULT_EVENT_CHANNEL_CAPACITY: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    pub device_id: String,
    pub agent_name: String,
    #[serde(default)]
    pub capture_filters: CaptureFilters,
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    #[serde(default = "default_heartbeat_secs")]
    pub heartbeat_secs: u64,
    #[serde(default = "default_tab_fallback_secs")]
    pub tab_fallback_secs: u64,
    #[serde(default)]
    pub start_paused: bool,
}

fn default_idle_timeout_secs() -> u64 {
    DEFAULT_IDLE_TIMEOUT_SECS
}
fn default_heartbeat_secs() -> u64 {
    DEFAULT_HEARTBEAT_SECS
}
fn default_tab_fallback_secs() -> u64 {
    DEFAULT_TAB_FALLBACK_SECS
}

impl CaptureConfig {
    pub fn normalized(mut self) -> Self {
        self.capture_filters.normalize();
        self.idle_timeout_secs = self.idle_timeout_secs.clamp(30, 3_600);
        self.heartbeat_secs = self.heartbeat_secs.clamp(5, 600);
        self.tab_fallback_secs = self.tab_fallback_secs.clamp(2, 300);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureDiagnostics {
    pub platform: String,
    pub running: bool,
    pub recording_enabled: bool,
    pub accessibility_permission: String,
    pub privacy_rule_count: usize,
    pub events_emitted: u64,
    pub events_dropped: u64,
}

#[derive(Clone)]
pub struct CaptureMetrics {
    pub events_emitted: Arc<AtomicU64>,
    pub events_dropped: Arc<AtomicU64>,
}

impl Default for CaptureMetrics {
    fn default() -> Self {
        Self {
            events_emitted: Arc::new(AtomicU64::new(0)),
            events_dropped: Arc::new(AtomicU64::new(0)),
        }
    }
}

pub struct CaptureHandle {
    recording_enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    metrics: CaptureMetrics,
    privacy_rule_count: usize,
    thread: Option<JoinHandle<Result<()>>>,
}

impl CaptureHandle {
    /// Starts the headless platform watcher on a dedicated OS thread and pushes
    /// privacy-filtered `ActivityEvent`s into `tx`.
    pub fn start(
        config: CaptureConfig,
        tx: mpsc::Sender<ActivityEvent>,
    ) -> Result<Self> {
        let config = config.normalized();
        let privacy_rule_count =
            config.capture_filters.app_rules.len() + config.capture_filters.domain_rules.len();
        let recording_enabled = Arc::new(AtomicBool::new(!config.start_paused));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let metrics = CaptureMetrics::default();

        let thread_recording = Arc::clone(&recording_enabled);
        let thread_stop = Arc::clone(&stop_flag);
        let thread_running = Arc::clone(&running);
        let thread_metrics = metrics.clone();

        let thread = thread::Builder::new()
            .name("eyes-on-me-capture".to_string())
            .spawn(move || {
                let result = platform::run_foreground_watcher(
                    config,
                    thread_recording,
                    thread_stop,
                    thread_metrics,
                    tx,
                );
                thread_running.store(false, Ordering::Release);
                result
            })?;

        Ok(Self {
            recording_enabled,
            stop_flag,
            running,
            metrics,
            privacy_rule_count,
            thread: Some(thread),
        })
    }

    pub fn pause(&self) {
        self.recording_enabled.store(false, Ordering::Release);
    }

    pub fn resume(&self) {
        self.recording_enabled.store(true, Ordering::Release);
    }

    pub fn set_recording_enabled(&self, enabled: bool) {
        self.recording_enabled.store(enabled, Ordering::Release);
    }

    pub fn is_recording_enabled(&self) -> bool {
        self.recording_enabled.load(Ordering::Acquire)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn recording_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.recording_enabled)
    }

    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_flag)
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
    }

    pub fn diagnostics(&self) -> CaptureDiagnostics {
        CaptureDiagnostics {
            platform: std::env::consts::OS.to_string(),
            running: self.is_running(),
            recording_enabled: self.is_recording_enabled(),
            accessibility_permission: platform::accessibility_permission_status().to_string(),
            privacy_rule_count: self.privacy_rule_count,
            events_emitted: self.metrics.events_emitted.load(Ordering::Relaxed),
            events_dropped: self.metrics.events_dropped.load(Ordering::Relaxed),
        }
    }

    /// Signals stop and waits for the watcher thread to finish cleanly.
    pub fn join(mut self) -> Result<()> {
        self.stop();
        if let Some(handle) = self.thread.take() {
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err(anyhow::anyhow!("capture thread panicked")),
            }
        } else {
            Ok(())
        }
    }

    /// Non-blocking check helper for tests and embedders waiting for exit.
    pub fn wait_stopped(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while self.is_running() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        !self.is_running()
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub fn accessibility_permission_status() -> &'static str {
    platform::accessibility_permission_status()
}
