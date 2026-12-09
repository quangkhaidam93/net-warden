use crate::models::{
    AgentPayload, AlertEvent, AlertSeverity, CleanupSummary, DailyReportData, KnownDevice,
    NewDeviceReport, SystemInfo, VlanInterface, VlanReportSummary, WifiClient,
};
use crate::oui::{lookup_vendor, normalize_mac};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct IngestOutcome {
    pub newly_discovered: Vec<KnownDevice>,
    pub reboot_detected: bool,
    pub previous_uptime: Option<u64>,
    pub down_vlans: Vec<String>,
    pub wan_down: bool,
}

#[derive(Debug, Clone)]
pub struct AgentStatus {
    pub agent_id: String,
    pub router_hostname: String,
    pub last_seen: DateTime<Utc>,
    pub interval_sec: Option<u64>,
    pub system: Option<SystemInfo>,
}

#[derive(Clone)]
pub struct Storage {
    nas_path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

impl Storage {
    pub fn open(nas_path: &Path) -> Result<Self> {
        let data_dir = nas_path.join("data");
        let reports_dir = nas_path.join("reports");
        let state_dir = nas_path.join("state");

        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("Cannot create NAS data dir {}", data_dir.display()))?;
        std::fs::create_dir_all(&reports_dir)
            .with_context(|| format!("Cannot create NAS reports dir {}", reports_dir.display()))?;
        std::fs::create_dir_all(&state_dir)
            .with_context(|| format!("Cannot create NAS state dir {}", state_dir.display()))?;

        let db_path = state_dir.join("net-warden.db");
        let conn = Connection::open(&db_path)
            .with_context(|| format!("Failed to open SQLite DB {}", db_path.display()))?;

        let storage = Self {
            nas_path: nas_path.to_path_buf(),
            conn: Arc::new(Mutex::new(conn)),
        };
        storage.init_schema()?;
        Ok(storage)
    }

    /// Check that the NAS path is mounted and writable.
    pub fn check_nas_writable(&self) -> Result<()> {
        let probe = self.nas_path.join("state").join(".healthcheck");
        std::fs::write(&probe, Utc::now().to_rfc3339().as_bytes())
            .with_context(|| format!("NAS is not writable at {}", self.nas_path.display()))?;
        let _ = std::fs::remove_file(&probe);
        Ok(())
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS devices (
                mac TEXT NOT NULL,
                vlan TEXT NOT NULL,
                last_ip TEXT NOT NULL,
                hostname TEXT NOT NULL,
                alias TEXT,
                vendor TEXT NOT NULL,
                trusted INTEGER NOT NULL DEFAULT 0,
                first_seen TEXT NOT NULL,
                last_seen TEXT NOT NULL,
                connection_type TEXT NOT NULL DEFAULT 'Wired',
                reported_new INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (mac, vlan)
            );
            CREATE TABLE IF NOT EXISTS vlans (
                name TEXT PRIMARY KEY,
                subnet TEXT NOT NULL,
                up INTEGER NOT NULL,
                rx_bytes INTEGER NOT NULL,
                tx_bytes INTEGER NOT NULL,
                last_seen TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS alerts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                alert_key TEXT NOT NULL,
                severity TEXT NOT NULL,
                component TEXT NOT NULL,
                title TEXT NOT NULL,
                details TEXT NOT NULL,
                created_at TEXT NOT NULL,
                emailed INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS agent_state (
                agent_id TEXT PRIMARY KEY,
                router_hostname TEXT NOT NULL,
                last_seen TEXT NOT NULL,
                last_uptime_secs INTEGER NOT NULL,
                interval_sec INTEGER,
                last_system_json TEXT
            );
            CREATE TABLE IF NOT EXISTS wifi_clients (
                mac TEXT PRIMARY KEY,
                ssid TEXT NOT NULL,
                band TEXT NOT NULL,
                last_seen TEXT NOT NULL
            );
            ",
        )?;
        // Migrate older DBs missing interval_sec
        let _ = conn.execute("ALTER TABLE agent_state ADD COLUMN interval_sec INTEGER", []);
        Ok(())
    }

    pub fn ingest_snapshot(&self, payload: &AgentPayload) -> Result<IngestOutcome> {
        // 1. Write raw JSON snapshot to <nas_path>/data/YYYY-MM-DD/snapshots/HH-MM-SS.json
        let local_ts = payload.timestamp.with_timezone(&Local);
        let date_str = local_ts.format("%Y-%m-%d").to_string();
        let time_str = local_ts.format("%H-%M-%S").to_string();
        let snap_dir = self.nas_path.join("data").join(&date_str).join("snapshots");
        std::fs::create_dir_all(&snap_dir)?;
        let snap_file = snap_dir.join(format!("{time_str}.json"));
        let json_bytes = serde_json::to_vec_pretty(payload)?;
        std::fs::write(&snap_file, json_bytes)?;

        // Map Wi-Fi MACs to SSID + Band (combining external AP table + payload wifi_clients)
        let mut wifi_map: HashMap<String, String> = HashMap::new();
        let conn = self.conn.lock().unwrap();
        let cutoff_wifi = (Utc::now() - chrono::Duration::minutes(15)).to_rfc3339();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT mac, ssid, band FROM wifi_clients WHERE last_seen >= ?1",
        ) {
            if let Ok(rows) = stmt.query_map(params![cutoff_wifi], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            }) {
                for (mac, ssid, band) in rows.flatten() {
                    let label = if band.is_empty() {
                        format!("Wi-Fi ({ssid})")
                    } else {
                        format!("Wi-Fi ({ssid} · {band})")
                    };
                    wifi_map.insert(mac, label);
                }
            }
        }
        for w in &payload.wifi_clients {
            let mac = normalize_mac(&w.mac);
            let label = if w.band.is_empty() {
                format!("Wi-Fi ({})", w.ssid)
            } else {
                format!("Wi-Fi ({} · {})", w.ssid, w.band)
            };
            wifi_map.insert(mac, label);
        }

        let now_str = Utc::now().to_rfc3339();

        // Check previous uptime for reboot detection
        let prev_uptime: Option<u64> = conn
            .query_row(
                "SELECT last_uptime_secs FROM agent_state WHERE agent_id = ?1",
                params![payload.agent_id],
                |row| row.get(0),
            )
            .optional()?;
        let reboot_detected = prev_uptime
            .map(|prev| payload.system.uptime_secs + 10 < prev)
            .unwrap_or(false);

        let sys_json = serde_json::to_string(&payload.system).ok();
        let interval_i64 = payload.interval_sec.map(|v| v as i64);
        conn.execute(
            "INSERT INTO agent_state (agent_id, router_hostname, last_seen, last_uptime_secs, interval_sec, last_system_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(agent_id) DO UPDATE SET
               router_hostname = excluded.router_hostname,
               last_seen = excluded.last_seen,
               last_uptime_secs = excluded.last_uptime_secs,
               interval_sec = COALESCE(excluded.interval_sec, agent_state.interval_sec),
               last_system_json = excluded.last_system_json",
            params![
                payload.agent_id,
                payload.system.hostname,
                now_str,
                payload.system.uptime_secs as i64,
                interval_i64,
                sys_json
            ],
        )?;

        // Upsert VLANs and track any down VLANs
        let mut down_vlans = Vec::new();
        for v in &payload.vlans {
            if !v.up {
                down_vlans.push(v.name.clone());
            }
            conn.execute(
                "INSERT INTO vlans (name, subnet, up, rx_bytes, tx_bytes, last_seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(name) DO UPDATE SET
                   subnet = excluded.subnet,
                   up = excluded.up,
                   rx_bytes = excluded.rx_bytes,
                   tx_bytes = excluded.tx_bytes,
                   last_seen = excluded.last_seen",
                params![
                    v.name,
                    v.subnet,
                    v.up as i32,
                    v.rx_bytes as i64,
                    v.tx_bytes as i64,
                    now_str
                ],
            )?;
        }

        // Upsert Devices and detect newly discovered (mac, vlan)
        let mut newly_discovered = Vec::new();
        let mut seen_keys: HashSet<(String, String)> = HashSet::new();

        for d in &payload.devices {
            let mac = normalize_mac(&d.mac);
            if mac.is_empty() || mac == "00:00:00:00:00:00" {
                continue;
            }
            let vlan = if d.vlan_name.is_empty() {
                d.interface.clone()
            } else {
                d.vlan_name.clone()
            };
            if !seen_keys.insert((mac.clone(), vlan.clone())) {
                continue;
            }

            let conn_type = wifi_map
                .get(&mac)
                .cloned()
                .unwrap_or_else(|| "Wired".to_string());
            let vendor = lookup_vendor(&mac);

            let exists: Option<String> = conn
                .query_row(
                    "SELECT first_seen FROM devices WHERE mac = ?1 AND vlan = ?2",
                    params![mac, vlan],
                    |row| row.get(0),
                )
                .optional()?;

            if exists.is_none() {
                conn.execute(
                    "INSERT INTO devices (mac, vlan, last_ip, hostname, alias, vendor, trusted, first_seen, last_seen, connection_type, reported_new)
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, 0, ?6, ?7, ?8, 0)",
                    params![mac, vlan, d.ip, d.hostname, vendor, now_str, now_str, conn_type],
                )?;
                newly_discovered.push(KnownDevice {
                    mac,
                    vlan,
                    last_ip: d.ip.clone(),
                    hostname: d.hostname.clone(),
                    alias: None,
                    vendor,
                    trusted: false,
                    first_seen: payload.timestamp,
                    last_seen: payload.timestamp,
                    connection_type: conn_type,
                    reported_new: false,
                });
            } else {
                conn.execute(
                    "UPDATE devices SET
                       last_ip = ?3,
                       hostname = CASE WHEN ?4 != '' THEN ?4 ELSE hostname END,
                       last_seen = ?5,
                       connection_type = ?6
                     WHERE mac = ?1 AND vlan = ?2",
                    params![mac, vlan, d.ip, d.hostname, now_str, conn_type],
                )?;
            }
        }

        let wan_down = payload.wan.as_ref().map(|w| !w.up).unwrap_or(false);

        Ok(IngestOutcome {
            newly_discovered,
            reboot_detected,
            previous_uptime: prev_uptime,
            down_vlans,
            wan_down,
        })
    }

    /// Upsert Wi-Fi clients discovered from an external AP (e.g. Aruba Instant IAP)
    /// and update existing devices' connection_type immediately.
    pub fn upsert_wifi_clients(&self, clients: &[WifiClient]) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let now_str = Utc::now().to_rfc3339();
        let mut count = 0usize;
        for w in clients {
            let mac = normalize_mac(&w.mac);
            if mac.is_empty() {
                continue;
            }
            conn.execute(
                "INSERT INTO wifi_clients (mac, ssid, band, last_seen)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(mac) DO UPDATE SET
                   ssid = excluded.ssid,
                   band = excluded.band,
                   last_seen = excluded.last_seen",
                params![mac, w.ssid, w.band, now_str],
            )?;
            let label = if w.band.is_empty() {
                format!("Wi-Fi ({})", w.ssid)
            } else {
                format!("Wi-Fi ({} · {})", w.ssid, w.band)
            };
            conn.execute(
                "UPDATE devices SET connection_type = ?2 WHERE mac = ?1",
                params![mac, label],
            )?;
            count += 1;
        }
        Ok(count)
    }

    pub fn record_alert(&self, event: &AlertEvent) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO alerts (alert_key, severity, component, title, details, created_at, emailed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                event.key,
                event.severity.to_string(),
                event.component,
                event.title,
                event.details,
                event.created_at.to_rfc3339(),
                event.emailed as i32
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn last_alert_time(&self, alert_key: &str) -> Result<Option<DateTime<Utc>>> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row(
                "SELECT created_at FROM alerts WHERE alert_key = ?1 ORDER BY id DESC LIMIT 1",
                params![alert_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|s| DateTime::parse_from_rfc3339(&s).ok().map(|dt| dt.with_timezone(&Utc))))
    }

    pub fn list_devices(&self) -> Result<Vec<KnownDevice>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT mac, vlan, last_ip, hostname, alias, vendor, trusted, first_seen, last_seen, connection_type, reported_new
             FROM devices ORDER BY last_seen DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let fs_str: String = row.get(7)?;
            let ls_str: String = row.get(8)?;
            let first_seen = DateTime::parse_from_rfc3339(&fs_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            let last_seen = DateTime::parse_from_rfc3339(&ls_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(KnownDevice {
                mac: row.get(0)?,
                vlan: row.get(1)?,
                last_ip: row.get(2)?,
                hostname: row.get(3)?,
                alias: row.get(4)?,
                vendor: row.get(5)?,
                trusted: row.get::<_, i32>(6)? != 0,
                first_seen,
                last_seen,
                connection_type: row.get(9)?,
                reported_new: row.get::<_, i32>(10)? != 0,
            })
        })?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn set_device_trusted(&self, mac: &str, vlan: &str, trusted: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE devices SET trusted = ?3 WHERE mac = ?1 AND vlan = ?2",
            params![mac, vlan, trusted as i32],
        )?;
        Ok(())
    }

    pub fn delete_device(&self, mac: &str, vlan: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM devices WHERE mac = ?1 AND vlan = ?2",
            params![mac, vlan],
        )?;
        Ok(())
    }

    pub fn list_vlans(&self) -> Result<Vec<VlanInterface>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT name, subnet, up, rx_bytes, tx_bytes FROM vlans ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(VlanInterface {
                name: row.get(0)?,
                vlan_id: None,
                device: row.get(0)?,
                subnet: row.get(1)?,
                up: row.get::<_, i32>(2)? != 0,
                rx_bytes: row.get::<_, i64>(3)? as u64,
                tx_bytes: row.get::<_, i64>(4)? as u64,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn list_alerts(&self, limit: usize) -> Result<Vec<AlertEvent>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, alert_key, severity, component, title, details, created_at, emailed
             FROM alerts ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let sev_str: String = row.get(2)?;
            let severity = if sev_str.eq_ignore_ascii_case("CRITICAL") {
                AlertSeverity::Critical
            } else {
                AlertSeverity::Warning
            };
            let ts_str: String = row.get(6)?;
            let created_at = DateTime::parse_from_rfc3339(&ts_str)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(AlertEvent {
                id: Some(row.get(0)?),
                key: row.get(1)?,
                severity,
                component: row.get(3)?,
                title: row.get(4)?,
                details: row.get(5)?,
                created_at,
                emailed: row.get::<_, i32>(7)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_latest_agent_status(&self) -> Result<Option<AgentStatus>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT agent_id, router_hostname, last_seen, interval_sec, last_system_json
             FROM agent_state ORDER BY last_seen DESC LIMIT 1",
            [],
            |r| {
                let agent_id: String = r.get(0)?;
                let router_hostname: String = r.get(1)?;
                let ls: String = r.get(2)?;
                let interval_sec: Option<i64> = r.get(3)?;
                let sys_json: Option<String> = r.get(4)?;
                let last_seen = DateTime::parse_from_rfc3339(&ls)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                let system = sys_json.and_then(|j| serde_json::from_str::<SystemInfo>(&j).ok());
                Ok(AgentStatus {
                    agent_id,
                    router_hostname,
                    last_seen,
                    interval_sec: interval_sec.and_then(|v| if v > 0 { Some(v as u64) } else { None }),
                    system,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    /// Delete daily data folders older than `retention_days` (e.g. > 30 days).
    pub fn cleanup_old_days(&self, retention_days: u32) -> CleanupSummary {
        let data_dir = self.nas_path.join("data");
        let cutoff = Local::now().date_naive() - chrono::Duration::days(retention_days as i64);
        let mut deleted_dirs = Vec::new();
        let mut freed_bytes: u64 = 0;

        let entries = match std::fs::read_dir(&data_dir) {
            Ok(e) => e,
            Err(err) => {
                return CleanupSummary {
                    retention_days,
                    deleted_dirs,
                    freed_bytes,
                    error: Some(format!("Failed to read NAS data dir: {err}")),
                };
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if let Ok(dir_date) = NaiveDate::parse_from_str(&name, "%Y-%m-%d") {
                if dir_date < cutoff {
                    let dir_size = WalkDir::new(&path)
                        .into_iter()
                        .flatten()
                        .filter_map(|e| e.metadata().ok())
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                        .sum::<u64>();
                    if let Err(err) = std::fs::remove_dir_all(&path) {
                        return CleanupSummary {
                            retention_days,
                            deleted_dirs,
                            freed_bytes,
                            error: Some(format!("Failed to delete {}: {err}", path.display())),
                        };
                    }
                    freed_bytes += dir_size;
                    deleted_dirs.push(name);
                }
            }
        }

        deleted_dirs.sort();
        CleanupSummary {
            retention_days,
            deleted_dirs,
            freed_bytes,
            error: None,
        }
    }

    /// Build DailyReportData for the last 24 hours and mark new devices as reported.
    pub fn build_daily_report_data(
        &self,
        cleanup: CleanupSummary,
        vlan_names: &HashMap<String, String>,
    ) -> Result<DailyReportData> {
        let resolve_vlan = |raw: &str| -> String {
            vlan_names
                .get(raw)
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| raw.to_string())
        };
        let now = Utc::now();
        let since = now - chrono::Duration::hours(24);
        let date_str = Local::now().format("%Y-%m-%d").to_string();

        let devices = self.list_devices()?;
        let vlans = self.list_vlans()?;
        let alerts_all = self.list_alerts(100)?;
        let alerts_24h: Vec<AlertEvent> = alerts_all
            .into_iter()
            .filter(|a| a.created_at >= since)
            .collect();

        let agent = self.get_latest_agent_status()?;
        let router_hostname = agent
            .as_ref()
            .map(|a| a.router_hostname.clone())
            .unwrap_or_else(|| "OpenWrt Router".to_string());

        let mut vlan_map: HashMap<String, VlanReportSummary> = HashMap::new();
        for v in &vlans {
            let mapped = resolve_vlan(&v.name);
            vlan_map
                .entry(mapped.clone())
                .and_modify(|e| {
                    if e.subnet.is_empty() {
                        e.subnet = v.subnet.clone();
                    }
                    e.up = e.up || v.up;
                    e.rx_bytes = e.rx_bytes.max(v.rx_bytes);
                    e.tx_bytes = e.tx_bytes.max(v.tx_bytes);
                })
                .or_insert_with(|| VlanReportSummary {
                    vlan_name: mapped,
                    subnet: v.subnet.clone(),
                    up: v.up,
                    active_devices_24h: 0,
                    new_devices_count: 0,
                    rx_bytes: v.rx_bytes,
                    tx_bytes: v.tx_bytes,
                    new_devices: Vec::new(),
                });
        }

        let mut total_active_devices = 0usize;
        let mut total_new_devices = 0usize;
        let mut to_mark_reported: Vec<(String, String)> = Vec::new();

        for d in &devices {
            let mapped_vlan = resolve_vlan(&d.vlan);
            let entry = vlan_map.entry(mapped_vlan.clone()).or_insert_with(|| VlanReportSummary {
                vlan_name: mapped_vlan.clone(),
                subnet: String::new(),
                up: true,
                active_devices_24h: 0,
                new_devices_count: 0,
                rx_bytes: 0,
                tx_bytes: 0,
                new_devices: Vec::new(),
            });

            if d.last_seen >= since {
                entry.active_devices_24h += 1;
                total_active_devices += 1;
            }
            if !d.reported_new && d.first_seen >= since {
                entry.new_devices_count += 1;
                total_new_devices += 1;
                entry.new_devices.push(NewDeviceReport {
                    mac: d.mac.clone(),
                    ip: d.last_ip.clone(),
                    hostname: if d.hostname.is_empty() {
                        d.alias.clone().unwrap_or_else(|| "—".to_string())
                    } else {
                        d.hostname.clone()
                    },
                    vendor: d.vendor.clone(),
                    vlan: mapped_vlan,
                    first_seen: d.first_seen,
                    connection: d.connection_type.clone(),
                });
                to_mark_reported.push((d.mac.clone(), d.vlan.clone()));
            }
        }

        // Mark devices as reported_new = 1
        {
            let conn = self.conn.lock().unwrap();
            for (mac, vlan) in to_mark_reported {
                let _ = conn.execute(
                    "UPDATE devices SET reported_new = 1 WHERE mac = ?1 AND vlan = ?2",
                    params![mac, vlan],
                );
            }
        }

        let mut vlan_summaries: Vec<VlanReportSummary> = vlan_map.into_values().collect();
        vlan_summaries.sort_by(|a, b| a.vlan_name.cmp(&b.vlan_name));

        let has_critical = alerts_24h.iter().any(|a| a.severity == AlertSeverity::Critical);
        let overall_status = if has_critical {
            "CRITICAL".to_string()
        } else if total_new_devices > 0 || !alerts_24h.is_empty() {
            "ATTENTION".to_string()
        } else {
            "HEALTHY".to_string()
        };

        Ok(DailyReportData {
            date: date_str,
            generated_at: now,
            router_hostname,
            overall_status,
            total_active_devices,
            total_new_devices,
            vlan_summaries,
            system: agent.and_then(|a| a.system),
            alerts_24h,
            cleanup,
            ai_summary: None,
            ai_error: None,
            nas_path: self.nas_path.display().to_string(),
        })
    }

    pub fn save_report_html(&self, date: &str, html: &str) -> Result<PathBuf> {
        let path = self.nas_path.join("reports").join(format!("{date}.html"));
        std::fs::write(&path, html)?;
        Ok(path)
    }

    pub fn list_daily_folders(&self) -> Vec<(String, usize)> {
        let data_dir = self.nas_path.join("data");
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&data_dir) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let snap_dir = entry.path().join("snapshots");
                    let count = std::fs::read_dir(&snap_dir)
                        .map(|rd| rd.flatten().count())
                        .unwrap_or(0);
                    out.push((name, count));
                }
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out
    }

    pub fn list_saved_reports(&self) -> Vec<String> {
        let reports_dir = self.nas_path.join("reports");
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&reports_dir) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    out.push(entry.file_name().to_string_lossy().to_string());
                }
            }
        }
        out.sort_by(|a, b| b.cmp(a));
        out
    }

    /// Aggregate all snapshots stored for a specific date (`YYYY-MM-DD`) on the NAS.
    pub fn load_day_summary(&self, date: &str) -> Result<DaySummary> {
        let snap_dir = self.nas_path.join("data").join(date).join("snapshots");
        let mut files: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&snap_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json") {
                    files.push(p);
                }
            }
        }
        files.sort();

        let mut snapshots = Vec::new();
        for f in &files {
            if let Ok(raw) = std::fs::read(f) {
                if let Ok(payload) = serde_json::from_slice::<AgentPayload>(&raw) {
                    snapshots.push(payload);
                }
            }
        }

        let snapshot_count = snapshots.len();
        let first_snapshot_time = snapshots
            .first()
            .map(|s| s.timestamp.with_timezone(&Local).format("%H:%M:%S").to_string());
        let last_snapshot_time = snapshots
            .last()
            .map(|s| s.timestamp.with_timezone(&Local).format("%H:%M:%S").to_string());

        let router_hostname = snapshots
            .last()
            .map(|s| s.system.hostname.clone())
            .unwrap_or_else(|| "—".to_string());
        let last_uptime_secs = snapshots.last().map(|s| s.system.uptime_secs).unwrap_or(0);
        let last_mem_used_pct = snapshots
            .last()
            .map(|s| s.system.mem_used_pct())
            .unwrap_or(0.0);
        let avg_load_1m = if snapshot_count > 0 {
            snapshots.iter().map(|s| s.system.load_1m).sum::<f64>() / snapshot_count as f64
        } else {
            0.0
        };

        let vlans = snapshots
            .last()
            .map(|s| s.vlans.clone())
            .unwrap_or_default();

        let mut dev_map: HashMap<(String, String), DayDeviceSummary> = HashMap::new();
        for snap in &snapshots {
            let mut wifi_map: HashMap<String, String> = HashMap::new();
            for w in &snap.wifi_clients {
                let mac = normalize_mac(&w.mac);
                let label = if w.band.is_empty() {
                    format!("Wi-Fi ({})", w.ssid)
                } else {
                    format!("Wi-Fi ({} · {})", w.ssid, w.band)
                };
                wifi_map.insert(mac, label);
            }
            let ts_str = snap
                .timestamp
                .with_timezone(&Local)
                .format("%H:%M:%S")
                .to_string();

            for d in &snap.devices {
                let mac = normalize_mac(&d.mac);
                if mac.is_empty() || mac == "00:00:00:00:00:00" {
                    continue;
                }
                let vlan = if d.vlan_name.is_empty() {
                    d.interface.clone()
                } else {
                    d.vlan_name.clone()
                };
                let conn_type = wifi_map
                    .get(&mac)
                    .cloned()
                    .unwrap_or_else(|| "Wired".to_string());

                dev_map
                    .entry((mac.clone(), vlan.clone()))
                    .and_modify(|e| {
                        e.ip = d.ip.clone();
                        if !d.hostname.is_empty() {
                            e.hostname = d.hostname.clone();
                        }
                        e.connection_type = conn_type.clone();
                        e.last_seen_time = ts_str.clone();
                    })
                    .or_insert_with(|| DayDeviceSummary {
                        mac: mac.clone(),
                        vlan,
                        ip: d.ip.clone(),
                        hostname: d.hostname.clone(),
                        vendor: lookup_vendor(&mac),
                        connection_type: conn_type,
                        first_seen_time: ts_str.clone(),
                        last_seen_time: ts_str.clone(),
                    });
            }
        }

        let mut devices: Vec<DayDeviceSummary> = dev_map.into_values().collect();
        devices.sort_by(|a, b| a.vlan.cmp(&b.vlan).then_with(|| a.ip.cmp(&b.ip)));

        let has_html_report = self.nas_path.join("reports").join(format!("{date}.html")).exists();

        Ok(DaySummary {
            date: date.to_string(),
            snapshot_count,
            first_snapshot_time,
            last_snapshot_time,
            router_hostname,
            last_uptime_secs,
            avg_load_1m,
            last_mem_used_pct,
            vlans,
            devices,
            has_html_report,
        })
    }
}

#[derive(Debug, Clone)]
pub struct DayDeviceSummary {
    pub mac: String,
    pub vlan: String,
    pub ip: String,
    pub hostname: String,
    pub vendor: String,
    pub connection_type: String,
    pub first_seen_time: String,
    pub last_seen_time: String,
}

#[derive(Debug, Clone)]
pub struct DaySummary {
    pub date: String,
    pub snapshot_count: usize,
    pub first_snapshot_time: Option<String>,
    pub last_snapshot_time: Option<String>,
    pub router_hostname: String,
    pub last_uptime_secs: u64,
    pub avg_load_1m: f64,
    pub last_mem_used_pct: f64,
    pub vlans: Vec<VlanInterface>,
    pub devices: Vec<DayDeviceSummary>,
    pub has_html_report: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DeviceReading, SystemInfo, WanInfo};
    use crate::templates::render_daily_report_html;

    fn days_ago_str(days: i64) -> String {
        (Local::now().date_naive() - chrono::Duration::days(days))
            .format("%Y-%m-%d")
            .to_string()
    }

    #[test]
    fn test_ingest_new_devices_and_retention_cleanup() {
        let temp = std::env::temp_dir().join(format!("net-warden-test-{}", Utc::now().timestamp_nanos_opt().unwrap_or(0)));
        let storage = Storage::open(&temp).unwrap();

        // Create an old directory (35 days ago) and a recent directory (5 days ago)
        let old_day = days_ago_str(35);
        let recent_day = days_ago_str(5);
        std::fs::create_dir_all(temp.join("data").join(&old_day).join("snapshots")).unwrap();
        std::fs::write(temp.join("data").join(&old_day).join("snapshots/test.json"), b"{}").unwrap();
        std::fs::create_dir_all(temp.join("data").join(&recent_day).join("snapshots")).unwrap();

        let payload = AgentPayload {
            agent_id: "openwrt-test".to_string(),
            timestamp: Utc::now(),
            interval_sec: Some(60),
            system: SystemInfo {
                hostname: "router-home".to_string(),
                openwrt_version: "OpenWrt 23.05".to_string(),
                uptime_secs: 1200,
                load_1m: 0.15,
                load_5m: 0.10,
                load_15m: 0.05,
                mem_total_kb: 512000,
                mem_free_kb: 256000,
                tmp_free_kb: 64000,
            },
            wan: Some(WanInfo {
                interface: "wan".to_string(),
                up: true,
                ip_address: "203.0.113.10".to_string(),
                gateway: "203.0.113.1".to_string(),
                latency_ms: Some(4.2),
            }),
            vlans: vec![VlanInterface {
                name: "lan".to_string(),
                vlan_id: Some(10),
                device: "br-lan.10".to_string(),
                subnet: "192.168.10.1/24".to_string(),
                up: true,
                rx_bytes: 1_000_000,
                tx_bytes: 500_000,
            }],
            devices: vec![DeviceReading {
                mac: "00:11:32:aa:bb:cc".to_string(),
                ip: "192.168.10.50".to_string(),
                hostname: "synology-nas".to_string(),
                interface: "br-lan.10".to_string(),
                vlan_name: "lan".to_string(),
                state: "REACHABLE".to_string(),
                source: "arp".to_string(),
            }],
            wifi_clients: vec![],
        };

        let out1 = storage.ingest_snapshot(&payload).unwrap();
        assert_eq!(out1.newly_discovered.len(), 1);
        assert_eq!(out1.newly_discovered[0].vendor, "Synology");

        // Second ingest of same device should not mark it new
        let out2 = storage.ingest_snapshot(&payload).unwrap();
        assert_eq!(out2.newly_discovered.len(), 0);

        // Cleanup > 30 days should remove old_day and keep recent_day
        let cleanup = storage.cleanup_old_days(30);
        assert!(cleanup.error.is_none());
        assert_eq!(cleanup.deleted_dirs, vec![old_day.clone()]);
        assert!(!temp.join("data").join(&old_day).exists());
        assert!(temp.join("data").join(&recent_day).exists());

        // Build daily report & render HTML with VLAN mapping
        let mut vlan_names = HashMap::new();
        vlan_names.insert("lan".to_string(), "Home".to_string());
        let report = storage.build_daily_report_data(cleanup, &vlan_names).unwrap();
        assert_eq!(report.total_new_devices, 1);
        assert_eq!(report.vlan_summaries[0].vlan_name, "Home");
        let html = render_daily_report_html(&report);
        assert!(html.contains("synology-nas"));
        assert!(html.contains("Home"));
        assert!(html.contains("00:11:32:AA:BB:CC"));

        // Verify per-day summary loading
        let today_str = Local::now().format("%Y-%m-%d").to_string();
        let day_summary = storage.load_day_summary(&today_str).unwrap();
        assert_eq!(day_summary.snapshot_count, 1);
        assert_eq!(day_summary.devices.len(), 1);
        assert_eq!(day_summary.devices[0].hostname, "synology-nas");

        let _ = std::fs::remove_dir_all(&temp);
    }
}
