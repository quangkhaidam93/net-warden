use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Payload sent periodically by the OpenWrt agent to the Collector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentPayload {
    pub agent_id: String,
    pub timestamp: DateTime<Utc>,
    #[serde(default)]
    pub interval_sec: Option<u64>,
    pub system: SystemInfo,
    #[serde(default)]
    pub wan: Option<WanInfo>,
    #[serde(default)]
    pub vlans: Vec<VlanInterface>,
    #[serde(default)]
    pub devices: Vec<DeviceReading>,
    #[serde(default)]
    pub wifi_clients: Vec<WifiClient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemInfo {
    pub hostname: String,
    #[serde(default)]
    pub openwrt_version: String,
    pub uptime_secs: u64,
    pub load_1m: f64,
    #[serde(default)]
    pub load_5m: f64,
    #[serde(default)]
    pub load_15m: f64,
    pub mem_total_kb: u64,
    pub mem_free_kb: u64,
    #[serde(default)]
    pub tmp_free_kb: u64,
}

impl SystemInfo {
    pub fn mem_used_pct(&self) -> f64 {
        if self.mem_total_kb == 0 {
            return 0.0;
        }
        let used = self.mem_total_kb.saturating_sub(self.mem_free_kb);
        (used as f64 / self.mem_total_kb as f64) * 100.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WanInfo {
    pub interface: String,
    pub up: bool,
    #[serde(default)]
    pub ip_address: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub latency_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlanInterface {
    pub name: String,
    #[serde(default)]
    pub vlan_id: Option<u16>,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub subnet: String,
    pub up: bool,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceReading {
    pub mac: String,
    pub ip: String,
    #[serde(default)]
    pub hostname: String,
    pub interface: String,
    #[serde(default)]
    pub vlan_name: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiClient {
    pub mac: String,
    pub ssid: String,
    #[serde(default)]
    pub band: String,
    #[serde(default)]
    pub signal_dbm: i32,
    #[serde(default)]
    pub noise_dbm: i32,
    #[serde(default)]
    pub rx_bitrate_kbps: u64,
    #[serde(default)]
    pub tx_bitrate_kbps: u64,
}

/// Persisted device record in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownDevice {
    pub mac: String,
    pub vlan: String,
    pub last_ip: String,
    pub hostname: String,
    pub alias: Option<String>,
    pub vendor: String,
    pub trusted: bool,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub connection_type: String,
    pub reported_new: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum AlertSeverity {
    Warning,
    Critical,
}

impl std::fmt::Display for AlertSeverity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AlertSeverity::Warning => write!(f, "WARNING"),
            AlertSeverity::Critical => write!(f, "CRITICAL"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEvent {
    pub id: Option<i64>,
    pub key: String,
    pub severity: AlertSeverity,
    pub component: String,
    pub title: String,
    pub details: String,
    pub created_at: DateTime<Utc>,
    pub emailed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupSummary {
    pub retention_days: u32,
    pub deleted_dirs: Vec<String>,
    pub freed_bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewDeviceReport {
    pub mac: String,
    pub ip: String,
    pub hostname: String,
    pub vendor: String,
    pub vlan: String,
    pub first_seen: DateTime<Utc>,
    pub connection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VlanReportSummary {
    pub vlan_name: String,
    pub subnet: String,
    pub up: bool,
    pub active_devices_24h: usize,
    pub new_devices_count: usize,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub new_devices: Vec<NewDeviceReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyReportData {
    pub date: String,
    pub generated_at: DateTime<Utc>,
    pub router_hostname: String,
    pub overall_status: String,
    pub total_active_devices: usize,
    pub total_new_devices: usize,
    pub vlan_summaries: Vec<VlanReportSummary>,
    pub system: Option<SystemInfo>,
    pub alerts_24h: Vec<AlertEvent>,
    pub cleanup: CleanupSummary,
    pub ai_summary: Option<String>,
    pub ai_error: Option<String>,
    pub nas_path: String,
}
