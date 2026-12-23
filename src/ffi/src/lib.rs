//! Hot-pluggable C-ABI dynamic library (`cdylib`) exposing three integration tiers:
//! 1. **Turnkey Agent (`eyes_agent_*`)**: zero-code drop-in SDK that captures window/browser
//!    activity, applies privacy filtering, takes optional screenshots, spools offline to disk,
//!    uploads directly to the Eyes on Me server over HTTP, and obeys remote pause/resume control.
//!    Host apps only call `eyes_agent_create` + `eyes_agent_start` (callback is optional).
//! 2. **Raw Collector (`eyes_collector_*`)**: callback-only OS capture engine for custom pipelines.
//! 3. **Stateless Domain Utilities**: classification (with semantic intent), privacy filtering,
//!    focus metrics, and secret/PII redaction.
//!
//! Safety guarantees:
//! - Every `extern "C"` entrypoint wraps its body in `std::panic::catch_unwind`.
//! - Zero global mutable state.
//! - Strings returned by `eyes_*` must be freed via `eyes_string_free`.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
};

use eyes_on_me_capture::{
    CaptureConfig, CaptureHandle, DEFAULT_EVENT_CHANNEL_CAPACITY, DEFAULT_HEARTBEAT_SECS,
    DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_TAB_FALLBACK_SECS,
};
use eyes_on_me_core::{
    categorize::classify_activity,
    focus::compute_focus_metrics,
    privacy::{CaptureFilters, apply_capture_filters, redact_sensitive_text},
    semantic::{SemanticClassification, classify_event_semantic},
};
use eyes_on_me_media::{
    screenshot::ScreenshotConfig,
    spool::SpoolConfig,
    transport::{self, TransportSettings},
};
use eyes_on_me_shared::{ActivityEvent, CategoryRule};
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    runtime::{Builder as RuntimeBuilder, Runtime},
    sync::{mpsc, watch},
    task::JoinHandle as TokioJoinHandle,
};
use url::Url;

pub const EYES_OK: c_int = 0;
pub const EYES_ERR_INVALID_ARG: c_int = -1;
pub const EYES_ERR_RUNTIME: c_int = -2;
pub const EYES_ERR_PANIC: c_int = -3;

/// Callback invoked from the background delivery thread.
/// `event_json` is a valid UTF-8 NUL-terminated JSON string valid ONLY for the
/// duration of the call; callers wishing to retain it must copy it.
pub type EyesEventCallback =
    Option<unsafe extern "C" fn(event_json: *const c_char, user_data: *mut c_void)>;

struct SendPtr(*mut c_void);
unsafe impl Send for SendPtr {}

// ── Shared config for turnkey Agent handle ───────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentSdkConfig {
    #[serde(alias = "server_api_base_url")]
    server_api_base_url: String,
    #[serde(alias = "api_token", default = "default_api_token")]
    api_token: String,
    #[serde(alias = "device_id")]
    device_id: String,
    #[serde(alias = "agent_name", default = "default_agent_name")]
    agent_name: String,
    #[serde(alias = "spool_dir", default = "default_spool_dir")]
    spool_dir: PathBuf,
    #[serde(alias = "capture_filters", default)]
    capture_filters: CaptureFilters,
    #[serde(default)]
    screenshots: ScreenshotConfig,
    #[serde(default)]
    spool: SpoolConfig,
    #[serde(alias = "idle_timeout_secs", default = "default_idle_timeout_secs")]
    idle_timeout_secs: u64,
    #[serde(alias = "heartbeat_secs", default = "default_heartbeat_secs")]
    heartbeat_secs: u64,
    #[serde(alias = "tab_fallback_secs", default = "default_tab_fallback_secs")]
    tab_fallback_secs: u64,
    #[serde(alias = "start_paused", default)]
    start_paused: bool,
}

fn default_api_token() -> String {
    "dev-agent-token".to_string()
}

fn default_agent_name() -> String {
    "eyes-on-me-sdk".to_string()
}

fn default_spool_dir() -> PathBuf {
    PathBuf::from("eyes-on-me.spool")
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

impl AgentSdkConfig {
    fn normalize_and_validate(mut self) -> Result<Self, String> {
        let base = self.server_api_base_url.trim().trim_end_matches('/');
        let mut parsed = Url::parse(base).map_err(|err| format!("invalid serverApiBaseUrl: {err}"))?;
        if parsed.scheme() != "http" && parsed.scheme() != "https" {
            return Err("serverApiBaseUrl must use http or https".to_string());
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return Err("serverApiBaseUrl must not contain query or fragment".to_string());
        }
        if parsed.path().trim_end_matches('/') == "/api" {
            return Err("serverApiBaseUrl must point to the service root, not /api".to_string());
        }
        if parsed.path() == "/" {
            parsed.set_path("");
        }
        self.server_api_base_url = parsed.to_string().trim_end_matches('/').to_string();
        self.device_id = self.device_id.trim().to_string();
        if self.device_id.is_empty() {
            return Err("deviceId is required".to_string());
        }
        self.agent_name = self.agent_name.trim().to_string();
        if self.agent_name.is_empty() {
            self.agent_name = default_agent_name();
        }
        self.api_token = self.api_token.trim().to_string();
        if self.api_token.is_empty() {
            return Err("apiToken cannot be empty".to_string());
        }
        self.capture_filters.normalize();
        self.screenshots.normalize();
        self.spool.max_bytes = self
            .spool
            .max_bytes
            .clamp(16 * 1024 * 1024, 64 * 1024 * 1024 * 1024);
        Ok(self)
    }

    fn capture_config(&self, start_paused: bool) -> CaptureConfig {
        CaptureConfig {
            device_id: self.device_id.clone(),
            agent_name: self.agent_name.clone(),
            capture_filters: self.capture_filters.clone(),
            idle_timeout_secs: self.idle_timeout_secs,
            heartbeat_secs: self.heartbeat_secs,
            tab_fallback_secs: self.tab_fallback_secs,
            start_paused,
        }
        .normalized()
    }

    fn transport_settings(&self) -> TransportSettings {
        TransportSettings {
            server_api_base_url: self.server_api_base_url.clone(),
            api_token: self.api_token.clone(),
            device_id: self.device_id.clone(),
            agent_name: self.agent_name.clone(),
            live_policy: transport::LivePolicy::from_screenshot_config(&self.screenshots),
            screenshots: self.screenshots.clone(),
            spool: self.spool.clone(),
            spool_dir: self.spool_dir.clone(),
            privacy_rule_count: self.capture_filters.app_rules.len()
                + self.capture_filters.domain_rules.len(),
        }
    }
}

struct AgentRunningState {
    runtime: Runtime,
    capture: CaptureHandle,
    shutdown_tx: watch::Sender<bool>,
    forwarder: JoinHandle<()>,
    diagnostics_task: TokioJoinHandle<()>,
    control_task: TokioJoinHandle<()>,
    transport_task: TokioJoinHandle<()>,
}

impl AgentRunningState {
    fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.capture.join();
        let _ = self.forwarder.join();
        self.runtime.block_on(async {
            let _ = self.diagnostics_task.await;
            let _ = self.control_task.await;
            let _ = self.transport_task.await;
        });
        drop(self.runtime);
    }
}

/// Turnkey agent handle owning capture, durable spool, HTTP uploader, and remote control polling.
pub struct EyesAgentHandle {
    config: AgentSdkConfig,
    callback: EyesEventCallback,
    user_data: *mut c_void,
    running_state: Option<AgentRunningState>,
    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    control_revision: Arc<AtomicU64>,
}

unsafe impl Send for EyesAgentHandle {}

/// Raw callback-only collector handle.
pub struct EyesCollectorHandle {
    config: CaptureConfig,
    callback: EyesEventCallback,
    user_data: *mut c_void,
    capture: Option<CaptureHandle>,
    forwarder: Option<JoinHandle<()>>,
    running: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

unsafe impl Send for EyesCollectorHandle {}

static VERSION: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

/// Returns a pointer to a static NUL-terminated library version string. Do not free.
#[unsafe(no_mangle)]
pub extern "C" fn eyes_version() -> *const c_char {
    VERSION.as_ptr() as *const c_char
}

/// Frees a heap-allocated C string previously returned by an `eyes_*` function.
///
/// # Safety
/// `ptr` must be either null or a pointer returned by this library that has not yet been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            drop(CString::from_raw(ptr));
        }));
    }
}

// ── Turnkey Drop-In Agent APIs ───────────────────────────────────────────────

/// Creates a turnkey agent handle from a JSON configuration string.
/// The agent handles capture, privacy rules, screenshots, disk spooling, HTTP upload,
/// diagnostics reporting, and server-side pause/resume control automatically.
///
/// # Safety
/// - `config_json` must point to a valid NUL-terminated UTF-8 C string.
/// - `optional_callback`, if non-null, must remain valid and thread-safe until `eyes_agent_destroy`.
/// - `out_error`, if non-null, must be writable and any returned error string must be freed via `eyes_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_create(
    config_json: *const c_char,
    optional_callback: EyesEventCallback,
    user_data: *mut c_void,
    out_error: *mut *mut c_char,
) -> *mut EyesAgentHandle {
    clear_error(out_error);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let raw = unsafe { cstr_to_str(config_json) }.ok_or("config_json must be valid UTF-8")?;
        let parsed: AgentSdkConfig =
            serde_json::from_str(raw).map_err(|err| format!("invalid config_json: {err}"))?;
        let config = parsed.normalize_and_validate()?;
        let (cached_recording, cached_revision) = transport::load_control_cache(&config.spool_dir);
        let initial_paused = config.start_paused || !cached_recording;
        Ok::<_, String>(Box::into_raw(Box::new(EyesAgentHandle {
            config,
            callback: optional_callback,
            user_data,
            running_state: None,
            running: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(initial_paused)),
            control_revision: Arc::new(AtomicU64::new(cached_revision)),
        })))
    }));

    match result {
        Ok(Ok(handle)) => handle,
        Ok(Err(msg)) => {
            set_error(out_error, &msg);
            ptr::null_mut()
        }
        Err(_) => {
            set_error(out_error, "panic in eyes_agent_create");
            ptr::null_mut()
        }
    }
}

/// Starts the turnkey agent capture loop and built-in HTTP upload tasks.
///
/// # Safety
/// - `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
/// - `out_error`, if non-null, must be writable and freed via `eyes_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_start(
    handle: *mut EyesAgentHandle,
    out_error: *mut *mut c_char,
) -> c_int {
    clear_error(out_error);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let agent = unsafe { handle.as_mut() }
            .ok_or_else(|| (EYES_ERR_INVALID_ARG, "null handle".to_string()))?;
        if agent.running_state.is_some() {
            return Ok(());
        }

        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(2)
            .thread_name("eyes-on-me-sdk")
            .enable_all()
            .build()
            .map_err(|err| (EYES_ERR_RUNTIME, format!("failed to create tokio runtime: {err}")))?;

        let (capture_tx, mut capture_rx) =
            mpsc::channel::<ActivityEvent>(DEFAULT_EVENT_CHANNEL_CAPACITY);
        let (transport_tx, transport_rx) =
            mpsc::channel::<ActivityEvent>(DEFAULT_EVENT_CHANNEL_CAPACITY);

        let start_paused = agent.paused.load(Ordering::Acquire);
        let capture = CaptureHandle::start(agent.config.capture_config(start_paused), capture_tx)
            .map_err(|err| (EYES_ERR_RUNTIME, err.to_string()))?;
        let recording_enabled = capture.recording_flag();

        let settings = agent.config.transport_settings();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let diagnostics_task = runtime.spawn(transport::run_diagnostics(
            settings.clone(),
            Arc::clone(&recording_enabled),
            Arc::clone(&agent.control_revision),
            shutdown_rx.clone(),
        ));
        let control_task = runtime.spawn(transport::run_agent_control(
            settings.clone(),
            Arc::clone(&recording_enabled),
            Arc::clone(&agent.control_revision),
            shutdown_rx,
        ));
        let transport_task = runtime.spawn(async move {
            let _ = transport::run_transport(settings, transport_rx).await;
        });

        let callback = agent.callback;
        let user_data = SendPtr(agent.user_data);
        let running = Arc::clone(&agent.running);
        agent.running.store(true, Ordering::Release);

        let forwarder = thread::Builder::new()
            .name("eyes-on-me-sdk-dispatch".to_string())
            .spawn(move || {
                let raw_user_data = user_data;
                while let Some(event) = capture_rx.blocking_recv() {
                    if let Some(cb) = callback
                        && let Ok(json) = serde_json::to_string(&event)
                        && let Ok(cstr) = CString::new(json)
                    {
                        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
                            cb(cstr.as_ptr(), raw_user_data.0);
                        }));
                    }
                    let _ = transport_tx.blocking_send(event);
                }
                drop(transport_tx);
                running.store(false, Ordering::Release);
            })
            .map_err(|err| (EYES_ERR_RUNTIME, err.to_string()))?;

        agent.running_state = Some(AgentRunningState {
            runtime,
            capture,
            shutdown_tx,
            forwarder,
            diagnostics_task,
            control_task,
            transport_task,
        });
        Ok(())
    }));

    match result {
        Ok(Ok(())) => EYES_OK,
        Ok(Err((code, msg))) => {
            set_error(out_error, &msg);
            code
        }
        Err(_) => {
            set_error(out_error, "panic in eyes_agent_start");
            EYES_ERR_PANIC
        }
    }
}

/// Stops the turnkey agent and flushes pending transport work.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_stop(handle: *mut EyesAgentHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(agent) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(state) = agent.running_state.take() {
            let enabled = state.capture.is_recording_enabled();
            agent.paused = Arc::new(AtomicBool::new(!enabled));
            state.shutdown();
        }
        agent.running.store(false, Ordering::Release);
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Pauses event capture inside the turnkey agent.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_pause(handle: *mut EyesAgentHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(agent) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(state) = &agent.running_state {
            state.capture.pause();
        } else {
            agent.paused.store(true, Ordering::Release);
        }
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Resumes event capture inside the turnkey agent.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_resume(handle: *mut EyesAgentHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(agent) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(state) = &agent.running_state {
            state.capture.resume();
        } else {
            agent.paused.store(false, Ordering::Release);
        }
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns `1` if paused, `0` if recording, or negative error code.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_is_paused(handle: *const EyesAgentHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(agent) = (unsafe { handle.as_ref() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        let enabled = match &agent.running_state {
            Some(state) => state.capture.is_recording_enabled(),
            None => !agent.paused.load(Ordering::Acquire),
        };
        i32::from(!enabled)
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns `1` if running, `0` if stopped, or negative error code.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_is_running(handle: *const EyesAgentHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(agent) = (unsafe { handle.as_ref() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        let running = agent
            .running_state
            .as_ref()
            .is_some_and(|state| state.capture.is_running());
        i32::from(running)
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns a JSON diagnostics snapshot for the turnkey agent. Free with `eyes_string_free`.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_agent_create` and not concurrently destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_diagnostics_json(
    handle: *const EyesAgentHandle,
) -> *mut c_char {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct AgentSdkDiagnostics {
        server_api_base_url: String,
        device_id: String,
        agent_name: String,
        platform: String,
        running: bool,
        recording_enabled: bool,
        control_revision: u64,
        accessibility_permission: String,
        screen_capture_permission: String,
        privacy_rule_count: usize,
        events_emitted: u64,
        events_dropped: u64,
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let agent = unsafe { handle.as_ref() }?;
        let (running, recording_enabled, events_emitted, events_dropped) =
            if let Some(state) = &agent.running_state {
                let diag = state.capture.diagnostics();
                (
                    diag.running,
                    diag.recording_enabled,
                    diag.events_emitted,
                    diag.events_dropped,
                )
            } else {
                (false, !agent.paused.load(Ordering::Acquire), 0, 0)
            };
        Some(to_c_json(&AgentSdkDiagnostics {
            server_api_base_url: agent.config.server_api_base_url.clone(),
            device_id: agent.config.device_id.clone(),
            agent_name: agent.config.agent_name.clone(),
            platform: std::env::consts::OS.to_string(),
            running,
            recording_enabled,
            control_revision: agent.control_revision.load(Ordering::Acquire),
            accessibility_permission: eyes_on_me_capture::accessibility_permission_status()
                .to_string(),
            screen_capture_permission: eyes_on_me_media::screenshot::permission_status().to_string(),
            privacy_rule_count: agent.config.capture_filters.app_rules.len()
                + agent.config.capture_filters.domain_rules.len(),
            events_emitted,
            events_dropped,
        }))
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

/// Stops (if running) and frees a turnkey agent handle. Safe on null.
///
/// # Safety
/// `handle` must be null or a unique pointer returned by `eyes_agent_create` not used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_agent_destroy(handle: *mut EyesAgentHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut agent = unsafe { Box::from_raw(handle) };
        if let Some(state) = agent.running_state.take() {
            state.shutdown();
        }
    }));
}

// ── Raw callback-only Collector APIs ─────────────────────────────────────────

/// Creates a callback-only collector handle from a JSON-encoded `CaptureConfig`.
///
/// # Safety
/// - `config_json` must point to a valid NUL-terminated UTF-8 C string.
/// - `callback`, if non-null, must remain valid and thread-safe until `eyes_collector_destroy`.
/// - `out_error`, if non-null, must be writable and freed via `eyes_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_create(
    config_json: *const c_char,
    callback: EyesEventCallback,
    user_data: *mut c_void,
    out_error: *mut *mut c_char,
) -> *mut EyesCollectorHandle {
    clear_error(out_error);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let raw = unsafe { cstr_to_str(config_json) }.ok_or("config_json must be valid UTF-8")?;
        let config: CaptureConfig =
            serde_json::from_str(raw).map_err(|err| format!("invalid config_json: {err}"))?;
        let paused = Arc::new(AtomicBool::new(config.start_paused));
        Ok::<_, String>(Box::into_raw(Box::new(EyesCollectorHandle {
            config: config.normalized(),
            callback,
            user_data,
            capture: None,
            forwarder: None,
            running: Arc::new(AtomicBool::new(false)),
            paused,
        })))
    }));

    match result {
        Ok(Ok(handle)) => handle,
        Ok(Err(msg)) => {
            set_error(out_error, &msg);
            ptr::null_mut()
        }
        Err(_) => {
            set_error(out_error, "panic in eyes_collector_create");
            ptr::null_mut()
        }
    }
}

/// Starts the raw collector OS capture loop.
///
/// # Safety
/// - `handle` must be a valid pointer returned by `eyes_collector_create`.
/// - `out_error`, if non-null, must be writable and freed via `eyes_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_start(
    handle: *mut EyesCollectorHandle,
    out_error: *mut *mut c_char,
) -> c_int {
    clear_error(out_error);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let collector = unsafe { handle.as_mut() }
            .ok_or_else(|| (EYES_ERR_INVALID_ARG, "null handle".to_string()))?;
        if collector.capture.is_some() {
            return Ok(());
        }

        let (tx, mut rx) = mpsc::channel::<ActivityEvent>(DEFAULT_EVENT_CHANNEL_CAPACITY);
        let mut config = collector.config.clone();
        config.start_paused = collector.paused.load(Ordering::Acquire);

        let capture = CaptureHandle::start(config, tx)
            .map_err(|err| (EYES_ERR_RUNTIME, err.to_string()))?;
        collector.paused = capture.recording_flag();
        collector.running.store(true, Ordering::Release);

        let callback = collector.callback;
        let user_data = SendPtr(collector.user_data);
        let running = Arc::clone(&collector.running);

        let forwarder = thread::Builder::new()
            .name("eyes-on-me-ffi-dispatch".to_string())
            .spawn(move || {
                let raw_user_data = user_data;
                while let Some(event) = rx.blocking_recv() {
                    if let Some(cb) = callback
                        && let Ok(json) = serde_json::to_string(&event)
                        && let Ok(cstr) = CString::new(json)
                    {
                        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
                            cb(cstr.as_ptr(), raw_user_data.0);
                        }));
                    }
                }
                running.store(false, Ordering::Release);
            })
            .map_err(|err| (EYES_ERR_RUNTIME, err.to_string()))?;

        collector.capture = Some(capture);
        collector.forwarder = Some(forwarder);
        Ok(())
    }));

    match result {
        Ok(Ok(())) => EYES_OK,
        Ok(Err((code, msg))) => {
            set_error(out_error, &msg);
            code
        }
        Err(_) => {
            set_error(out_error, "panic in eyes_collector_start");
            EYES_ERR_PANIC
        }
    }
}

/// Stops the raw collector loop and waits for its threads to finish.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_stop(handle: *mut EyesCollectorHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(collector) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(capture) = collector.capture.take() {
            let _ = capture.join();
        }
        if let Some(forwarder) = collector.forwarder.take() {
            let _ = forwarder.join();
        }
        collector.running.store(false, Ordering::Release);
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Pauses the raw collector.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_pause(handle: *mut EyesCollectorHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(collector) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(capture) = &collector.capture {
            capture.pause();
        } else {
            collector.paused.store(true, Ordering::Release);
        }
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Resumes the raw collector.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_resume(handle: *mut EyesCollectorHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(collector) = (unsafe { handle.as_mut() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        if let Some(capture) = &collector.capture {
            capture.resume();
        } else {
            collector.paused.store(false, Ordering::Release);
        }
        EYES_OK
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns `1` if paused, `0` if recording, or negative error code.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_is_paused(handle: *const EyesCollectorHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(collector) = (unsafe { handle.as_ref() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        let enabled = match &collector.capture {
            Some(capture) => capture.is_recording_enabled(),
            None => !collector.paused.load(Ordering::Acquire),
        };
        i32::from(!enabled)
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns `1` if running, `0` if stopped, or negative error code.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_is_running(handle: *const EyesCollectorHandle) -> c_int {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Some(collector) = (unsafe { handle.as_ref() }) else {
            return EYES_ERR_INVALID_ARG;
        };
        let running = collector
            .capture
            .as_ref()
            .is_some_and(CaptureHandle::is_running);
        i32::from(running)
    }));
    result.unwrap_or(EYES_ERR_PANIC)
}

/// Returns a JSON diagnostics snapshot for the raw collector. Free with `eyes_string_free`.
///
/// # Safety
/// `handle` must be a valid pointer returned by `eyes_collector_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_diagnostics_json(
    handle: *const EyesCollectorHandle,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let collector = unsafe { handle.as_ref() }?;
        let diag = if let Some(capture) = &collector.capture {
            capture.diagnostics()
        } else {
            eyes_on_me_capture::CaptureDiagnostics {
                platform: std::env::consts::OS.to_string(),
                running: false,
                recording_enabled: !collector.paused.load(Ordering::Acquire),
                accessibility_permission: eyes_on_me_capture::accessibility_permission_status()
                    .to_string(),
                privacy_rule_count: collector.config.capture_filters.app_rules.len()
                    + collector.config.capture_filters.domain_rules.len(),
                events_emitted: 0,
                events_dropped: 0,
            }
        };
        Some(to_c_json(&diag))
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

/// Stops (if running) and frees a raw collector handle. Safe on null.
///
/// # Safety
/// `handle` must be null or a unique pointer returned by `eyes_collector_create` not used after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_collector_destroy(handle: *mut EyesCollectorHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut collector = unsafe { Box::from_raw(handle) };
        if let Some(capture) = collector.capture.take() {
            let _ = capture.join();
        }
        if let Some(forwarder) = collector.forwarder.take() {
            let _ = forwarder.join();
        }
    }));
}

// ── Stateless hot-pluggable domain APIs ──────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClassifyOutput {
    key: String,
    label: String,
    color: String,
    semantic: SemanticClassification,
}

/// Classifies an `ActivityEvent` JSON payload into both base category and fine-grained semantic intent.
///
/// # Safety
/// `event_json` must be a valid NUL-terminated UTF-8 string. `rules_json` may be null or a valid UTF-8 JSON array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_classify_event_json(
    event_json: *const c_char,
    rules_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let event_raw = unsafe { cstr_to_str(event_json) }?;
        let event: ActivityEvent = serde_json::from_str(event_raw).ok()?;
        let rules: Vec<CategoryRule> = unsafe { cstr_to_str(rules_json) }
            .and_then(|s| if s.trim().is_empty() { None } else { Some(s) })
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let matched = classify_activity(&event, &rules);
        let semantic = classify_event_semantic(&event, &matched.key);
        Some(to_c_json(&ClassifyOutput {
            key: matched.key,
            label: matched.label,
            color: matched.color,
            semantic,
        }))
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PrivacyOutput {
    mode: String,
    event: ActivityEvent,
}

/// Applies `CaptureFilters` JSON rules to an `ActivityEvent` JSON payload.
///
/// # Safety
/// Both `event_json` and `filters_json` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_apply_privacy_json(
    event_json: *const c_char,
    filters_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let event_raw = unsafe { cstr_to_str(event_json) }?;
        let filters_raw = unsafe { cstr_to_str(filters_json) }?;
        let mut event: ActivityEvent = serde_json::from_str(event_raw).ok()?;
        let mut filters: CaptureFilters = serde_json::from_str(filters_raw).ok()?;
        filters.normalize();
        let is_browser =
            event.browser.is_some() || eyes_on_me_core::browser::is_browser_app(&event.app);
        let filtered = apply_capture_filters(
            &filters,
            event.app.clone(),
            event.window_title.clone(),
            event.browser.clone(),
            is_browser,
        );
        event.app = filtered.app;
        event.window_title = filtered.window_title;
        event.browser = filtered.browser;
        let mode = format!("{:?}", filtered.mode).to_ascii_lowercase();
        Some(to_c_json(&PrivacyOutput { mode, event }))
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

/// Computes focus metrics from a JSON array of `ActivityEvent` records.
///
/// # Safety
/// `activities_json` must be a valid NUL-terminated UTF-8 string. Range strings may be null or valid UTF-8 RFC3339 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_compute_focus_json(
    activities_json: *const c_char,
    range_start_rfc3339: *const c_char,
    range_end_rfc3339: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let raw = unsafe { cstr_to_str(activities_json) }?;
        let activities: Vec<ActivityEvent> = serde_json::from_str(raw).ok()?;
        let start = unsafe { cstr_to_str(range_start_rfc3339) }
            .and_then(|s| if s.trim().is_empty() { None } else { Some(s) })
            .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok());
        let end = unsafe { cstr_to_str(range_end_rfc3339) }
            .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
            .unwrap_or_else(OffsetDateTime::now_utc);
        let metrics = compute_focus_metrics(&activities, start, end, &[]);
        Some(to_c_json(&metrics))
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

/// Redacts API keys, tokens, credentials, PII, and optional custom terms from text.
///
/// # Safety
/// `text` must be a valid NUL-terminated UTF-8 string. `extra_terms_json` may be null or a valid UTF-8 JSON array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn eyes_redact_text(
    text: *const c_char,
    extra_terms_json: *const c_char,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let raw = unsafe { cstr_to_str(text) }?;
        let terms: Vec<String> = unsafe { cstr_to_str(extra_terms_json) }
            .and_then(|s| if s.trim().is_empty() { None } else { Some(s) })
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let redacted = redact_sensitive_text(raw, &terms);
        CString::new(redacted).ok().map(CString::into_raw)
    }));
    result.ok().flatten().unwrap_or(ptr::null_mut())
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn to_c_json<T: Serialize>(value: &T) -> *mut c_char {
    serde_json::to_string(value)
        .ok()
        .and_then(|json| CString::new(json).ok())
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

fn clear_error(out_error: *mut *mut c_char) {
    if !out_error.is_null() {
        unsafe {
            *out_error = ptr::null_mut();
        }
    }
}

fn set_error(out_error: *mut *mut c_char, message: &str) {
    if !out_error.is_null()
        && let Ok(cstr) = CString::new(message)
    {
        unsafe {
            *out_error = cstr.into_raw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_version_semantic_classify_and_redact() {
        let version = unsafe { CStr::from_ptr(eyes_version()) }.to_str().unwrap();
        assert!(!version.is_empty());

        let event = serde_json::json!({
            "eventId": "e1",
            "ts": "2026-12-23T12:00:00Z",
            "deviceId": "d1",
            "agentName": "agent",
            "platform": "macos",
            "kind": "foreground_changed",
            "app": { "id": "com.google.Chrome", "name": "Google Chrome", "title": "GitHub", "pid": 1 },
            "windowTitle": "Pull Request #42",
            "browser": {
                "family": "chromium",
                "name": "Google Chrome",
                "pageTitle": "Pull Request #42",
                "url": "https://github.com/wm94i/Work-Review/pull/42",
                "domain": "github.com",
                "source": "test",
                "confidence": 1.0
            },
            "presence": "active",
            "source": "test"
        });
        let ev_c = CString::new(event.to_string()).unwrap();
        let classified_ptr = unsafe { eyes_classify_event_json(ev_c.as_ptr(), ptr::null()) };
        assert!(!classified_ptr.is_null());
        let classified = unsafe { CStr::from_ptr(classified_ptr) }.to_str().unwrap();
        assert!(classified.contains("\"key\":\"development\""));
        assert!(classified.contains("\"key\":\"code_review\""));
        unsafe { eyes_string_free(classified_ptr) };

        let secret_c = CString::new("token=sk-proj-abcdefghijklmnopqrstuvwx1234").unwrap();
        let redacted_ptr = unsafe { eyes_redact_text(secret_c.as_ptr(), ptr::null()) };
        assert!(!redacted_ptr.is_null());
        let redacted = unsafe { CStr::from_ptr(redacted_ptr) }.to_str().unwrap();
        assert!(!redacted.contains("sk-proj-"));
        unsafe { eyes_string_free(redacted_ptr) };
    }

    #[test]
    fn collector_create_pause_resume_destroy_without_starting_os_hook() {
        let cfg = CString::new(
            r#"{"device_id":"test-dev","agent_name":"ffi-host","start_paused":true}"#,
        )
        .unwrap();
        let mut err: *mut c_char = ptr::null_mut();
        let handle = unsafe { eyes_collector_create(cfg.as_ptr(), None, ptr::null_mut(), &mut err) };
        assert!(!handle.is_null());
        assert!(err.is_null());
        assert_eq!(unsafe { eyes_collector_is_paused(handle) }, 1);
        assert_eq!(unsafe { eyes_collector_resume(handle) }, EYES_OK);
        assert_eq!(unsafe { eyes_collector_is_paused(handle) }, 0);
        let diag_ptr = unsafe { eyes_collector_diagnostics_json(handle) };
        assert!(!diag_ptr.is_null());
        let diag = unsafe { CStr::from_ptr(diag_ptr) }.to_str().unwrap();
        assert!(diag.contains("\"running\":false"));
        unsafe {
            eyes_string_free(diag_ptr);
            eyes_collector_destroy(handle);
        }
    }

    #[test]
    fn turnkey_agent_validates_config_and_manages_lifecycle() {
        let bad = CString::new(r#"{"serverApiBaseUrl":"http://127.0.0.1:5010/api","deviceId":"d"}"#)
            .unwrap();
        let mut err: *mut c_char = ptr::null_mut();
        let bad_handle = unsafe { eyes_agent_create(bad.as_ptr(), None, ptr::null_mut(), &mut err) };
        assert!(bad_handle.is_null());
        assert!(!err.is_null());
        unsafe { eyes_string_free(err) };

        let tmp = std::env::temp_dir().join(format!("eyes-sdk-test-{}", std::process::id()));
        let cfg = CString::new(
            serde_json::json!({
                "serverApiBaseUrl": "http://127.0.0.1:5010",
                "apiToken": "sdk-test-token",
                "deviceId": "sdk-dev",
                "agentName": "host-app",
                "spoolDir": tmp.to_string_lossy(),
                "startPaused": true
            })
            .to_string(),
        )
        .unwrap();
        let mut err2: *mut c_char = ptr::null_mut();
        let handle = unsafe { eyes_agent_create(cfg.as_ptr(), None, ptr::null_mut(), &mut err2) };
        assert!(!handle.is_null());
        assert!(err2.is_null());
        assert_eq!(unsafe { eyes_agent_is_paused(handle) }, 1);
        assert_eq!(unsafe { eyes_agent_resume(handle) }, EYES_OK);
        assert_eq!(unsafe { eyes_agent_is_paused(handle) }, 0);
        let diag_ptr = unsafe { eyes_agent_diagnostics_json(handle) };
        assert!(!diag_ptr.is_null());
        let diag = unsafe { CStr::from_ptr(diag_ptr) }.to_str().unwrap();
        assert!(diag.contains("\"serverApiBaseUrl\":\"http://127.0.0.1:5010\""));
        assert!(diag.contains("\"running\":false"));
        unsafe {
            eyes_string_free(diag_ptr);
            eyes_agent_destroy(handle);
        }
        let _ = std::fs::remove_dir_all(tmp);
    }
}
