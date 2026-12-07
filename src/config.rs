use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub collector: CollectorConfig,
    pub storage: StorageConfig,
    pub report: ReportConfig,
    pub alert: AlertConfig,
    pub email: EmailConfig,
    pub ai: AiConfig,
    /// Map raw OpenWrt VLAN/interface names (e.g. "br-lan", "eth0.20") to friendly names (e.g. "Home", "IoT")
    pub vlan_names: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectorConfig {
    pub listen_addr: String,
    pub agent_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// Storage mode: "local" (mounted path) or "nfs" (Synology NFS mount)
    pub mode: String,
    /// Root path on mounted NAS (or local mount point for NFS)
    pub nas_path: PathBuf,
    /// Synology NAS IP or hostname for NFS mount (used when mode = "nfs")
    pub nfs_host: String,
    /// Synology NFS export path (e.g. "/volume1/net-warden")
    pub nfs_export: String,
    /// Number of daily folders to keep before deleting during report generation
    pub retention_days: u32,
    /// Minimum free space warning threshold in MB
    pub min_free_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportConfig {
    /// Daily report time in local HH:MM (24h)
    pub daily_time: String,
    /// Language for report & AI summary: "vi" or "en"
    pub language: String,
    /// Whether to automatically run cleanup (> retention_days) during daily report
    pub cleanup_on_report: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AlertConfig {
    pub enabled: bool,
    pub heartbeat_timeout_secs: u64,
    pub cooldown_mins: u64,
    pub cpu_load_threshold: f64,
    pub mem_used_pct_threshold: f64,
    /// VLANs where any newly discovered device triggers an immediate alert
    pub alert_on_new_vlans: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailConfig {
    pub enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    pub smtp_password: String,
    pub from: String,
    pub to: Vec<String>,
    pub use_starttls: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub enabled: bool,
    /// Provider: "gemini", "openai", "anthropic", or "ollama"
    pub provider: String,
    pub api_key: String,
    pub model: String,
    pub base_url: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            collector: CollectorConfig::default(),
            storage: StorageConfig::default(),
            report: ReportConfig::default(),
            alert: AlertConfig::default(),
            email: EmailConfig::default(),
            ai: AiConfig::default(),
            vlan_names: HashMap::new(),
        }
    }
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            listen_addr: "0.0.0.0:8080".to_string(),
            agent_token: "change-me-to-a-random-secret".to_string(),
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        let default_nas = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("net-warden-nas");
        Self {
            mode: "local".to_string(),
            nas_path: default_nas,
            nfs_host: String::new(),
            nfs_export: String::new(),
            retention_days: 30,
            min_free_mb: 1024,
        }
    }
}

impl Default for ReportConfig {
    fn default() -> Self {
        Self {
            daily_time: "08:00".to_string(),
            language: "vi".to_string(),
            cleanup_on_report: true,
        }
    }
}

impl Default for AlertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            heartbeat_timeout_secs: 300,
            cooldown_mins: 30,
            cpu_load_threshold: 3.0,
            mem_used_pct_threshold: 90.0,
            alert_on_new_vlans: vec!["lan".to_string(), "main".to_string()],
        }
    }
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            smtp_host: "smtp.gmail.com".to_string(),
            smtp_port: 587,
            smtp_user: String::new(),
            smtp_password: String::new(),
            from: "net-warden@example.com".to_string(),
            to: vec![],
            use_starttls: true,
        }
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "gemini".to_string(),
            api_key: String::new(),
            model: "gemini-2.5-flash".to_string(),
            base_url: None,
        }
    }
}

impl AppConfig {
    /// Resolve friendly VLAN name if mapped, otherwise return raw VLAN name.
    pub fn display_vlan(&self, raw: &str) -> String {
        self.vlan_names
            .get(raw)
            .filter(|s| !s.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| raw.to_string())
    }

    /// Resolve the config file path: explicit -> NET_WARDEN_CONFIG -> ~/.config/net-warden/config.toml -> OS config dir.
    pub fn resolve_path(explicit: Option<&Path>) -> PathBuf {
        if let Some(p) = explicit {
            return p.to_path_buf();
        }
        if let Ok(env_p) = std::env::var("NET_WARDEN_CONFIG") {
            if !env_p.trim().is_empty() {
                return PathBuf::from(env_p);
            }
        }
        if let Some(home) = dirs::home_dir() {
            let xdg = home.join(".config").join("net-warden").join("config.toml");
            if xdg.exists() {
                return xdg;
            }
            if let Some(os_cfg) = dirs::config_dir() {
                let app_support = os_cfg.join("net-warden").join("config.toml");
                if app_support.exists() {
                    return app_support;
                }
            }
            return xdg;
        }
        PathBuf::from("config.toml")
    }

    pub fn load(explicit: Option<&Path>) -> Result<(Self, PathBuf)> {
        let path = Self::resolve_path(explicit);
        let mut cfg = if path.exists() {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("Failed to read config file {}", path.display()))?;
            toml::from_str::<AppConfig>(&raw)
                .with_context(|| format!("Failed to parse TOML in {}", path.display()))?
        } else {
            AppConfig::default()
        };

        // Apply environment variable overrides for secrets
        if let Ok(v) = std::env::var("NET_WARDEN_AGENT_TOKEN") {
            if !v.is_empty() {
                cfg.collector.agent_token = v;
            }
        }
        if let Ok(v) = std::env::var("NET_WARDEN_SMTP_PASS") {
            if !v.is_empty() {
                cfg.email.smtp_password = v;
            }
        }
        if let Ok(v) = std::env::var("NET_WARDEN_AI_KEY") {
            if !v.is_empty() {
                cfg.ai.api_key = v;
            }
        }

        Ok((cfg, path))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create config dir {}", parent.display()))?;
        }
        let content = toml::to_string_pretty(self).context("Failed to serialize config")?;
        std::fs::write(path, content)
            .with_context(|| format!("Failed to write config {}", path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            let _ = std::fs::set_permissions(path, perms);
        }

        Ok(())
    }
}
