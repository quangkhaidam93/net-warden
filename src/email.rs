use crate::config::EmailConfig;
use anyhow::{anyhow, Context, Result};
use lettre::message::{header::ContentType, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

pub struct Mailer {
    cfg: EmailConfig,
}

impl Mailer {
    pub fn new(cfg: EmailConfig) -> Self {
        Self { cfg }
    }

    pub fn is_enabled(&self) -> bool {
        self.cfg.enabled && !self.cfg.smtp_host.is_empty() && !self.cfg.to.is_empty()
    }

    pub async fn send_html(&self, subject: &str, html_body: &str, plain_fallback: &str) -> Result<()> {
        if !self.is_enabled() {
            return Err(anyhow!("Email is disabled or missing SMTP host/recipients"));
        }

        let from_mb: Mailbox = self
            .cfg
            .from
            .parse()
            .with_context(|| format!("Invalid 'from' email address: {}", self.cfg.from))?;

        let mut builder = Message::builder().from(from_mb).subject(subject);
        for recipient in &self.cfg.to {
            let to_mb: Mailbox = recipient
                .parse()
                .with_context(|| format!("Invalid 'to' email address: {recipient}"))?;
            builder = builder.to(to_mb);
        }

        let email = builder
            .multipart(
                MultiPart::alternative()
                    .singlepart(
                        SinglePart::builder()
                            .header(ContentType::TEXT_PLAIN)
                            .body(plain_fallback.to_string()),
                    )
                    .singlepart(
                        SinglePart::builder()
                            .header(ContentType::TEXT_HTML)
                            .body(html_body.to_string()),
                    ),
            )
            .context("Failed to build MIME email")?;

        let transport = self.build_transport()?;
        transport
            .send(email)
            .await
            .context("Failed to send email via SMTP")?;
        Ok(())
    }

    fn build_transport(&self) -> Result<AsyncSmtpTransport<Tokio1Executor>> {
        let mut builder = if self.cfg.use_starttls {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&self.cfg.smtp_host)
                .context("Failed to create STARTTLS SMTP relay")?
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::relay(&self.cfg.smtp_host)
                .context("Failed to create TLS SMTP relay")?
        };

        builder = builder.port(self.cfg.smtp_port);

        if !self.cfg.smtp_user.is_empty() {
            let creds = Credentials::new(
                self.cfg.smtp_user.clone(),
                self.cfg.smtp_password.clone(),
            );
            builder = builder.credentials(creds);
        }

        Ok(builder.build())
    }
}
