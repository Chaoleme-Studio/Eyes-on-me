//! Supervised HTTP transport connecting `eyes-on-me-capture` events to the durable
//! spool, server API, remote pause/resume control, and agent diagnostics.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use eyes_on_me_shared::{ActivityEvent, ActivityKind, AgentControlResponse, AgentDiagnostics, PresenceState};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::{
    fs,
    sync::{mpsc, watch},
    time::sleep,
};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::{
    screenshot::{self, ScreenshotConfig},
    spool::{DeliverySpool, SpoolConfig},
};

#[derive(Debug, Clone)]
pub struct LivePolicy {
    pub screenshots_enabled: Arc<AtomicBool>,
    pub screenshot_cooldown_secs: Arc<AtomicU64>,
}

impl LivePolicy {
    pub fn from_screenshot_config(config: &ScreenshotConfig) -> Self {
        Self {
            screenshots_enabled: Arc::new(AtomicBool::new(config.enabled)),
            screenshot_cooldown_secs: Arc::new(AtomicU64::new(config.cooldown_secs)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransportSettings {
    pub server_api_base_url: String,
    pub api_token: String,
    pub device_id: String,
    pub agent_name: String,
    pub screenshots: ScreenshotConfig,
    pub spool: SpoolConfig,
    pub spool_dir: PathBuf,
    pub privacy_rule_count: usize,
    pub live_policy: LivePolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentControlCache {
    enabled: bool,
    revision: u64,
}

pub fn load_control_cache(spool_dir: &Path) -> (bool, u64) {
    let path = control_cache_path(spool_dir);
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<AgentControlCache>(&bytes).ok())
        .map(|cache| (cache.enabled, cache.revision))
        .unwrap_or((true, 0))
}

fn control_cache_path(spool_dir: &Path) -> PathBuf {
    spool_dir
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("client-desktop.control.json")
}

async fn persist_control_cache(spool_dir: &Path, enabled: bool, revision: u64) -> Result<()> {
    let path = control_cache_path(spool_dir);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).await?;
    let temporary = path.with_extension(format!("json.tmp-{}", Uuid::new_v4().simple()));
    fs::write(
        &temporary,
        serde_json::to_vec_pretty(&AgentControlCache { enabled, revision })?,
    )
    .await?;
    fs::rename(temporary, path).await?;
    Ok(())
}

pub async fn run_diagnostics(
    settings: TransportSettings,
    recording_enabled: Arc<AtomicBool>,
    control_revision: Arc<AtomicU64>,
    mut shutdown: watch::Receiver<bool>,
) {
    let Ok(client) = Client::builder().timeout(Duration::from_secs(10)).build() else {
        error!("failed to build diagnostics HTTP client");
        return;
    };
    let spool = DeliverySpool::new(settings.spool_dir.clone(), &settings.spool);
    let endpoint = format!("{}/api/agent/diagnostics", settings.server_api_base_url);

    loop {
        if *shutdown.borrow() {
            return;
        }
        let payload = AgentDiagnostics {
            device_id: settings.device_id.clone(),
            agent_name: settings.agent_name.clone(),
            platform: std::env::consts::OS.to_string(),
            updated_at: OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            accessibility_permission: eyes_on_me_capture::accessibility_permission_status()
                .to_string(),
            screen_capture_permission: screenshot::permission_status().to_string(),
            screenshot_enabled: settings.screenshots.enabled,
            screenshot_format: format!("{:?}", settings.screenshots.format).to_ascii_lowercase(),
            screenshot_display: format!("{:?}", settings.screenshots.display).to_ascii_lowercase(),
            privacy_rule_count: settings.privacy_rule_count,
            spool_pending: spool.pending_count().await,
            recording_enabled: recording_enabled.load(Ordering::Acquire),
            control_revision: control_revision.load(Ordering::Acquire),
        };
        match client
            .post(&endpoint)
            .bearer_auth(&settings.api_token)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {}
            Ok(resp) => warn!(status = %resp.status(), "agent diagnostics upload failed"),
            Err(err) => warn!(error = %err, "agent diagnostics upload failed"),
        }
        tokio::select! {
            _ = sleep(Duration::from_secs(60)) => {}
            _ = shutdown.changed() => return,
        }
    }
}

pub async fn run_agent_control(
    settings: TransportSettings,
    recording_enabled: Arc<AtomicBool>,
    control_revision: Arc<AtomicU64>,
    mut shutdown: watch::Receiver<bool>,
) {
    let Ok(client) = Client::builder().timeout(Duration::from_secs(10)).build() else {
        error!("failed to build control HTTP client");
        return;
    };
    let endpoint = format!(
        "{}/api/agent/control/{}",
        settings.server_api_base_url,
        url::form_urlencoded::byte_serialize(settings.device_id.as_bytes()).collect::<String>()
    );
    loop {
        if *shutdown.borrow() {
            return;
        }
        let backoff = match client
            .get(&endpoint)
            .bearer_auth(&settings.api_token)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(control) = resp.json::<AgentControlResponse>().await {
                    let desired = control.recording.desired_enabled;
                    let revision = control.recording.revision;
                    let changed = recording_enabled.swap(desired, Ordering::AcqRel) != desired
                        || control_revision.swap(revision, Ordering::AcqRel) != revision;
                    if changed {
                        info!(enabled = desired, revision, "recording control applied");
                        if let Err(err) =
                            persist_control_cache(&settings.spool_dir, desired, revision).await
                        {
                            warn!(error = %err, "failed to persist control cache");
                        }
                    }
                    if let Some(policy) = control.policy {
                        let prev_shot = settings
                            .live_policy
                            .screenshots_enabled
                            .swap(policy.screenshots_enabled, Ordering::AcqRel);
                        let prev_cd = settings
                            .live_policy
                            .screenshot_cooldown_secs
                            .swap(policy.screenshot_cooldown_secs.clamp(15, 3_600), Ordering::AcqRel);
                        if prev_shot != policy.screenshots_enabled
                            || prev_cd != policy.screenshot_cooldown_secs.clamp(15, 3_600)
                        {
                            info!(
                                screenshots_enabled = policy.screenshots_enabled,
                                screenshot_cooldown_secs = policy.screenshot_cooldown_secs,
                                "capture policy hot-updated from server"
                            );
                        }
                    }
                    if control.recording.applied_enabled != Some(desired)
                        || control.recording.acknowledged_at.is_none()
                    {
                        let _ = client
                            .post(&endpoint)
                            .bearer_auth(&settings.api_token)
                            .json(&serde_json::json!({ "enabled": desired, "revision": revision }))
                            .send()
                            .await;
                    }
                }
                Duration::from_secs(5)
            }
            Ok(resp) if resp.status() == StatusCode::UNAUTHORIZED => {
                error!("server rejected agent token while polling control; backing off 60s");
                Duration::from_secs(60)
            }
            Ok(resp) => {
                warn!(status = %resp.status(), "control poll failed; retaining last state");
                Duration::from_secs(10)
            }
            Err(err) => {
                warn!(error = %err, "control poll unavailable; retaining last state");
                Duration::from_secs(10)
            }
        };
        tokio::select! {
            _ = sleep(backoff) => {}
            _ = shutdown.changed() => return,
        }
    }
}

pub async fn run_transport(
    settings: TransportSettings,
    mut rx: mpsc::Receiver<ActivityEvent>,
) -> Result<()> {
    let spool = DeliverySpool::new(settings.spool_dir.clone(), &settings.spool);
    let intake_closed = Arc::new(AtomicBool::new(false));
    let uploader = tokio::spawn(run_uploader(
        settings.server_api_base_url,
        settings.api_token,
        spool.clone(),
        Arc::clone(&intake_closed),
    ));
    let mut last_screenshot_at: Option<Instant> = None;

    while let Some(event) = rx.recv().await {
        let mut effective_screenshots = settings.screenshots.clone();
        effective_screenshots.enabled = settings
            .live_policy
            .screenshots_enabled
            .load(Ordering::Acquire);
        effective_screenshots.cooldown_secs = settings
            .live_policy
            .screenshot_cooldown_secs
            .load(Ordering::Acquire)
            .clamp(15, 3_600);
        let shot = if should_capture_screenshot(&event, &effective_screenshots, last_screenshot_at)
        {
            match screenshot::capture(&effective_screenshots, &event).await {
                Ok(captured) => {
                    last_screenshot_at = Some(Instant::now());
                    Some(captured)
                }
                Err(err) => {
                    warn!(event_id = %event.event_id, error = %err, "screenshot capture skipped");
                    None
                }
            }
        } else {
            None
        };

        loop {
            match spool.persist(event.clone(), shot.clone()).await {
                Ok(()) => break,
                Err(err) => {
                    warn!(event_id = %event.event_id, error = %err, "spool persist failed; applying backpressure");
                    sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    intake_closed.store(true, Ordering::Release);
    spool.changed.notify_waiters();
    uploader
        .await
        .map_err(|err| anyhow!("uploader task failed: {err}"))?
}

enum SendError {
    Transient(anyhow::Error),
    Permanent(anyhow::Error),
}

async fn run_uploader(
    server_api_base_url: String,
    api_token: String,
    spool: DeliverySpool,
    intake_closed: Arc<AtomicBool>,
) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(15)).build()?;
    let max_retry_delay = Duration::from_secs(30);
    let mut retry_delay = Duration::from_secs(2);
    let activity_endpoint = format!("{server_api_base_url}/api/agent/activity");

    loop {
        let Some(item) = spool.oldest().await? else {
            if intake_closed.load(Ordering::Acquire) {
                return Ok(());
            }
            spool.changed.notified().await;
            continue;
        };

        let event = &item.manifest.event;
        let result = async {
            send_activity(&client, &activity_endpoint, &api_token, event).await?;
            if let Some(shot) = &item.manifest.screenshot {
                let bytes = fs::read(item.path.join(&shot.file_name))
                    .await
                    .map_err(|err| SendError::Permanent(err.into()))?;
                upload_screenshot(
                    &client,
                    &server_api_base_url,
                    &api_token,
                    &event.event_id,
                    &shot.mime_type,
                    bytes,
                )
                .await?;
            }
            Ok::<(), SendError>(())
        }
        .await;

        match result {
            Ok(()) => {
                spool.remove(&item).await?;
                retry_delay = Duration::from_secs(2);
            }
            Err(SendError::Permanent(err)) => {
                warn!(event_id = %event.event_id, error = %err, "quarantining permanently rejected spool item");
                spool.quarantine(&item, &err.to_string()).await?;
                retry_delay = Duration::from_secs(2);
            }
            Err(SendError::Transient(err)) => {
                warn!(event_id = %event.event_id, error = %err, delay_secs = retry_delay.as_secs(), "delivery failed; retaining spool item");
                sleep(retry_delay).await;
                retry_delay = std::cmp::min(max_retry_delay, retry_delay.saturating_mul(2));
            }
        }
    }
}

fn should_capture_screenshot(
    event: &ActivityEvent,
    config: &ScreenshotConfig,
    last_capture: Option<Instant>,
) -> bool {
    config.enabled
        && matches!(event.kind, ActivityKind::ForegroundChanged)
        && event.presence == PresenceState::Active
        && !event.app.id.starts_with("privacy.anonymized:")
        && !event.app.id.starts_with("system.")
        && last_capture
            .map(|at| at.elapsed() >= Duration::from_secs(config.cooldown_secs))
            .unwrap_or(true)
}

fn is_permanent_client_status(status: StatusCode) -> bool {
    status.is_client_error()
        && !matches!(
            status,
            StatusCode::UNAUTHORIZED
                | StatusCode::FORBIDDEN
                | StatusCode::REQUEST_TIMEOUT
                | StatusCode::TOO_MANY_REQUESTS
        )
}

async fn send_activity(
    client: &Client,
    endpoint: &str,
    api_token: &str,
    event: &ActivityEvent,
) -> std::result::Result<(), SendError> {
    let response = client
        .post(endpoint)
        .bearer_auth(api_token)
        .json(event)
        .send()
        .await
        .map_err(|err| SendError::Transient(err.into()))?;
    if response.status().is_success() {
        info!(app_id = %event.app.id, event_id = %event.event_id, "event uploaded");
        return Ok(());
    }
    let status = response.status();
    let detail = response.text().await.unwrap_or_default();
    let err = anyhow!("server returned HTTP {status}: {detail}");
    if is_permanent_client_status(status) {
        Err(SendError::Permanent(err))
    } else if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        // Keep retrying slowly after operator fixes token rather than dropping user data.
        bail_transient(err)
    } else {
        Err(SendError::Transient(err))
    }
}

fn bail_transient(err: anyhow::Error) -> std::result::Result<(), SendError> {
    Err(SendError::Transient(err))
}

async fn upload_screenshot(
    client: &Client,
    server_api_base_url: &str,
    api_token: &str,
    event_id: &str,
    mime_type: &str,
    bytes: Vec<u8>,
) -> std::result::Result<(), SendError> {
    let endpoint = format!("{server_api_base_url}/api/agent/screenshots/{event_id}");
    let response = client
        .post(endpoint)
        .bearer_auth(api_token)
        .header(reqwest::header::CONTENT_TYPE, mime_type)
        .body(bytes)
        .send()
        .await
        .map_err(|err| SendError::Transient(err.into()))?;
    if response.status().is_success() {
        return Ok(());
    }
    let status = response.status();
    let detail = response.text().await.unwrap_or_default();
    let err = anyhow!("screenshot upload returned HTTP {status}: {detail}");
    if is_permanent_client_status(status) {
        Err(SendError::Permanent(err))
    } else {
        Err(SendError::Transient(err))
    }
}
