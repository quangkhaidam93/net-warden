use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "net-warden",
    version,
    about = "Home network monitor & manager for OpenWrt + Synology NAS"
)]
pub struct Cli {
    /// Path to config.toml (overrides default XDG / Application Support path)
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Launch the Interactive Terminal UI (default when no subcommand is given)
    Tui,
    /// Run the Collector HTTP server, alert watchdog, and daily report scheduler
    Serve,
    /// Generate (and optionally email) the daily report and run >retention_days NAS cleanup
    Report {
        /// Do not send email; only save HTML to NAS
        #[arg(long)]
        no_email: bool,
    },
    /// Delete daily NAS folders older than N days (default from config: 30)
    Cleanup {
        #[arg(long)]
        days: Option<u32>,
    },
    /// Send a test HTML alert email using the configured SMTP settings
    TestEmail,
    /// Test AI provider connectivity
    TestAi,
    /// Test Synology NAS storage connection (local path or NFS mount)
    TestNas,
    /// Test Aruba Instant (IAP) Wi-Fi client discovery
    TestAruba,
    /// Interactive wizard to discover Synology NAS on LAN, pick an NFS share, and mount it
    NasWizard,
    /// Manage configuration file
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Interactively initialize config.toml
    Init,
    /// Print the resolved config.toml path
    Path,
    /// Print the current configuration (with secrets redacted)
    Show,
    /// Encrypt plaintext secrets (passwords, tokens, API keys) in config.toml
    Encrypt,
}
