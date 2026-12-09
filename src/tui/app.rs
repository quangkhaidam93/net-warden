use crate::config::AppConfig;
use crate::models::{AlertEvent, KnownDevice, VlanInterface};
use crate::storage::{AgentStatus, DaySummary, Storage};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview = 0,
    Devices = 1,
    Reports = 2,
    Alerts = 3,
    Settings = 4,
    VlanMap = 5,
}

impl Tab {
    pub fn all() -> &'static [Tab] {
        &[
            Tab::Overview,
            Tab::Devices,
            Tab::Reports,
            Tab::Alerts,
            Tab::Settings,
            Tab::VlanMap,
        ]
    }

    pub fn title(&self) -> &'static str {
        match self {
            Tab::Overview => "1 Overview",
            Tab::Devices => "2 Devices & VLANs",
            Tab::Reports => "3 Reports & History",
            Tab::Alerts => "4 Alerts",
            Tab::Settings => "5 Settings",
            Tab::VlanMap => "6 VLAN Map",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Tab::Overview => Tab::Devices,
            Tab::Devices => Tab::Reports,
            Tab::Reports => Tab::Alerts,
            Tab::Alerts => Tab::Settings,
            Tab::Settings => Tab::VlanMap,
            Tab::VlanMap => Tab::Overview,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Tab::Overview => Tab::VlanMap,
            Tab::Devices => Tab::Overview,
            Tab::Reports => Tab::Devices,
            Tab::Alerts => Tab::Reports,
            Tab::Settings => Tab::Alerts,
            Tab::VlanMap => Tab::Settings,
        }
    }
}

pub struct TuiApp {
    pub active_tab: Tab,
    pub cfg: AppConfig,
    pub cfg_path: PathBuf,
    pub storage: Storage,
    pub agent: Option<AgentStatus>,
    pub vlans: Vec<VlanInterface>,
    pub devices: Vec<KnownDevice>,
    pub alerts: Vec<AlertEvent>,
    pub daily_folders: Vec<(String, usize)>,
    pub saved_reports: Vec<String>,
    pub nas_ok: bool,
    pub selected_device_idx: usize,
    pub selected_day_idx: usize,
    pub selected_day_summary: Option<DaySummary>,
    pub selected_vlan_idx: usize,
    pub vlan_edit_mode: bool,
    pub vlan_edit_input: String,
    pub selected_setting_idx: usize,
    pub setting_edit_mode: bool,
    pub setting_edit_input: String,
    pub vlan_filter: Option<String>,
    pub conn_filter: Option<String>,
    pub time_filter: Option<String>,
    pub search_mode: bool,
    pub search_query: String,
    pub status_msg: String,
    pub should_quit: bool,
}

impl TuiApp {
    pub fn new(cfg: AppConfig, cfg_path: PathBuf, storage: Storage) -> Self {
        let mut app = Self {
            active_tab: Tab::Overview,
            cfg,
            cfg_path,
            storage,
            agent: None,
            vlans: vec![],
            devices: vec![],
            alerts: vec![],
            daily_folders: vec![],
            saved_reports: vec![],
            nas_ok: false,
            selected_device_idx: 0,
            selected_day_idx: 0,
            selected_day_summary: None,
            selected_vlan_idx: 0,
            vlan_edit_mode: false,
            vlan_edit_input: String::new(),
            selected_setting_idx: 0,
            setting_edit_mode: false,
            setting_edit_input: String::new(),
            vlan_filter: None,
            conn_filter: None,
            time_filter: Some("Online".to_string()),
            search_mode: false,
            search_query: String::new(),
            status_msg: "Ready".to_string(),
            should_quit: false,
        };
        app.refresh();
        app
    }

    pub fn refresh(&mut self) {
        self.nas_ok = self.storage.check_nas_writable().is_ok();
        self.agent = self.storage.get_latest_agent_status().ok().flatten();
        self.vlans = self.storage.list_vlans().unwrap_or_default();
        self.devices = self.storage.list_devices().unwrap_or_default();
        self.alerts = self.storage.list_alerts(50).unwrap_or_default();
        self.daily_folders = self.storage.list_daily_folders();
        self.saved_reports = self.storage.list_saved_reports();
        let count = self.filtered_devices().len();
        if self.selected_device_idx >= count && count > 0 {
            self.selected_device_idx = count - 1;
        }
        if self.selected_day_idx >= self.daily_folders.len() && !self.daily_folders.is_empty() {
            self.selected_day_idx = self.daily_folders.len() - 1;
        }
        let vlan_count = self.discovered_vlan_keys().len();
        if self.selected_vlan_idx >= vlan_count && vlan_count > 0 {
            self.selected_vlan_idx = vlan_count - 1;
        }
        self.load_selected_day();
    }

    pub fn discovered_vlan_keys(&self) -> Vec<String> {
        let mut keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for v in &self.vlans {
            if !v.name.is_empty() {
                keys.insert(v.name.clone());
            }
        }
        for d in &self.devices {
            if !d.vlan.is_empty() {
                keys.insert(d.vlan.clone());
            }
        }
        for k in self.cfg.vlan_names.keys() {
            if !k.is_empty() {
                keys.insert(k.clone());
            }
        }
        keys.into_iter().collect()
    }

    pub fn save_selected_vlan_mapping(&mut self, mapped: Option<String>) {
        let keys = self.discovered_vlan_keys();
        let Some(raw) = keys.get(self.selected_vlan_idx).cloned() else {
            return;
        };
        match mapped.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(val) => {
                self.cfg.vlan_names.insert(raw.clone(), val.clone());
                self.status_msg = format!("Mapped '{raw}' -> '{val}'");
            }
            None => {
                self.cfg.vlan_names.remove(&raw);
                self.status_msg = format!("Cleared mapping for '{raw}'");
            }
        }
        if let Err(err) = self.cfg.save(&self.cfg_path) {
            self.status_msg = format!("Error saving config: {err}");
        }
    }

    pub fn settings_items(&self) -> Vec<(&'static str, String, bool)> {
        let mask = |s: &str| -> String {
            if s.is_empty() {
                "(empty)".to_string()
            } else {
                "********".to_string()
            }
        };
        vec![
            ("Collector Listen Addr", self.cfg.collector.listen_addr.clone(), false),
            ("Collector Agent Token", mask(&self.cfg.collector.agent_token), true),
            ("Storage Mode (local/nfs)", self.cfg.storage.mode.clone(), false),
            ("Storage NAS Path", self.cfg.storage.nas_path.display().to_string(), false),
            ("Storage Retention Days", self.cfg.storage.retention_days.to_string(), false),
            ("Report Daily Time (HH:MM)", self.cfg.report.daily_time.clone(), false),
            ("Report Language (vi/en)", self.cfg.report.language.clone(), false),
            ("Alert Enabled", self.cfg.alert.enabled.to_string(), false),
            ("Alert Heartbeat Timeout (s)", self.cfg.alert.heartbeat_timeout_secs.to_string(), false),
            ("Email Enabled", self.cfg.email.enabled.to_string(), false),
            ("Email SMTP Host", self.cfg.email.smtp_host.clone(), false),
            ("Email SMTP Port", self.cfg.email.smtp_port.to_string(), false),
            ("Email SMTP User", self.cfg.email.smtp_user.clone(), false),
            ("Email SMTP Password", mask(&self.cfg.email.smtp_password), true),
            ("Email From", self.cfg.email.from.clone(), false),
            ("Email To (comma-sep)", self.cfg.email.to.join(", "), false),
            ("AI Enabled", self.cfg.ai.enabled.to_string(), false),
            ("AI Provider", self.cfg.ai.provider.clone(), false),
            ("AI Model", self.cfg.ai.model.clone(), false),
            ("AI API Key", mask(&self.cfg.ai.api_key), true),
            ("Aruba IAP Enabled", self.cfg.aruba.enabled.to_string(), false),
            ("Aruba IAP Host IP", self.cfg.aruba.host.clone(), false),
            ("Aruba IAP Port", self.cfg.aruba.port.to_string(), false),
            ("Aruba IAP Username", self.cfg.aruba.username.clone(), false),
            ("Aruba IAP Password", mask(&self.cfg.aruba.password), true),
        ]
    }

    pub fn begin_edit_selected_setting(&mut self) {
        let idx = self.selected_setting_idx;
        let toggle_val = match idx {
            7 => {
                self.cfg.alert.enabled = !self.cfg.alert.enabled;
                Some(self.cfg.alert.enabled.to_string())
            }
            9 => {
                self.cfg.email.enabled = !self.cfg.email.enabled;
                Some(self.cfg.email.enabled.to_string())
            }
            16 => {
                self.cfg.ai.enabled = !self.cfg.ai.enabled;
                Some(self.cfg.ai.enabled.to_string())
            }
            20 => {
                self.cfg.aruba.enabled = !self.cfg.aruba.enabled;
                Some(self.cfg.aruba.enabled.to_string())
            }
            _ => None,
        };

        if let Some(new_val) = toggle_val {
            match self.cfg.save(&self.cfg_path) {
                Ok(()) => self.status_msg = format!("Toggled setting -> {new_val} (saved)"),
                Err(err) => self.status_msg = format!("Error saving config: {err}"),
            }
            return;
        }

        let items = self.settings_items();
        if let Some((_, val, is_secret)) = items.get(idx) {
            self.setting_edit_input = if *is_secret { String::new() } else { val.clone() };
            self.setting_edit_mode = true;
        }
    }

    pub fn save_selected_setting(&mut self, raw: &str) {
        let v = raw.trim().to_string();
        match self.selected_setting_idx {
            0 => self.cfg.collector.listen_addr = v,
            1 => self.cfg.collector.agent_token = v,
            2 => self.cfg.storage.mode = v,
            3 => self.cfg.storage.nas_path = PathBuf::from(v),
            4 => {
                if let Ok(n) = v.parse() {
                    self.cfg.storage.retention_days = n;
                }
            }
            5 => self.cfg.report.daily_time = v,
            6 => self.cfg.report.language = v,
            8 => {
                if let Ok(n) = v.parse() {
                    self.cfg.alert.heartbeat_timeout_secs = n;
                }
            }
            10 => self.cfg.email.smtp_host = v,
            11 => {
                if let Ok(n) = v.parse() {
                    self.cfg.email.smtp_port = n;
                }
            }
            12 => self.cfg.email.smtp_user = v,
            13 => self.cfg.email.smtp_password = v,
            14 => self.cfg.email.from = v,
            15 => {
                self.cfg.email.to = v
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            17 => self.cfg.ai.provider = v,
            18 => self.cfg.ai.model = v,
            19 => self.cfg.ai.api_key = v,
            21 => self.cfg.aruba.host = v,
            22 => {
                if let Ok(n) = v.parse() {
                    self.cfg.aruba.port = n;
                }
            }
            23 => self.cfg.aruba.username = v,
            24 => self.cfg.aruba.password = v,
            _ => {}
        }

        match self.cfg.save(&self.cfg_path) {
            Ok(()) => self.status_msg = format!("Saved config to {}", self.cfg_path.display()),
            Err(err) => self.status_msg = format!("Error saving config: {err}"),
        }
    }

    pub fn encrypt_all_secrets(&mut self) {
        match self.cfg.encrypt_secrets_and_save(&self.cfg_path) {
            Ok(n) => {
                // Reload decrypted into memory while keeping disk encrypted
                if let Ok((reloaded, _)) = AppConfig::load(Some(&self.cfg_path)) {
                    self.cfg = reloaded;
                }
                self.status_msg = format!("Encrypted {n} secret(s) in config.toml");
            }
            Err(err) => {
                self.status_msg = format!("Encrypt error: {err}");
            }
        }
    }

    pub fn load_selected_day(&mut self) {
        if let Some((date, _)) = self.daily_folders.get(self.selected_day_idx) {
            self.selected_day_summary = self.storage.load_day_summary(date).ok();
        } else {
            self.selected_day_summary = None;
        }
    }

    pub fn cycle_vlan_filter(&mut self) {
        let mut options: Vec<String> = self
            .devices
            .iter()
            .map(|d| self.cfg.display_vlan(&d.vlan))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        options.sort();

        if options.is_empty() {
            self.vlan_filter = None;
            return;
        }

        self.vlan_filter = match &self.vlan_filter {
            None => Some(options[0].clone()),
            Some(curr) => match options.iter().position(|o| o == curr) {
                Some(idx) if idx + 1 < options.len() => Some(options[idx + 1].clone()),
                _ => None,
            },
        };
        self.selected_device_idx = 0;
        self.status_msg = match &self.vlan_filter {
            Some(v) => format!("VLAN filter: {v}"),
            None => "VLAN filter: All".to_string(),
        };
    }

    pub fn cycle_conn_filter(&mut self) {
        self.conn_filter = match self.conn_filter.as_deref() {
            None => Some("Wired".to_string()),
            Some("Wired") => Some("Wi-Fi".to_string()),
            _ => None,
        };
        self.selected_device_idx = 0;
        self.status_msg = match &self.conn_filter {
            Some(c) => format!("Connection filter: {c}"),
            None => "Connection filter: All".to_string(),
        };
    }

    pub fn cycle_time_filter(&mut self) {
        self.time_filter = match self.time_filter.as_deref() {
            Some("Online") => Some("24h".to_string()),
            Some("24h") => None,
            _ => Some("Online".to_string()),
        };
        self.selected_device_idx = 0;
        self.status_msg = match &self.time_filter {
            Some(t) => format!("Scope: {t}"),
            None => "Scope: All history".to_string(),
        };
    }

    pub fn filtered_devices(&self) -> Vec<&KnownDevice> {
        let q = self.search_query.trim().to_lowercase();
        let now = chrono::Utc::now();
        self.devices
            .iter()
            .filter(|d| {
                if let Some(ref tf) = self.time_filter {
                    if tf == "Online" {
                        if let Some(ref ag) = self.agent {
                            if d.last_seen < ag.last_seen - chrono::Duration::seconds(5) {
                                return false;
                            }
                        }
                    } else {
                        let cutoff = now - chrono::Duration::hours(24);
                        if d.last_seen < cutoff {
                            return false;
                        }
                    }
                }
                if let Some(ref vf) = self.vlan_filter {
                    if self.cfg.display_vlan(&d.vlan) != *vf && d.vlan != *vf {
                        return false;
                    }
                }
                if let Some(ref cf) = self.conn_filter {
                    if cf == "Wired" && !d.connection_type.eq_ignore_ascii_case("Wired") {
                        return false;
                    }
                    if cf == "Wi-Fi" && !d.connection_type.starts_with("Wi-Fi") {
                        return false;
                    }
                }
                if q.is_empty() {
                    return true;
                }
                let mapped_vlan = self.cfg.display_vlan(&d.vlan).to_lowercase();
                d.mac.to_lowercase().contains(&q)
                    || d.last_ip.to_lowercase().contains(&q)
                    || d.hostname.to_lowercase().contains(&q)
                    || d.vlan.to_lowercase().contains(&q)
                    || mapped_vlan.contains(&q)
                    || d.vendor.to_lowercase().contains(&q)
                    || d.alias
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .collect()
    }

    pub fn toggle_selected_device_trusted(&mut self) {
        let target = {
            let list = self.filtered_devices();
            list.get(self.selected_device_idx)
                .map(|d| (d.mac.clone(), d.vlan.clone(), !d.trusted))
        };
        if let Some((mac, vlan, new_val)) = target {
            match self.storage.set_device_trusted(&mac, &vlan, new_val) {
                Ok(()) => {
                    self.status_msg = format!(
                        "Device {mac} ({vlan}) marked as {}",
                        if new_val { "Trusted" } else { "Untrusted" }
                    );
                    self.refresh();
                }
                Err(err) => {
                    self.status_msg = format!("Error updating device: {err}");
                }
            }
        }
    }

    pub fn delete_selected_device(&mut self) {
        let target = {
            let list = self.filtered_devices();
            list.get(self.selected_device_idx)
                .map(|d| (d.mac.clone(), d.vlan.clone()))
        };
        if let Some((mac, vlan)) = target {
            match self.storage.delete_device(&mac, &vlan) {
                Ok(()) => {
                    self.status_msg = format!("Deleted stale device {mac} ({vlan})");
                    self.refresh();
                }
                Err(err) => {
                    self.status_msg = format!("Error deleting device: {err}");
                }
            }
        }
    }
}
