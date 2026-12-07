mod ai;
mod alert;
mod aruba;
mod cli;
mod collector;
mod config;
mod crypto;
mod email;
mod models;
mod nas_nfs;
mod oui;
mod report;
mod storage;
mod templates;
mod tui;

use crate::ai::AiClient;
use crate::cli::{Cli, Commands, ConfigAction};
use crate::config::AppConfig;
use crate::email::Mailer;
use crate::models::{AlertEvent, AlertSeverity};
use crate::report::run_daily_report;
use crate::storage::Storage;
use crate::templates::render_alert_html;
use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use std::io::{self, Write};
use std::path::Path;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let (cfg, cfg_path) = AppConfig::load(cli.config.as_deref())?;

    // Only initialize stdout tracing for non-TUI commands so it doesn't corrupt the terminal UI
    let is_tui = matches!(cli.command, None | Some(Commands::Tui));
    if !is_tui {
        tracing_subscriber::fmt()
            .with_env_filter(
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
            )
            .init();
    }

    match cli.command {
        None | Some(Commands::Tui) => {
            let storage = Storage::open(&cfg.storage.nas_path)?;
            tui::run_tui(cfg, cfg_path, storage).await?;
        }
        Some(Commands::Serve) => {
            let storage = Storage::open(&cfg.storage.nas_path)?;
            collector::run_server(cfg, storage).await?;
        }
        Some(Commands::Report { no_email }) => {
            let storage = Storage::open(&cfg.storage.nas_path)?;
            let (rep, path) = run_daily_report(&storage, &cfg, !no_email).await?;
            println!(
                "Daily report generated for {} -> {} (active: {}, new: {}, deleted old dirs: {})",
                rep.date,
                path.display(),
                rep.total_active_devices,
                rep.total_new_devices,
                rep.cleanup.deleted_dirs.len()
            );
        }
        Some(Commands::Cleanup { days }) => {
            let storage = Storage::open(&cfg.storage.nas_path)?;
            let retention = days.unwrap_or(cfg.storage.retention_days);
            let res = storage.cleanup_old_days(retention);
            if let Some(err) = res.error {
                eprintln!("Cleanup error: {err}");
                std::process::exit(1);
            }
            println!(
                "Cleaned up {} folder(s) older than {} days ({} bytes freed)",
                res.deleted_dirs.len(),
                retention,
                res.freed_bytes
            );
        }
        Some(Commands::TestEmail) => {
            let mailer = Mailer::new(cfg.email.clone());
            let ev = AlertEvent {
                id: None,
                key: "cli-test".to_string(),
                severity: AlertSeverity::Warning,
                component: "CLI/Test".to_string(),
                title: "Net Warden SMTP Test".to_string(),
                details: "SMTP configuration verified successfully.".to_string(),
                created_at: Utc::now(),
                emailed: false,
            };
            let html = render_alert_html(&ev, None);
            mailer
                .send_html("[Net Warden] SMTP Test", &html, "Net Warden SMTP Test")
                .await?;
            println!("Test email sent successfully!");
        }
        Some(Commands::TestAi) => {
            let ai = AiClient::new(cfg.ai.clone());
            let reply = ai.test_connection().await?;
            println!("AI Response: {reply}");
        }
        Some(Commands::TestNas) => {
            let storage = Storage::open(&cfg.storage.nas_path)?;
            storage.check_nas_writable()?;
            if cfg.storage.mode.eq_ignore_ascii_case("nfs") {
                println!(
                    "Synology NAS NFS mount OK ({}:{} -> {})",
                    cfg.storage.nfs_host,
                    cfg.storage.nfs_export,
                    cfg.storage.nas_path.display()
                );
            } else {
                println!("Local NAS storage path OK ({})", cfg.storage.nas_path.display());
            }
        }
        Some(Commands::TestAruba) => {
            let client = aruba::ArubaClient::new(cfg.aruba.clone())?;
            let clients = client.fetch_wifi_clients().await?;
            println!("Aruba IAP OK — {} Wi-Fi client(s) connected:", clients.len());
            for c in clients {
                println!("  {} | {} ({})", c.mac, c.ssid, c.band);
            }
        }
        Some(Commands::NasWizard) => {
            let mut cfg_mut = cfg.clone();
            nas_nfs::run_nfs_wizard(&mut cfg_mut, &cfg_path).await?;
        }
        Some(Commands::Config { action }) => match action {
            ConfigAction::Path => {
                println!("{}", cfg_path.display());
            }
            ConfigAction::Show => {
                let mut redacted = cfg.clone();
                if !redacted.collector.agent_token.is_empty() {
                    redacted.collector.agent_token = "***".to_string();
                }
                if !redacted.email.smtp_password.is_empty() {
                    redacted.email.smtp_password = "***".to_string();
                }
                if !redacted.ai.api_key.is_empty() {
                    redacted.ai.api_key = "***".to_string();
                }
                if !redacted.aruba.password.is_empty() {
                    redacted.aruba.password = "***".to_string();
                }
                println!("{}", toml::to_string_pretty(&redacted)?);
            }
            ConfigAction::Init => {
                interactive_config_init(&cfg_path).await?;
            }
            ConfigAction::Encrypt => {
                let mut cfg_mut = cfg.clone();
                let count = cfg_mut.encrypt_secrets_and_save(&cfg_path)?;
                println!(
                    "Encrypted {count} secret(s) in {} (using ChaCha20-Poly1305).",
                    cfg_path.display()
                );
            }
        },
    }

    Ok(())
}

fn prompt(label: &str, default: &str) -> Result<String> {
    print!("{label} [{default}]: ");
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let trimmed = input.trim();
    if trimmed.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

async fn interactive_config_init(path: &Path) -> Result<()> {
    println!("Initializing Net Warden config at {}", path.display());
    let mut cfg = AppConfig::default();

    cfg.collector.listen_addr = prompt("Collector listen address", &cfg.collector.listen_addr)?;
    cfg.collector.agent_token = prompt("Agent auth token", &cfg.collector.agent_token)?;
    cfg.storage.mode = prompt(
        "Synology NAS mode (nfs, local)",
        "nfs",
    )?;
    if cfg.storage.mode.eq_ignore_ascii_case("nfs") {
        nas_nfs::run_nfs_wizard(&mut cfg, path).await?;
    } else {
        let nas_str = prompt(
            "Synology NAS storage path",
            &cfg.storage.nas_path.display().to_string(),
        )?;
        cfg.storage.nas_path = std::path::PathBuf::from(nas_str);
    }
    cfg.storage.retention_days = prompt("Retention days", &cfg.storage.retention_days.to_string())?
        .parse()
        .unwrap_or(30);
    cfg.report.daily_time = prompt("Daily report time (HH:MM)", &cfg.report.daily_time)?;
    cfg.report.language = prompt("Report language (vi/en)", &cfg.report.language)?;

    let email_en = prompt("Enable email reports/alerts? (true/false)", "false")?;
    cfg.email.enabled = email_en.eq_ignore_ascii_case("true");
    if cfg.email.enabled {
        cfg.email.smtp_host = prompt("SMTP host", &cfg.email.smtp_host)?;
        cfg.email.smtp_port = prompt("SMTP port", &cfg.email.smtp_port.to_string())?
            .parse()
            .unwrap_or(587);
        cfg.email.smtp_user = prompt("SMTP username", "")?;
        cfg.email.smtp_password = prompt("SMTP password (or use NET_WARDEN_SMTP_PASS)", "")?;
        cfg.email.from = prompt("From email", &cfg.email.from)?;
        let to_raw = prompt("Recipient email(s) (comma-separated)", "")?;
        cfg.email.to = to_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    let ai_en = prompt("Enable AI summary? (true/false)", "false")?;
    cfg.ai.enabled = ai_en.eq_ignore_ascii_case("true");
    if cfg.ai.enabled {
        cfg.ai.provider = prompt("AI provider (gemini/openai/anthropic/ollama)", &cfg.ai.provider)?;
        cfg.ai.model = prompt("AI model", &cfg.ai.model)?;
        cfg.ai.api_key = prompt("AI API key (or use NET_WARDEN_AI_KEY)", "")?;
    }

    cfg.save(path)?;
    println!("Saved config to {}", path.display());
    Ok(())
}
