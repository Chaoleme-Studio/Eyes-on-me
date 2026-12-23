use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use anyhow::Result;
use eyes_on_me_capture::{CaptureConfig, CaptureHandle, DEFAULT_EVENT_CHANNEL_CAPACITY};
use eyes_on_me_media::transport::{self, TransportSettings};
use tokio::sync::{mpsc, watch};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

mod config;

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .compact()
        .init();

    let cfg = config::Config::from_prompt()?;
    info!(
        server_api_base_url = %cfg.server_api_base_url,
        device_id = %cfg.device_id,
        agent_name = %cfg.agent_name,
        "headless agent starting"
    );

    let (cached_recording, cached_revision) = transport::load_control_cache(&cfg.spool_dir);
    let control_revision = Arc::new(AtomicU64::new(cached_revision));
    let (tx, rx) = mpsc::channel(DEFAULT_EVENT_CHANNEL_CAPACITY);

    let capture_config = CaptureConfig {
        device_id: cfg.device_id.clone(),
        agent_name: cfg.agent_name.clone(),
        capture_filters: cfg.capture_filters.clone(),
        idle_timeout_secs: eyes_on_me_capture::DEFAULT_IDLE_TIMEOUT_SECS,
        heartbeat_secs: eyes_on_me_capture::DEFAULT_HEARTBEAT_SECS,
        tab_fallback_secs: eyes_on_me_capture::DEFAULT_TAB_FALLBACK_SECS,
        start_paused: !cached_recording,
    };

    let capture = CaptureHandle::start(capture_config, tx)?;
    let recording_enabled = capture.recording_flag();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let transport_settings = TransportSettings {
        server_api_base_url: cfg.server_api_base_url.clone(),
        api_token: cfg.api_token.clone(),
        device_id: cfg.device_id.clone(),
        agent_name: cfg.agent_name.clone(),
        live_policy: transport::LivePolicy::from_screenshot_config(&cfg.screenshots),
        screenshots: cfg.screenshots.clone(),
        spool: cfg.spool.clone(),
        spool_dir: cfg.spool_dir.clone(),
        privacy_rule_count: cfg.capture_filters.app_rules.len()
            + cfg.capture_filters.domain_rules.len(),
    };

    let diagnostics_task = tokio::spawn(transport::run_diagnostics(
        transport_settings.clone(),
        Arc::clone(&recording_enabled),
        Arc::clone(&control_revision),
        shutdown_rx.clone(),
    ));
    let control_task = tokio::spawn(transport::run_agent_control(
        transport_settings.clone(),
        Arc::clone(&recording_enabled),
        Arc::clone(&control_revision),
        shutdown_rx,
    ));
    let transport_task = tokio::spawn(transport::run_transport(transport_settings, rx));

    info!("agent running; press Ctrl+C to shut down cleanly");
    let _ = tokio::signal::ctrl_c().await;
    info!(
        revision = control_revision.load(Ordering::Acquire),
        "shutdown signal received"
    );

    let _ = shutdown_tx.send(true);
    if let Err(err) = capture.join() {
        error!(error = %err, "capture watcher exited with error");
    }
    let _ = diagnostics_task.await;
    let _ = control_task.await;
    match transport_task.await {
        Ok(Ok(())) => info!("transport flushed and exited cleanly"),
        Ok(Err(err)) => error!(error = %err, "transport exited with error"),
        Err(err) => error!(error = %err, "transport task panicked"),
    }
    Ok(())
}
