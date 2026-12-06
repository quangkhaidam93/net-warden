use crate::config::AiConfig;
use crate::models::{AlertEvent, DailyReportData};
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::json;
use std::time::Duration;

pub struct AiClient {
    http: Client,
    cfg: AiConfig,
}

impl AiClient {
    pub fn new(cfg: AiConfig) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self { http, cfg }
    }

    pub fn is_enabled(&self) -> bool {
        self.cfg.enabled && (!self.cfg.api_key.is_empty() || self.cfg.provider == "ollama")
    }

    pub async fn summarize_daily_report(
        &self,
        report: &DailyReportData,
        language: &str,
    ) -> Result<String> {
        let lang_hint = if language.eq_ignore_ascii_case("vi") {
            "Vietnamese"
        } else {
            "English"
        };

        let compact = serde_json::to_string(&json!({
            "date": report.date,
            "router": report.router_hostname,
            "status": report.overall_status,
            "total_active_devices": report.total_active_devices,
            "total_new_devices": report.total_new_devices,
            "vlans": report.vlan_summaries.iter().map(|v| json!({
                "name": v.vlan_name,
                "subnet": v.subnet,
                "active": v.active_devices_24h,
                "new_devices": v.new_devices,
            })).collect::<Vec<_>>(),
            "alerts_count": report.alerts_24h.len(),
            "cleanup_deleted_days": report.cleanup.deleted_dirs,
            "system": report.system,
        }))?;

        let prompt = format!(
            "You are Net Warden AI, a home network security & operations assistant. \
             Write a concise, clear executive summary in {lang_hint} (3-5 bullet points, plain text without markdown code blocks) \
             for this daily home network report. Highlight: (1) new devices per VLAN and whether any look unusual, \
             (2) router health/uptime, (3) any alerts or NAS retention cleanup results. Data:\n{compact}"
        );

        self.generate_text(&prompt).await
    }

    pub async fn analyze_alert(&self, alert: &AlertEvent, language: &str) -> Result<String> {
        let lang_hint = if language.eq_ignore_ascii_case("vi") {
            "Vietnamese"
        } else {
            "English"
        };
        let prompt = format!(
            "You are Net Warden AI. In 2-3 concise sentences in {lang_hint}, explain the likely cause and recommended action for this network alert:\n\
             Severity: {}\nComponent: {}\nTitle: {}\nDetails: {}",
            alert.severity, alert.component, alert.title, alert.details
        );
        self.generate_text(&prompt).await
    }

    pub async fn test_connection(&self) -> Result<String> {
        self.generate_text("Reply with: Net Warden AI connection OK.")
            .await
    }

    async fn generate_text(&self, prompt: &str) -> Result<String> {
        match self.cfg.provider.to_lowercase().as_str() {
            "gemini" => self.call_gemini(prompt).await,
            "openai" => self.call_openai(prompt).await,
            "anthropic" => self.call_anthropic(prompt).await,
            "ollama" => self.call_ollama(prompt).await,
            other => Err(anyhow!("Unsupported AI provider: {other}")),
        }
    }

    async fn call_gemini(&self, prompt: &str) -> Result<String> {
        let base = self
            .cfg
            .base_url
            .as_deref()
            .unwrap_or("https://generativelanguage.googleapis.com/v1beta");
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            base.trim_end_matches('/'),
            self.cfg.model,
            self.cfg.api_key
        );
        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }]
        });
        let resp = self.http.post(url).json(&body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Gemini API error ({status}): {text}"));
        }
        let val: serde_json::Value = resp.json().await?;
        val["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| anyhow!("Unexpected Gemini response format"))
    }

    async fn call_openai(&self, prompt: &str) -> Result<String> {
        let base = self
            .cfg
            .base_url
            .as_deref()
            .unwrap_or("https://api.openai.com/v1");
        let url = format!("{}/chat/completions", base.trim_end_matches('/'));
        let body = json!({
            "model": self.cfg.model,
            "messages": [{ "role": "user", "content": prompt }],
            "temperature": 0.3
        });
        let resp = self
            .http
            .post(url)
            .bearer_auth(&self.cfg.api_key)
            .json(&body)
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("OpenAI API error ({status}): {text}"));
        }
        let val: serde_json::Value = resp.json().await?;
        val["choices"][0]["message"]["content"]
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| anyhow!("Unexpected OpenAI response format"))
    }

    async fn call_anthropic(&self, prompt: &str) -> Result<String> {
        let base = self
            .cfg
            .base_url
            .as_deref()
            .unwrap_or("https://api.anthropic.com/v1");
        let url = format!("{}/messages", base.trim_end_matches('/'));
        let body = json!({
            "model": self.cfg.model,
            "max_tokens": 600,
            "messages": [{ "role": "user", "content": prompt }]
        });
        let resp = self
            .http
            .post(url)
            .header("x-api-key", &self.cfg.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Anthropic API error ({status}): {text}"));
        }
        let val: serde_json::Value = resp.json().await?;
        val["content"][0]["text"]
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| anyhow!("Unexpected Anthropic response format"))
    }

    async fn call_ollama(&self, prompt: &str) -> Result<String> {
        let base = self
            .cfg
            .base_url
            .as_deref()
            .unwrap_or("http://127.0.0.1:11434");
        let url = format!("{}/api/generate", base.trim_end_matches('/'));
        let body = json!({
            "model": self.cfg.model,
            "prompt": prompt,
            "stream": false
        });
        let resp = self.http.post(url).json(&body).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Ollama API error ({status}): {text}"));
        }
        let val: serde_json::Value = resp.json().await?;
        val["response"]
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| anyhow!("Unexpected Ollama response format"))
    }
}
