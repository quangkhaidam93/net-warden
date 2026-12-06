use crate::ai::AiClient;
use crate::config::AppConfig;
use crate::email::Mailer;
use crate::models::{AlertEvent, AlertSeverity};
use crate::storage::Storage;
use crate::templates::render_alert_html;
use chrono::Utc;
use tracing::{error, info, warn};

pub struct AlertManager {
    storage: Storage,
    cfg: AppConfig,
}

impl AlertManager {
    pub fn new(storage: Storage, cfg: AppConfig) -> Self {
        Self { storage, cfg }
    }

    /// Trigger an alert with cooldown deduplication. Records to SQLite and sends HTML email if enabled.
    pub async fn trigger(
        &self,
        key: &str,
        severity: AlertSeverity,
        component: &str,
        title: &str,
        details: &str,
    ) {
        if !self.cfg.alert.enabled {
            return;
        }

        // Check cooldown
        if let Ok(Some(last)) = self.storage.last_alert_time(key) {
            let elapsed = Utc::now().signed_duration_since(last);
            if elapsed < chrono::Duration::minutes(self.cfg.alert.cooldown_mins as i64) {
                return;
            }
        }

        let mut event = AlertEvent {
            id: None,
            key: key.to_string(),
            severity,
            component: component.to_string(),
            title: title.to_string(),
            details: details.to_string(),
            created_at: Utc::now(),
            emailed: false,
        };

        let mailer = Mailer::new(self.cfg.email.clone());
        if mailer.is_enabled() {
            let ai = AiClient::new(self.cfg.ai.clone());
            let ai_analysis = if ai.is_enabled() {
                ai.analyze_alert(&event, &self.cfg.report.language).await.ok()
            } else {
                None
            };

            let html = render_alert_html(&event, ai_analysis.as_deref());
            let subject = format!("[Net Warden ALERT][{}] {}", event.severity, event.title);
            let plain = format!(
                "[{}] {} ({})\n\n{}",
                event.severity, event.title, event.component, event.details
            );

            match mailer.send_html(&subject, &html, &plain).await {
                Ok(()) => {
                    event.emailed = true;
                    info!("Sent alert email: {subject}");
                }
                Err(err) => {
                    error!("Failed to send alert email: {err:#}");
                }
            }
        } else {
            warn!("Alert triggered (email disabled): [{}] {}", severity, title);
        }

        if let Err(err) = self.storage.record_alert(&event) {
            error!("Failed to record alert in SQLite: {err:#}");
        }
    }
}
