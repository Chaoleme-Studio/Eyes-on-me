//! Multi-device fleet monitoring & executive fleet report engine (zero migration, N+1-free).

use std::collections::{BTreeMap, HashMap, HashSet};

use eyes_on_me_core::{
    categorize::classify_activity,
    duration::{MAX_ACTIVITY_CONTINUITY, compute_activity_durations, effective_segment_bounds},
    focus::compute_focus_metrics,
    privacy::normalize_display_app_name,
    project::ProjectResolver,
};
use eyes_on_me_shared::{
    ActivityEvent, ActivityKind, AgentDiagnostics, DeviceRecordingState, DeviceStatus,
    FleetAnomaly, FleetAppSlice, FleetDeviceLive, FleetDeviceSummaryRow, FleetExecutiveSummary,
    FleetLiveResponse, FleetLiveSummary, FleetRecentActivity, FleetReportResponse,
    FleetSharedBucket, FleetTagSlice, PresenceState, ScreenshotRecord,
};
use time::{Duration, OffsetDateTime};

use crate::app_state::{AnalysisRange, AppState};

struct RawDeviceState<'a> {
    device_id: String,
    events: Vec<&'a ActivityEvent>,
    latest_event: Option<&'a ActivityEvent>,
    status: Option<DeviceStatus>,
    recording: DeviceRecordingState,
    diagnostics: Option<AgentDiagnostics>,
    latest_screenshot: Option<ScreenshotRecord>,
    last_seen: OffsetDateTime,
}

fn duration_between_ms(start: OffsetDateTime, end: OffsetDateTime) -> u64 {
    (end - start)
        .whole_milliseconds()
        .max(0)
        .try_into()
        .unwrap_or(0)
}

fn clean_app(raw: &str) -> String {
    let norm = normalize_display_app_name(raw);
    if norm.trim().is_empty() {
        raw.trim().to_string()
    } else {
        norm
    }
}

fn headline_for(event: &ActivityEvent) -> String {
    if let Some(title) = event
        .browser
        .as_ref()
        .and_then(|b| b.page_title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return title.to_string();
    }
    if let Some(title) = event
        .window_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return title.to_string();
    }
    clean_app(&event.app.name)
}

fn offline_threshold_secs(state: &AppState) -> i64 {
    let policy = state.capture_policy();
    let base = policy.coalesce_window_secs.max(policy.heartbeat_secs.saturating_mul(3));
    base.max(240) as i64
}

fn derive_online_state(
    now: OffsetDateTime,
    last_seen: OffsetDateTime,
    latest_event: Option<&ActivityEvent>,
    offline_after_secs: i64,
) -> &'static str {
    if (now - last_seen).whole_seconds() > offline_after_secs {
        return "offline";
    }
    match latest_event.map(|ev| ev.presence) {
        Some(PresenceState::Locked) => "locked",
        Some(PresenceState::Idle) => "idle",
        Some(PresenceState::Active) => "online",
        None => "offline",
    }
}

fn derive_live_summary(
    online_state: &str,
    recording: &DeviceRecordingState,
    latest_event: Option<&ActivityEvent>,
    status: Option<&DeviceStatus>,
) -> String {
    if !recording.desired_enabled {
        return "采集已暂停".to_string();
    }
    if online_state == "offline" {
        return match latest_event {
            Some(ev) => format!("离线前：{}", headline_for(ev)),
            None => "尚无活动上报".to_string(),
        };
    }
    if online_state == "locked" {
        return "屏幕已锁定".to_string();
    }
    if online_state == "idle" {
        return "当前空闲中".to_string();
    }
    if let Some(ev) = latest_event {
        let app = clean_app(&ev.app.name);
        let title = headline_for(ev);
        if let Some(domain) = ev
            .browser
            .as_ref()
            .and_then(|b| b.domain.as_deref())
            .filter(|d| !d.is_empty())
        {
            return format!("{app} · {title} ({domain})");
        }
        return if title == app {
            format!("正在使用 {app}")
        } else {
            format!("{app} · {title}")
        };
    }
    status
        .map(|s| s.status_text.clone())
        .unwrap_or_else(|| "在线等待活动".to_string())
}

fn collect_health_alerts(
    online_state: &str,
    recording: &DeviceRecordingState,
    diagnostics: Option<&AgentDiagnostics>,
) -> Vec<String> {
    let mut alerts = Vec::new();
    if !recording.desired_enabled {
        alerts.push("paused".to_string());
    } else if recording.applied_enabled == Some(false) {
        alerts.push("pause_drift".to_string());
    }
    if let Some(diag) = diagnostics {
        if matches!(
            diag.accessibility_permission.as_str(),
            "denied" | "not_granted" | "missing"
        ) {
            alerts.push("missing_accessibility".to_string());
        }
        if diag.screenshot_enabled
            && matches!(
                diag.screen_capture_permission.as_str(),
                "denied" | "not_granted" | "missing"
            )
        {
            alerts.push("missing_screen_recording".to_string());
        }
        if diag.spool_pending >= 20 {
            alerts.push(format!("spool_backlog:{}", diag.spool_pending));
        }
    }
    if online_state == "offline" && recording.desired_enabled {
        alerts.push("offline".to_string());
    }
    alerts
}

/// Computes live fleet cards in 2–3 batched SQLite queries (zero N+1 across 100+ devices).
pub async fn load_fleet_live(
    state: &AppState,
    range: AnalysisRange,
) -> anyhow::Result<FleetLiveResponse> {
    let now = OffsetDateTime::now_utc();
    // Bound live queries to at most 24h unless a shorter window is chosen so index scans stay instant.
    let effective_range = match range {
        AnalysisRange::All | AnalysisRange::LastMonth | AnalysisRange::LastWeek => {
            AnalysisRange::Today
        }
        other => other,
    };
    let window_start = effective_range.window_start(now).unwrap_or(now - Duration::hours(24));
    let query_start = window_start - MAX_ACTIVITY_CONTINUITY;

    let pool = state.pool();
    let (metadata, activities, latest_shots, settings) = tokio::try_join!(
        crate::db::load_fleet_device_metadata(&pool),
        crate::db::load_activities_between(&pool, query_start, now),
        crate::db::load_latest_screenshots_by_device(&pool),
        crate::governance::effective_settings(&pool),
    )?;

    let snapshot = state.snapshot();
    let heartbeats = state.all_last_heartbeats();
    let offline_after = offline_threshold_secs(state);
    let resolver = ProjectResolver::from_projects(&settings.project_rules);

    let mut events_by_device: HashMap<&str, Vec<&ActivityEvent>> = HashMap::new();
    for ev in &activities {
        events_by_device
            .entry(ev.device_id.as_str())
            .or_default()
            .push(ev);
    }

    let snapshot_by_device: HashMap<&str, &ActivityEvent> = snapshot
        .devices
        .iter()
        .map(|ev| (ev.device_id.as_str(), ev))
        .collect();

    let mut raw_map: BTreeMap<String, RawDeviceState<'_>> = BTreeMap::new();

    for meta in metadata {
        let device_id = meta.device_id;
        let last_seen = [
            meta.status.as_ref().map(|s| s.ts),
            meta.diagnostics.as_ref().and_then(|d| {
                OffsetDateTime::parse(
                    &d.updated_at,
                    &time::format_description::well_known::Rfc3339,
                )
                .ok()
            }),
            snapshot_by_device.get(device_id.as_str()).map(|e| e.ts),
            heartbeats.get(&device_id).copied(),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(now - Duration::days(365));

        let recording = meta.recording.unwrap_or_else(|| DeviceRecordingState {
            device_id: device_id.clone(),
            desired_enabled: true,
            applied_enabled: None,
            revision: 0,
            updated_at: last_seen,
            acknowledged_at: None,
        });

        raw_map.insert(
            device_id.clone(),
            RawDeviceState {
                latest_event: snapshot_by_device.get(device_id.as_str()).copied(),
                events: events_by_device.remove(device_id.as_str()).unwrap_or_default(),
                status: meta.status,
                recording,
                diagnostics: meta.diagnostics,
                latest_screenshot: latest_shots.get(&device_id).cloned(),
                last_seen,
                device_id,
            },
        );
    }

    // Include any device that only appeared in memory/events so far.
    for (device_id, evs) in events_by_device {
        let latest = evs.last().copied();
        let last_seen = [
            latest.map(|e| e.ts),
            snapshot_by_device.get(device_id).map(|e| e.ts),
            heartbeats.get(device_id).copied(),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(now);
        raw_map.insert(
            device_id.to_string(),
            RawDeviceState {
                device_id: device_id.to_string(),
                events: evs,
                latest_event: latest.or_else(|| snapshot_by_device.get(device_id).copied()),
                status: None,
                recording: DeviceRecordingState {
                    device_id: device_id.to_string(),
                    desired_enabled: true,
                    applied_enabled: None,
                    revision: 0,
                    updated_at: last_seen,
                    acknowledged_at: None,
                },
                diagnostics: None,
                latest_screenshot: latest_shots.get(device_id).cloned(),
                last_seen,
            },
        );
    }

    let mut devices = Vec::with_capacity(raw_map.len());
    let mut summary = FleetLiveSummary::default();

    for raw in raw_map.into_values() {
        let latest_ev = raw.events.last().copied().or(raw.latest_event);
        let online_state = derive_online_state(now, raw.last_seen, latest_ev, offline_after);

        let mut total_tracked_ms = 0u64;
        let mut idle_tracked_ms = 0u64;
        let mut locked_tracked_ms = 0u64;
        let mut app_ms: HashMap<String, u64> = HashMap::new();
        let mut cat_ms: HashMap<String, (String, String, u64)> = HashMap::new();
        let mut domain_ms: HashMap<String, u64> = HashMap::new();
        let mut project_ms: HashMap<String, (String, String, u64)> = HashMap::new();
        let mut durations_by_id: HashMap<String, u64> = HashMap::new();
        let mut owned_events: Vec<ActivityEvent> = Vec::with_capacity(raw.events.len());

        for (idx, ev) in raw.events.iter().enumerate() {
            owned_events.push((*ev).clone());
            let next_ts = raw.events.get(idx + 1).map(|n| n.ts).unwrap_or(now);
            let Some((s, e)) =
                effective_segment_bounds(ev.ts, next_ts, Some(window_start), now)
            else {
                continue;
            };
            let ms = duration_between_ms(s, e);
            if ms == 0 {
                continue;
            }
            durations_by_id.insert(ev.event_id.clone(), ms);
            match ev.presence {
                PresenceState::Idle => {
                    idle_tracked_ms += ms;
                    continue;
                }
                PresenceState::Locked => {
                    locked_tracked_ms += ms;
                    continue;
                }
                PresenceState::Active => {}
            }
            total_tracked_ms += ms;
            *app_ms.entry(clean_app(&ev.app.name)).or_insert(0) += ms;

            let cat = classify_activity(ev, &settings.category_rules);
            cat_ms
                .entry(cat.key)
                .and_modify(|entry| entry.2 += ms)
                .or_insert((cat.label, cat.color, ms));

            if let Some(domain) = ev
                .browser
                .as_ref()
                .and_then(|b| b.domain.as_deref())
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                *domain_ms.entry(domain.to_string()).or_insert(0) += ms;
            }

            if let Some(project) = resolver.resolve(ev) {
                project_ms
                    .entry(project.key.clone())
                    .and_modify(|entry| entry.2 += ms)
                    .or_insert((project.name.clone(), project.color.clone(), ms));
            }
        }

        let focus = compute_focus_metrics(
            &owned_events,
            Some(window_start),
            now,
            &settings.category_rules,
        );

        let mut top_apps_raw: Vec<(String, u64)> = app_ms.into_iter().collect();
        top_apps_raw.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let denom = total_tracked_ms.max(1) as f64;
        let top_apps: Vec<FleetAppSlice> = top_apps_raw
            .into_iter()
            .take(3)
            .map(|(name, ms)| FleetAppSlice {
                name,
                total_tracked_ms: ms,
                share: ms as f64 / denom,
            })
            .collect();

        // Build up to 3 high-signal tags: prefer top project, top category, top domain.
        let mut top_tags: Vec<FleetTagSlice> = Vec::with_capacity(3);
        if let Some((_, (name, color, ms))) = project_ms
            .into_iter()
            .max_by(|a, b| a.1.2.cmp(&b.1.2).then_with(|| b.1.0.cmp(&a.1.0)))
        {
            top_tags.push(FleetTagSlice {
                kind: "project".to_string(),
                label: name,
                color,
                total_tracked_ms: ms,
            });
        }
        if let Some((_, (label, color, ms))) = cat_ms
            .into_iter()
            .max_by(|a, b| a.1.2.cmp(&b.1.2).then_with(|| b.1.0.cmp(&a.1.0)))
        {
            top_tags.push(FleetTagSlice {
                kind: "category".to_string(),
                label,
                color,
                total_tracked_ms: ms,
            });
        }
        if let Some((domain, ms)) = domain_ms
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        {
            top_tags.push(FleetTagSlice {
                kind: "domain".to_string(),
                label: domain,
                color: "#2563EB".to_string(),
                total_tracked_ms: ms,
            });
        }
        top_tags.truncate(3);

        let mut recent_activities: Vec<FleetRecentActivity> = raw
            .events
            .iter()
            .rev()
            .filter(|ev| !matches!(ev.kind, ActivityKind::ActivitySample))
            .take(8)
            .map(|ev| FleetRecentActivity {
                event_id: ev.event_id.clone(),
                ts: ev.ts,
                kind: ev.kind.clone(),
                app_name: clean_app(&ev.app.name),
                title: headline_for(ev),
                domain: ev.browser.as_ref().and_then(|b| b.domain.clone()),
                url: ev.browser.as_ref().and_then(|b| b.url.clone()),
                presence: ev.presence,
                duration_ms: durations_by_id.get(&ev.event_id).copied().unwrap_or(0),
            })
            .collect();
        if recent_activities.is_empty()
            && let Some(ev) = latest_ev
        {
            recent_activities.push(FleetRecentActivity {
                event_id: ev.event_id.clone(),
                ts: ev.ts,
                kind: ev.kind.clone(),
                app_name: clean_app(&ev.app.name),
                title: headline_for(ev),
                domain: ev.browser.as_ref().and_then(|b| b.domain.clone()),
                url: ev.browser.as_ref().and_then(|b| b.url.clone()),
                presence: ev.presence,
                duration_ms: durations_by_id.get(&ev.event_id).copied().unwrap_or(0),
            });
        }

        let current_duration_ms = latest_ev
            .map(|ev| duration_between_ms(ev.ts, now))
            .unwrap_or(0);
        let agent_name = latest_ev
            .map(|e| e.agent_name.clone())
            .or_else(|| raw.status.as_ref().map(|s| s.agent_name.clone()))
            .or_else(|| raw.diagnostics.as_ref().map(|d| d.agent_name.clone()))
            .unwrap_or_else(|| "unknown".to_string());
        let platform = latest_ev
            .map(|e| format!("{:?}", e.platform).to_ascii_lowercase())
            .or_else(|| raw.status.as_ref().map(|s| format!("{:?}", s.platform).to_ascii_lowercase()))
            .or_else(|| raw.diagnostics.as_ref().map(|d| d.platform.clone()))
            .unwrap_or_else(|| "unknown".to_string());

        let health_alerts =
            collect_health_alerts(online_state, &raw.recording, raw.diagnostics.as_ref());
        let live_summary = derive_live_summary(
            online_state,
            &raw.recording,
            latest_ev,
            raw.status.as_ref(),
        );

        summary.total_devices += 1;
        summary.total_tracked_ms += total_tracked_ms;
        if !raw.recording.desired_enabled {
            summary.paused_count += 1;
        } else {
            match online_state {
                "online" => summary.online_count += 1,
                "idle" => summary.idle_count += 1,
                "locked" => summary.locked_count += 1,
                _ => summary.offline_count += 1,
            }
        }
        if !health_alerts.is_empty() {
            summary.anomaly_count += 1;
        }

        devices.push(FleetDeviceLive {
            device_id: raw.device_id,
            agent_name,
            platform,
            last_seen: raw.last_seen,
            online_state: online_state.to_string(),
            total_tracked_ms,
            idle_tracked_ms,
            locked_tracked_ms,
            focus_score: focus.focus_score,
            switches_per_hour: focus.switches_per_hour,
            current_duration_ms,
            current_activity: latest_ev.cloned(),
            live_summary,
            top_apps,
            top_tags,
            recent_activities,
            latest_screenshot: raw.latest_screenshot,
            recording: raw.recording,
            latest_status: raw.status,
            diagnostics: raw.diagnostics,
            health_alerts,
        });
    }

    devices.sort_by(|a, b| {
        let rank = |d: &FleetDeviceLive| -> u8 {
            if !d.recording.desired_enabled {
                3
            } else {
                match d.online_state.as_str() {
                    "online" => 0,
                    "idle" => 1,
                    "locked" => 2,
                    _ => 4,
                }
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.total_tracked_ms.cmp(&a.total_tracked_ms))
            .then_with(|| b.last_seen.cmp(&a.last_seen))
    });

    Ok(FleetLiveResponse {
        generated_at: now,
        range: format!("{effective_range:?}").to_ascii_lowercase(),
        summary,
        devices,
    })
}

/// Generates a cluster-wide executive summary report for any date/range (zero migration, N+1-free).
pub async fn generate_fleet_report(
    state: &AppState,
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
    label: String,
) -> anyhow::Result<FleetReportResponse> {
    let now = OffsetDateTime::now_utc();
    let effective_end = window_end.min(now);
    let query_start = window_start - MAX_ACTIVITY_CONTINUITY;

    let pool = state.pool();
    let (metadata, activities, settings) = tokio::try_join!(
        crate::db::load_fleet_device_metadata(&pool),
        crate::db::load_activities_between(&pool, query_start, effective_end),
        crate::governance::effective_settings(&pool),
    )?;

    let heartbeats = state.all_last_heartbeats();
    let offline_after = offline_threshold_secs(state);

    let mut events_by_device: HashMap<String, Vec<ActivityEvent>> = HashMap::new();
    for ev in activities {
        events_by_device
            .entry(ev.device_id.clone())
            .or_default()
            .push(ev);
    }

    let mut meta_by_device: BTreeMap<String, crate::db::FleetDeviceMetadata> = metadata
        .into_iter()
        .map(|m| (m.device_id.clone(), m))
        .collect();
    for dev_id in events_by_device.keys() {
        meta_by_device.entry(dev_id.clone()).or_insert_with(|| {
            crate::db::FleetDeviceMetadata {
                device_id: dev_id.clone(),
                status: None,
                recording: None,
                diagnostics: None,
            }
        });
    }

    let mut leaderboard: Vec<FleetDeviceSummaryRow> = Vec::with_capacity(meta_by_device.len());
    let mut app_totals: HashMap<String, (HashSet<String>, u64)> = HashMap::new();
    let mut domain_totals: HashMap<String, (HashSet<String>, u64)> = HashMap::new();
    let mut cat_totals: HashMap<String, (HashSet<String>, u64)> = HashMap::new();
    let mut anomalies: Vec<FleetAnomaly> = Vec::new();

    let mut total_fleet_ms = 0u64;
    let mut total_idle_ms = 0u64;
    let mut total_locked_ms = 0u64;
    let mut weighted_focus_num = 0u128;
    let mut switch_sum = 0u64;
    let mut active_device_count = 0usize;
    let mut online_count = 0usize;
    let mut idle_count = 0usize;
    let mut locked_count = 0usize;
    let mut paused_count = 0usize;
    let mut offline_count = 0usize;

    for (device_id, meta) in meta_by_device {
        let evs = events_by_device.remove(&device_id).unwrap_or_default();
        let latest = evs.last();
        let last_seen = [
            latest.map(|e| e.ts),
            meta.status.as_ref().map(|s| s.ts),
            heartbeats.get(&device_id).copied(),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(window_start);
        let online_state = derive_online_state(now, last_seen, latest, offline_after);
        let recording_enabled = meta.recording.as_ref().is_none_or(|r| r.desired_enabled);

        let durations = compute_activity_durations(&evs, Some(window_start), effective_end);
        let mut dev_active_ms = 0u64;
        let mut dev_idle_ms = 0u64;
        let mut dev_locked_ms = 0u64;
        let mut dev_apps: HashMap<String, u64> = HashMap::new();
        let mut dev_domains: HashMap<String, u64> = HashMap::new();

        for ev in &evs {
            let ms = durations.get(&ev.event_id).copied().unwrap_or(0);
            if ms == 0 {
                continue;
            }
            match ev.presence {
                PresenceState::Idle => {
                    dev_idle_ms += ms;
                    continue;
                }
                PresenceState::Locked => {
                    dev_locked_ms += ms;
                    continue;
                }
                PresenceState::Active => {}
            }
            dev_active_ms += ms;
            let app = clean_app(&ev.app.name);
            *dev_apps.entry(app.clone()).or_insert(0) += ms;
            let app_entry = app_totals.entry(app).or_default();
            app_entry.0.insert(device_id.clone());
            app_entry.1 += ms;

            let cat = classify_activity(ev, &settings.category_rules);
            let cat_entry = cat_totals.entry(cat.label).or_default();
            cat_entry.0.insert(device_id.clone());
            cat_entry.1 += ms;

            if let Some(domain) = ev
                .browser
                .as_ref()
                .and_then(|b| b.domain.as_deref())
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                *dev_domains.entry(domain.to_string()).or_insert(0) += ms;
                let dom_entry = domain_totals.entry(domain.to_string()).or_default();
                dom_entry.0.insert(device_id.clone());
                dom_entry.1 += ms;
            }
        }

        let focus = compute_focus_metrics(&evs, Some(window_start), effective_end, &settings.category_rules);
        let top_app = dev_apps
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .map(|(k, _)| k);
        let top_domain = dev_domains
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .map(|(k, _)| k);

        total_fleet_ms += dev_active_ms;
        total_idle_ms += dev_idle_ms;
        total_locked_ms += dev_locked_ms;
        if dev_active_ms > 0 {
            active_device_count += 1;
            weighted_focus_num += u128::from(focus.focus_score) * u128::from(dev_active_ms);
            switch_sum += u64::from(focus.switches_per_hour);
        }
        if !recording_enabled {
            paused_count += 1;
            anomalies.push(FleetAnomaly {
                severity: "warning".to_string(),
                kind: "paused".to_string(),
                device_id: device_id.clone(),
                message: "设备采集处于暂停状态".to_string(),
            });
        } else {
            match online_state {
                "online" => online_count += 1,
                "idle" => idle_count += 1,
                "locked" => locked_count += 1,
                _ => {
                    offline_count += 1;
                    if dev_active_ms == 0 || (now - last_seen).whole_seconds() > 7200 {
                        anomalies.push(FleetAnomaly {
                            severity: "info".to_string(),
                            kind: "offline".to_string(),
                            device_id: device_id.clone(),
                            message: "设备已超过 2 小时未上报或当日无活跃数据".to_string(),
                        });
                    }
                }
            }
        }
        if dev_active_ms >= 30 * 60 * 1000 && focus.switches_per_hour >= 15 {
            anomalies.push(FleetAnomaly {
                severity: "warning".to_string(),
                kind: "high_switching".to_string(),
                device_id: device_id.clone(),
                message: format!("上下文切换偏高（{}/小时）", focus.switches_per_hour),
            });
        }
        if dev_active_ms >= 30 * 60 * 1000 && focus.focus_score < 40 {
            anomalies.push(FleetAnomaly {
                severity: "warning".to_string(),
                kind: "low_focus".to_string(),
                device_id: device_id.clone(),
                message: format!("专注评分偏低（{}/100）", focus.focus_score),
            });
        }
        if let Some(diag) = &meta.diagnostics
            && diag.spool_pending >= 20
        {
            anomalies.push(FleetAnomaly {
                severity: "critical".to_string(),
                kind: "spool_backlog".to_string(),
                device_id: device_id.clone(),
                message: format!("离线队列积压 {} 条待上报", diag.spool_pending),
            });
        }

        leaderboard.push(FleetDeviceSummaryRow {
            device_id,
            agent_name: latest
                .map(|e| e.agent_name.clone())
                .or_else(|| meta.status.as_ref().map(|s| s.agent_name.clone()))
                .unwrap_or_else(|| "unknown".to_string()),
            platform: latest
                .map(|e| format!("{:?}", e.platform).to_ascii_lowercase())
                .or_else(|| meta.status.as_ref().map(|s| format!("{:?}", s.platform).to_ascii_lowercase()))
                .unwrap_or_else(|| "unknown".to_string()),
            online_state: online_state.to_string(),
            recording_enabled,
            total_tracked_ms: dev_active_ms,
            idle_tracked_ms: dev_idle_ms,
            locked_tracked_ms: dev_locked_ms,
            focus_score: focus.focus_score,
            switches_per_hour: focus.switches_per_hour,
            top_app,
            top_domain,
            last_seen,
        });
    }

    leaderboard.sort_by(|a, b| {
        b.total_tracked_ms
            .cmp(&a.total_tracked_ms)
            .then_with(|| b.last_seen.cmp(&a.last_seen))
    });

    let total_denom = total_fleet_ms.max(1) as f64;
    let finalize_shared = |map: HashMap<String, (HashSet<String>, u64)>, limit: usize| {
        let mut list: Vec<FleetSharedBucket> = map
            .into_iter()
            .map(|(label, (devs, ms))| FleetSharedBucket {
                label,
                device_count: devs.len(),
                total_tracked_ms: ms,
                share: ms as f64 / total_denom,
            })
            .collect();
        list.sort_by(|a, b| b.total_tracked_ms.cmp(&a.total_tracked_ms).then_with(|| a.label.cmp(&b.label)));
        list.truncate(limit);
        list
    };

    let shared_top_apps = finalize_shared(app_totals, 10);
    let shared_top_domains = finalize_shared(domain_totals, 10);
    let shared_categories = finalize_shared(cat_totals, 10);

    let weighted_focus_score = if total_fleet_ms > 0 {
        (weighted_focus_num / u128::from(total_fleet_ms)).min(100) as u8
    } else {
        0
    };
    let avg_switches_per_hour = if active_device_count > 0 {
        (switch_sum / active_device_count as u64) as u32
    } else {
        0
    };

    let executive_summary = FleetExecutiveSummary {
        total_devices: leaderboard.len(),
        active_device_count,
        online_count,
        idle_count,
        locked_count,
        paused_count,
        offline_count,
        total_fleet_ms,
        total_idle_ms,
        total_locked_ms,
        weighted_focus_score,
        avg_switches_per_hour,
    };

    let markdown = render_fleet_markdown(
        &label,
        &executive_summary,
        &leaderboard,
        &shared_top_apps,
        &shared_top_domains,
        &anomalies,
    );

    Ok(FleetReportResponse {
        label,
        window_start,
        window_end: effective_end,
        generated_at: now,
        executive_summary,
        device_leaderboard: leaderboard,
        shared_top_apps,
        shared_top_domains,
        shared_categories,
        anomalies,
        markdown,
    })
}

fn fmt_dur(ms: u64) -> String {
    let mins = ms / 60_000;
    let h = mins / 60;
    let m = mins % 60;
    if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

fn render_fleet_markdown(
    label: &str,
    summary: &FleetExecutiveSummary,
    rows: &[FleetDeviceSummaryRow],
    apps: &[FleetSharedBucket],
    domains: &[FleetSharedBucket],
    anomalies: &[FleetAnomaly],
) -> String {
    let mut md = String::new();
    md.push_str(&format!("# 集群监控汇总报告 · {label}\n\n"));
    md.push_str("## 总览指标\n\n");
    md.push_str(&format!(
        "- 接入设备：**{} 台**（今日活跃 {} 台 / 在线 {} / 空闲 {} / 锁屏 {} / 暂停 {} / 离线 {}）\n",
        summary.total_devices,
        summary.active_device_count,
        summary.online_count,
        summary.idle_count,
        summary.locked_count,
        summary.paused_count,
        summary.offline_count,
    ));
    md.push_str(&format!(
        "- 集群累计活跃：**{}**（空闲 {} · 锁屏 {}）\n",
        fmt_dur(summary.total_fleet_ms),
        fmt_dur(summary.total_idle_ms),
        fmt_dur(summary.total_locked_ms),
    ));
    md.push_str(&format!(
        "- 加权专注评分：**{}/100** · 平均切换频次：**{} 次/小时**\n\n",
        summary.weighted_focus_score, summary.avg_switches_per_hour
    ));

    if !anomalies.is_empty() {
        md.push_str("## 异常与关注项\n\n");
        for item in anomalies.iter().take(20) {
            md.push_str(&format!(
                "- [{}] `{}`：{}\n",
                item.severity, item.device_id, item.message
            ));
        }
        md.push('\n');
    }

    md.push_str("## 各设备明细排行\n\n");
    md.push_str("| 设备 | 状态 | 活跃时长 | 空闲 | 专注分 | 切换/h | 首要应用 | 首要域名 |\n");
    md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for row in rows {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |\n",
            row.device_id,
            if !row.recording_enabled { "paused" } else { row.online_state.as_str() },
            fmt_dur(row.total_tracked_ms),
            fmt_dur(row.idle_tracked_ms),
            row.focus_score,
            row.switches_per_hour,
            row.top_app.as_deref().unwrap_or("—"),
            row.top_domain.as_deref().unwrap_or("—"),
        ));
    }

    if !apps.is_empty() {
        md.push_str("\n## 集群高频应用\n\n");
        for app in apps.iter().take(8) {
            md.push_str(&format!(
                "- {}：{}（{} 台设备，{:.1}%）\n",
                app.label,
                fmt_dur(app.total_tracked_ms),
                app.device_count,
                app.share * 100.0
            ));
        }
    }

    if !domains.is_empty() {
        md.push_str("\n## 集群高频域名\n\n");
        for d in domains.iter().take(8) {
            md.push_str(&format!(
                "- {}：{}（{} 台设备，{:.1}%）\n",
                d.label,
                fmt_dur(d.total_tracked_ms),
                d.device_count,
                d.share * 100.0
            ));
        }
    }

    md
}
