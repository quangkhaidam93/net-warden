use crate::alert::AlertManager;
use crate::aruba::ArubaClient;
use crate::config::AppConfig;
use crate::models::{AgentPayload, AlertSeverity};
use crate::report::run_daily_report;
use crate::storage::Storage;
use anyhow::Result;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Local, Utc};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{error, info};

#[derive(Clone)]
struct ServerState {
    cfg: AppConfig,
    storage: Storage,
    alerts: Arc<AlertManager>,
}

pub async fn run_server(cfg: AppConfig, storage: Storage) -> Result<()> {
    let alerts = Arc::new(AlertManager::new(storage.clone(), cfg.clone()));
    let state = ServerState {
        cfg: cfg.clone(),
        storage: storage.clone(),
        alerts: alerts.clone(),
    };

    // Spawn background watchdog & daily report scheduler
    let bg_cfg = cfg.clone();
    let bg_storage = storage.clone();
    let bg_alerts = alerts.clone();
    tokio::spawn(async move {
        background_watchdog(bg_cfg, bg_storage, bg_alerts).await;
    });

    // Spawn Aruba Instant (IAP) Wi-Fi client poller if enabled
    if cfg.aruba.enabled {
        let aruba_cfg = cfg.aruba.clone();
        let aruba_storage = storage.clone();
        tokio::spawn(async move {
            aruba_poller(aruba_cfg, aruba_storage).await;
        });
    }

    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/api/v1/ingest", post(ingest_handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&cfg.collector.listen_addr).await?;
    info!("Net Warden Collector listening on http://{}", cfg.collector.listen_addr);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health_handler() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok", "service": "net-warden" }))
}

async fn ingest_handler(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(payload): Json<AgentPayload>,
) -> (StatusCode, Json<serde_json::Value>) {
    let token = headers
        .get("x-agent-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if token != state.cfg.collector.agent_token {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid X-Agent-Token" })),
        );
    }

    match state.storage.ingest_snapshot(&payload) {
        Ok(outcome) => {
            // Check immediate alert triggers
            if outcome.reboot_detected {
                state
                    .alerts
                    .trigger(
                        &format!("reboot-{}", payload.agent_id),
                        AlertSeverity::Warning,
                        "Router/System",
                        &format!("Router {} rebooted", payload.system.hostname),
                        &format!(
                            "Uptime dropped from {}s to {}s",
                            outcome.previous_uptime.unwrap_or(0),
                            payload.system.uptime_secs
                        ),
                    )
                    .await;
            }

            if outcome.wan_down {
                state
                    .alerts
                    .trigger(
                        &format!("wan-down-{}", payload.agent_id),
                        AlertSeverity::Critical,
                        "Router/WAN",
                        "WAN interface is DOWN",
                        "OpenWrt reported WAN interface down.",
                    )
                    .await;
            }

            if !outcome.down_vlans.is_empty() {
                let list = outcome.down_vlans.join(", ");
                state
                    .alerts
                    .trigger(
                        &format!("vlan-down-{list}"),
                        AlertSeverity::Critical,
                        "Router/VLAN",
                        &format!("VLAN interface(s) DOWN: {list}"),
                        &format!("Down interfaces: {list}"),
                    )
                    .await;
            }

            if payload.system.load_1m > state.cfg.alert.cpu_load_threshold {
                state
                    .alerts
                    .trigger(
                        &format!("high-cpu-{}", payload.agent_id),
                        AlertSeverity::Warning,
                        "Router/CPU",
                        &format!("High router CPU load ({:.2})", payload.system.load_1m),
                        &format!(
                            "1m load {:.2} exceeded threshold {:.2}",
                            payload.system.load_1m, state.cfg.alert.cpu_load_threshold
                        ),
                    )
                    .await;
            }

            let mem_pct = payload.system.mem_used_pct();
            if mem_pct > state.cfg.alert.mem_used_pct_threshold {
                state
                    .alerts
                    .trigger(
                        &format!("high-mem-{}", payload.agent_id),
                        AlertSeverity::Warning,
                        "Router/Memory",
                        &format!("High router RAM usage ({mem_pct:.1}%)"),
                        &format!(
                            "RAM usage {mem_pct:.1}% exceeded threshold {:.1}%",
                            state.cfg.alert.mem_used_pct_threshold
                        ),
                    )
                    .await;
            }

            // Immediate alert for new devices in sensitive VLANs
            for dev in &outcome.newly_discovered {
                let mapped_vlan = state.cfg.display_vlan(&dev.vlan);
                let sensitive = state.cfg.alert.alert_on_new_vlans.iter().any(|v| {
                    let needle = v.to_lowercase();
                    dev.vlan.to_lowercase().contains(&needle)
                        || mapped_vlan.to_lowercase().contains(&needle)
                });
                if sensitive {
                    state
                        .alerts
                        .trigger(
                            &format!("new-dev-{}-{}", dev.vlan, dev.mac),
                            AlertSeverity::Warning,
                            "Security/NewDevice",
                            &format!("New device in sensitive VLAN '{}': {}", mapped_vlan, dev.mac),
                            &format!(
                                "VLAN: {} (raw: {})\nMAC: {}\nIP: {}\nHostname: {}\nVendor: {}\nConnection: {}",
                                mapped_vlan, dev.vlan, dev.mac, dev.last_ip, dev.hostname, dev.vendor, dev.connection_type
                            ),
                        )
                        .await;
                }
            }

            (
                StatusCode::OK,
                Json(json!({
                    "status": "accepted",
                    "new_devices": outcome.newly_discovered.len()
                })),
            )
        }
        Err(err) => {
            error!("Failed to ingest snapshot: {err:#}");
            state
                .alerts
                .trigger(
                    "nas-ingest-error",
                    AlertSeverity::Critical,
                    "Storage/NAS",
                    "Failed to save snapshot to Synology NAS",
                    &format!("{err:#}"),
                )
                .await;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("{err}") })),
            )
        }
    }
}

async fn background_watchdog(cfg: AppConfig, storage: Storage, alerts: Arc<AlertManager>) {
    let last_report_date: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));

    loop {
        interval.tick().await;

        // 1. Check Synology NAS writability
        if let Err(err) = storage.check_nas_writable() {
            alerts
                .trigger(
                    "nas-unwritable",
                    AlertSeverity::Critical,
                    "Storage/NAS",
                    "Synology NAS storage is unreachable or unwritable",
                    &format!("{err:#}"),
                )
                .await;
        }

        // 2. Check OpenWrt Agent heartbeat timeout (auto-scaled by agent's interval_sec if reported)
        if let Ok(Some(agent)) = storage.get_latest_agent_status() {
            let age = Utc::now().signed_duration_since(agent.last_seen).num_seconds();
            let effective_timeout = agent
                .interval_sec
                .map(|s| s.saturating_mul(2).saturating_add(60))
                .unwrap_or(0)
                .max(cfg.alert.heartbeat_timeout_secs);
            if age > effective_timeout as i64 {
                alerts
                    .trigger(
                        &format!("agent-timeout-{}", agent.agent_id),
                        AlertSeverity::Critical,
                        "Agent/Heartbeat",
                        &format!("OpenWrt Agent '{}' offline", agent.agent_id),
                        &format!(
                            "No telemetry received for {age}s (threshold: {effective_timeout}s). Last seen: {}",
                            agent.last_seen
                        ),
                    )
                    .await;
            }
        }

        // 3. Check Daily Report schedule (HH:MM)
        let now_local = Local::now();
        let current_hm = now_local.format("%H:%M").to_string();
        let today = now_local.format("%Y-%m-%d").to_string();

        if current_hm == cfg.report.daily_time {
            let mut guard = last_report_date.lock().await;
            if guard.as_deref() != Some(&today) {
                *guard = Some(today.clone());
                drop(guard);
                info!("Triggering scheduled daily report for {today}");
                if let Err(err) = run_daily_report(&storage, &cfg, true).await {
                    error!("Scheduled daily report failed: {err:#}");
                    alerts
                        .trigger(
                            "daily-report-error",
                            AlertSeverity::Warning,
                            "Report/Scheduler",
                            "Scheduled Daily Report generation failed",
                            &format!("{err:#}"),
                        )
                        .await;
                }
            }
        }
    }
}

async fn aruba_poller(aruba_cfg: crate::config::ArubaConfig, storage: Storage) {
    let client = match ArubaClient::new(aruba_cfg.clone()) {
        Ok(c) if c.is_enabled() => c,
        Ok(_) => return,
        Err(err) => {
            error!("Failed to initialize Aruba IAP client: {err:#}");
            return;
        }
    };

    let poll_secs = aruba_cfg.poll_interval_secs.max(15);
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(poll_secs));
    info!(
        "Aruba Instant (IAP) poller started for {}:{} (every {}s)",
        aruba_cfg.host, aruba_cfg.port, poll_secs
    );

    loop {
        interval.tick().await;
        match client.fetch_wifi_clients().await {
            Ok(clients) => {
                if let Err(err) = storage.upsert_wifi_clients(&clients) {
                    error!("Failed to save Aruba Wi-Fi clients: {err:#}");
                }
            }
            Err(err) => {
                error!("Aruba IAP poll failed: {err:#}");
            }
        }
    }
}
