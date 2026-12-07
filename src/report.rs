use crate::ai::AiClient;
use crate::alert::AlertManager;
use crate::config::AppConfig;
use crate::email::Mailer;
use crate::models::{AlertSeverity, CleanupSummary, DailyReportData};
use crate::storage::Storage;
use crate::templates::render_daily_report_html;
use anyhow::Result;
use tracing::{error, info, warn};

/// Generate the daily report, run >retention_days NAS cleanup, call AI summary, save HTML to NAS, and send email.
pub async fn run_daily_report(
    storage: &Storage,
    cfg: &AppConfig,
    send_email: bool,
) -> Result<(DailyReportData, std::path::PathBuf)> {
    // 1. Run NAS retention cleanup (> retention_days, default 30 days)
    let cleanup = if cfg.report.cleanup_on_report {
        let res = storage.cleanup_old_days(cfg.storage.retention_days);
        if let Some(ref err) = res.error {
            let alerts = AlertManager::new(storage.clone(), cfg.clone());
            alerts
                .trigger(
                    "cleanup-error",
                    AlertSeverity::Warning,
                    "Storage/Cleanup",
                    "Failed to clean up old NAS data",
                    err,
                )
                .await;
        } else if !res.deleted_dirs.is_empty() {
            info!(
                "Cleaned up {} old NAS day folders ({} bytes freed)",
                res.deleted_dirs.len(),
                res.freed_bytes
            );
        }
        res
    } else {
        CleanupSummary {
            retention_days: cfg.storage.retention_days,
            deleted_dirs: vec![],
            freed_bytes: 0,
            error: None,
        }
    };

    // 2. Build report data (with friendly VLAN name mappings)
    let mut report = storage.build_daily_report_data(cleanup, &cfg.vlan_names)?;

    // 3. AI Summary
    let ai = AiClient::new(cfg.ai.clone());
    if ai.is_enabled() {
        match ai.summarize_daily_report(&report, &cfg.report.language).await {
            Ok(summary) => {
                report.ai_summary = Some(summary);
            }
            Err(err) => {
                warn!("AI summary failed: {err:#}");
                report.ai_error = Some(format!("{err}"));
            }
        }
    }

    // 4. Render & Save HTML to NAS
    let html = render_daily_report_html(&report);
    let saved_path = storage.save_report_html(&report.date, &html)?;
    info!("Saved daily HTML report to {}", saved_path.display());

    // 5. Send Email
    if send_email {
        let mailer = Mailer::new(cfg.email.clone());
        if mailer.is_enabled() {
            let subject = format!(
                "[Net Warden] Daily Report {} — {} new device(s) [{}]",
                report.date, report.total_new_devices, report.overall_status
            );
            let plain = format!(
                "Net Warden Daily Report ({})\nStatus: {}\nActive (24h): {}\nNew Devices: {}\n\nAI Summary:\n{}",
                report.date,
                report.overall_status,
                report.total_active_devices,
                report.total_new_devices,
                report.ai_summary.as_deref().unwrap_or("N/A")
            );
            if let Err(err) = mailer.send_html(&subject, &html, &plain).await {
                error!("Failed to send daily report email: {err:#}");
                let alerts = AlertManager::new(storage.clone(), cfg.clone());
                alerts
                    .trigger(
                        "report-email-error",
                        AlertSeverity::Warning,
                        "Email/Report",
                        "Failed to send Daily Report email",
                        &format!("{err:#}"),
                    )
                    .await;
            } else {
                info!("Sent daily report email: {subject}");
            }
        } else {
            warn!("Email is disabled or not configured; report saved locally only.");
        }
    }

    Ok((report, saved_path))
}
