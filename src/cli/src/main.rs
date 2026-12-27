// Deliberately keep the native console subsystem on Windows so the terminal stays visible.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use anyhow::Result;
use args::{ParseOutcome, print_help};
use eyes_on_me_capture::{CaptureConfig, CaptureHandle, DEFAULT_EVENT_CHANNEL_CAPACITY};
use eyes_on_me_media::transport::{self, TransportSettings};
use eyes_on_me_shared::{ActivityEvent, ActivityKind, PresenceState};
use tokio::sync::{mpsc, watch};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

mod args;

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<()> {
    let cfg = match args::load_from_process()? {
        ParseOutcome::Help => {
            print_help();
            return Ok(());
        }
        ParseOutcome::Version => {
            println!("eyes-on-me-cli {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        ParseOutcome::Run(cfg) => cfg,
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .compact()
        .init();

    let encoded_device = url::form_urlencoded::byte_serialize(cfg.device_id.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    let wall_url = format!("{}/live", cfg.server_api_base_url);
    let device_url = format!("{}/devices/{}", cfg.server_api_base_url, encoded_device);

    println!("============================================================");
    println!("  Eyes on Me CLI v{}", env!("CARGO_PKG_VERSION"));
    println!("  后端地址 : {}", cfg.server_api_base_url);
    println!("  设备标识 : {} ({})", cfg.device_id, cfg.agent_name);
    println!(
        "  上报策略 : 心跳 {}s · 空闲 {}s · 截图 {}",
        cfg.heartbeat_secs,
        cfg.idle_timeout_secs,
        if cfg.screenshots.enabled {
            format!("开启 (冷却 {}s)", cfg.screenshots.cooldown_secs)
        } else {
            "关闭".to_string()
        }
    );
    if let Some(ref loaded) = cfg.config_loaded_from {
        println!("  配置文件 : {}", loaded.display());
    }
    if let Some(ref saved) = cfg.saved_to {
        println!("  已保存至 : {}", saved.display());
    }
    println!("  缓存目录 : {}", cfg.spool_dir.display());
    println!("  ----------------------------------------------------------");
    println!("  实时监控墙 : {wall_url}");
    println!("  本机实时页 : {device_url}");
    println!("============================================================");

    if cfg.token_from_cli {
        warn!("检测到通过 --token 传入密钥；多用户环境下建议改用环境变量 AGENT_API_TOKEN");
    }

    let (cached_recording, cached_revision) = transport::load_control_cache(&cfg.spool_dir);
    let control_revision = Arc::new(AtomicU64::new(cached_revision));

    let (raw_tx, raw_rx) = mpsc::channel::<ActivityEvent>(DEFAULT_EVENT_CHANNEL_CAPACITY);
    let (tx, rx) = mpsc::channel::<ActivityEvent>(DEFAULT_EVENT_CHANNEL_CAPACITY);

    let capture_config = CaptureConfig {
        device_id: cfg.device_id.clone(),
        agent_name: cfg.agent_name.clone(),
        capture_filters: cfg.capture_filters.clone(),
        idle_timeout_secs: cfg.idle_timeout_secs,
        heartbeat_secs: cfg.heartbeat_secs,
        tab_fallback_secs: cfg.tab_fallback_secs,
        start_paused: !cached_recording,
    };

    let capture = CaptureHandle::start(capture_config, raw_tx)?;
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

    let echo_task = tokio::spawn(echo_events(raw_rx, tx, cfg.quiet));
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

    info!("采集已启动，保持此终端窗口打开即可实时查看动态；按 Ctrl+C 安全退出");
    let _ = tokio::signal::ctrl_c().await;
    info!(
        revision = control_revision.load(Ordering::Acquire),
        "收到退出信号，正在刷盘并关闭…"
    );

    let _ = shutdown_tx.send(true);
    if let Err(err) = capture.join() {
        error!(error = %err, "采集线程异常退出");
    }
    let _ = echo_task.await;
    let _ = diagnostics_task.await;
    let _ = control_task.await;
    match transport_task.await {
        Ok(Ok(())) => info!("已刷盘并安全退出"),
        Ok(Err(err)) => error!(error = %err, "上报任务异常退出"),
        Err(err) => error!(error = %err, "上报任务发生 panic"),
    }
    Ok(())
}

/// Forwards every captured event to transport while printing clean, non-spammy
/// status lines to the persistent console window.
async fn echo_events(
    mut raw_rx: mpsc::Receiver<ActivityEvent>,
    tx: mpsc::Sender<ActivityEvent>,
    quiet: bool,
) {
    let mut last_line = String::new();
    let mut repeat_count: u64 = 0;

    while let Some(event) = raw_rx.recv().await {
        if !quiet {
            let line = format_event_line(&event);
            if matches!(event.kind, ActivityKind::ActivitySample) && line == last_line {
                repeat_count += 1;
                if repeat_count % 5 == 0 {
                    info!("(心跳持续中 ×{repeat_count}) {line}");
                }
            } else {
                repeat_count = 0;
                last_line = line.clone();
                info!("{line}");
            }
        }
        if tx.send(event).await.is_err() {
            break;
        }
    }
}

fn format_event_line(event: &ActivityEvent) -> String {
    let state = match event.presence {
        PresenceState::Active => "活跃",
        PresenceState::Idle => "空闲",
        PresenceState::Locked => "锁屏",
    };
    let app = event.app.name.trim();
    if let Some(browser) = &event.browser {
        let title = browser
            .page_title
            .as_deref()
            .or(event.window_title.as_deref())
            .unwrap_or("")
            .trim();
        let domain = browser.domain.as_deref().unwrap_or("").trim();
        if !title.is_empty() && !domain.is_empty() {
            return format!("[{state}] {app} · {title} ({domain})");
        }
        if !title.is_empty() {
            return format!("[{state}] {app} · {title}");
        }
    }
    let title = event.window_title.as_deref().unwrap_or("").trim();
    if title.is_empty() || title == app {
        format!("[{state}] {app}")
    } else {
        format!("[{state}] {app} · {title}")
    }
}
