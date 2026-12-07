use crate::config::ArubaConfig;
use crate::models::WifiClient;
use crate::oui::normalize_mac;
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde_json::json;
use std::time::Duration;

pub struct ArubaClient {
    http: Client,
    cfg: ArubaConfig,
}

impl ArubaClient {
    pub fn new(cfg: ArubaConfig) -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .danger_accept_invalid_certs(cfg.accept_invalid_certs)
            .build()
            .context("Failed to build Aruba HTTP client")?;
        Ok(Self { http, cfg })
    }

    pub fn is_enabled(&self) -> bool {
        self.cfg.enabled && !self.cfg.host.trim().is_empty()
    }

    fn base_url(&self) -> String {
        format!("https://{}:{}", self.cfg.host.trim(), self.cfg.port)
    }

    /// Authenticate to Aruba Instant REST API, run `show clients`, and logout.
    pub async fn fetch_wifi_clients(&self) -> Result<Vec<WifiClient>> {
        if self.cfg.host.trim().is_empty() {
            return Err(anyhow!("aruba.host is not configured"));
        }

        let base = self.base_url();
        let login_url = format!("{base}/rest/login");
        let login_resp = self
            .http
            .post(&login_url)
            .header("Accept", "application/json")
            .json(&json!({
                "user": self.cfg.username,
                "passwd": self.cfg.password
            }))
            .send()
            .await
            .with_context(|| format!("Failed to connect to Aruba IAP at {login_url}"))?;

        if !login_resp.status().is_success() {
            let status = login_resp.status();
            let text = login_resp.text().await.unwrap_or_default();
            return Err(anyhow!("Aruba IAP login failed ({status}): {text}"));
        }

        let login_json: serde_json::Value = login_resp
            .json()
            .await
            .context("Failed to parse Aruba IAP login JSON")?;
        let sid = login_json["sid"]
            .as_str()
            .ok_or_else(|| anyhow!("Aruba IAP login did not return 'sid': {login_json}"))?
            .to_string();

        let show_url = format!(
            "{base}/rest/show-cmd?iap_ip_addr={}&cmd=show%20clients&sid={sid}",
            self.cfg.host.trim()
        );
        let cmd_res = self
            .http
            .get(&show_url)
            .header("Accept", "application/json")
            .send()
            .await;

        // Always attempt logout to avoid exhausting IAP session slots
        let logout_url = format!("{base}/rest/logout");
        let _ = self
            .http
            .post(&logout_url)
            .json(&json!({ "sid": sid }))
            .send()
            .await;

        let resp = cmd_res.context("Aruba IAP show clients request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Aruba IAP show clients failed ({status}): {text}"));
        }

        let raw = resp.text().await?;
        Ok(parse_aruba_show_clients(&raw))
    }
}

/// Parse Aruba Instant `show clients` response (supports both JSON object/array and CLI text table).
pub fn parse_aruba_show_clients(raw: &str) -> Vec<WifiClient> {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        // Case 1: JSON contains a string field like "Command output" or "output"
        if let Some(text) = val
            .get("Command output")
            .or_else(|| val.get("output"))
            .and_then(|v| v.as_str())
        {
            return parse_aruba_text_table(text);
        }
        // Case 2: JSON contains an array of client objects (e.g. "Client List" or top-level array)
        let arr_opt = val
            .as_array()
            .or_else(|| val.get("Client List").and_then(|v| v.as_array()))
            .or_else(|| val.get("clients").and_then(|v| v.as_array()));
        if let Some(arr) = arr_opt {
            let mut out = Vec::new();
            for item in arr {
                let mac_raw = item
                    .get("MAC")
                    .or_else(|| item.get("MAC Address"))
                    .or_else(|| item.get("mac"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !looks_like_mac(mac_raw) {
                    continue;
                }
                let ssid = item
                    .get("ESSID")
                    .or_else(|| item.get("Network"))
                    .or_else(|| item.get("ssid"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Wi-Fi")
                    .to_string();
                let band_raw = item
                    .get("Radio")
                    .or_else(|| item.get("Band"))
                    .or_else(|| item.get("Channel"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let band = infer_band(band_raw);
                let signal_dbm = item
                    .get("Signal")
                    .or_else(|| item.get("SNR"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0) as i32;
                out.push(WifiClient {
                    mac: normalize_mac(mac_raw),
                    ssid,
                    band,
                    signal_dbm,
                    noise_dbm: 0,
                    rx_bitrate_kbps: 0,
                    tx_bitrate_kbps: 0,
                });
            }
            if !out.is_empty() {
                return out;
            }
        }
    }

    parse_aruba_text_table(raw)
}

fn parse_aruba_text_table(text: &str) -> Vec<WifiClient> {
    let mut out = Vec::new();
    let mut header_cols: Vec<(usize, String)> = Vec::new();

    for line in text.lines() {
        let lower = line.to_lowercase();
        if lower.contains("mac address") && lower.contains("essid") {
            // Record approximate column positions if needed, or fall back to token scan
            for key in ["essid", "channel", "type", "radio"] {
                if let Some(pos) = lower.find(key) {
                    header_cols.push((pos, key.to_string()));
                }
            }
            continue;
        }

        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(mac_idx) = tokens.iter().position(|t| looks_like_mac(t)) else {
            continue;
        };
        let mac = normalize_mac(tokens[mac_idx]);

        // In Aruba `show clients`: Name IP MAC OS ESSID AccessPoint Channel Type ...
        // Or if OS has spaces/missing, find ESSID by scanning after MAC:
        let mut ssid = "Wi-Fi".to_string();
        let mut band = String::new();

        // Try column-based extraction for ESSID & Channel if header was found
        if let Some((essid_pos, _)) = header_cols.iter().find(|(_, k)| k == "essid") {
            if line.len() > *essid_pos {
                let slice = line[*essid_pos..].trim_start();
                if let Some(tok) = slice.split_whitespace().next() {
                    if !tok.is_empty() && tok != "--" {
                        ssid = tok.to_string();
                    }
                }
            }
        } else if mac_idx + 2 < tokens.len() {
            // Fallback heuristic: token after OS
            ssid = tokens[mac_idx + 2].to_string();
        }

        if let Some((ch_pos, _)) = header_cols.iter().find(|(_, k)| k == "channel") {
            if line.len() > *ch_pos {
                let slice = line[*ch_pos..].trim_start();
                if let Some(tok) = slice.split_whitespace().next() {
                    band = infer_band(tok);
                }
            }
        }
        if band.is_empty() {
            for tok in &tokens[mac_idx + 1..] {
                let b = infer_band(tok);
                if !b.is_empty() {
                    band = b;
                    break;
                }
            }
        }

        out.push(WifiClient {
            mac,
            ssid,
            band,
            signal_dbm: 0,
            noise_dbm: 0,
            rx_bitrate_kbps: 0,
            tx_bitrate_kbps: 0,
        });
    }
    out
}

fn looks_like_mac(s: &str) -> bool {
    let hex_count = s.chars().filter(|c| c.is_ascii_hexdigit()).count();
    let sep_count = s.chars().filter(|c| *c == ':' || *c == '-').count();
    hex_count == 12 && (sep_count == 5 || sep_count == 0)
}

fn infer_band(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.contains("5g") || lower.contains("5ghz") || lower.contains("802.11a") || lower.contains("ac") || lower.contains("ax") {
        // Note: check channel number if purely numeric or like "36+" / "149E"
        return "5GHz".to_string();
    }
    if lower.contains("2.4") || lower.contains("2g") || lower.contains("802.11b") || lower.contains("802.11g") {
        return "2.4GHz".to_string();
    }
    // Check channel number prefix (e.g. "36+", "149", "6", "11")
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    if let Ok(ch) = digits.parse::<u32>() {
        if ch >= 36 {
            return "5GHz".to_string();
        } else if ch >= 1 {
            return "2.4GHz".to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_aruba_json_clients() {
        let json_raw = r#"{
            "Client List": [
                {
                    "Name": "iPhone-Khai",
                    "IP Address": "192.168.10.21",
                    "MAC": "aa:bb:cc:11:22:33",
                    "ESSID": "Home-WiFi",
                    "Radio": "5GHz",
                    "Signal": -54
                }
            ]
        }"#;
        let clients = parse_aruba_show_clients(json_raw);
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].mac, "AA:BB:CC:11:22:33");
        assert_eq!(clients[0].ssid, "Home-WiFi");
        assert_eq!(clients[0].band, "5GHz");
        assert_eq!(clients[0].signal_dbm, -54);
    }

    #[test]
    fn test_parse_aruba_text_table() {
        let text_raw = "\
Client List
-----------
Name         IP Address     MAC Address        OS       ESSID      Access Point  Channel  Type  Role
----         ----------     -----------        --       -----      ------------  -------  ----  ----
iphone       192.168.10.21  aa:bb:cc:11:22:33  iOS      Home-WiFi  ap-living     149E     AC    Home-WiFi
esp32-lamp   192.168.20.15  24:0a:c4:44:55:66  Linux    IoT-WiFi   ap-living     6        GN    IoT-WiFi
";
        let clients = parse_aruba_show_clients(text_raw);
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0].mac, "AA:BB:CC:11:22:33");
        assert_eq!(clients[0].ssid, "Home-WiFi");
        assert_eq!(clients[0].band, "5GHz");
        assert_eq!(clients[1].mac, "24:0A:C4:44:55:66");
        assert_eq!(clients[1].ssid, "IoT-WiFi");
        assert_eq!(clients[1].band, "2.4GHz");
    }

    #[test]
    fn test_parse_real_aruba_iap_response() {
        let real_json = r#"{
            "Status": "Success",
            "Status-code": 0,
            "Command output": "cli output: \n\nCOMMAND=show clients\n\r\nClient List\n-----------\nName                       IP Address      MAC Address        OS       ESSID    Access Point  Channel  Type  Role     IPv6 Address                            Signal    Speed (mbps)\n----                       ----------      -----------        --       -----    ------------  -------  ----  ----     ------------                            ------    ------------\n                           192.168.1.58    16:9b:5e:9b:8f:66  OS X     DQK      AP F1         36E      a-HE  DQK      2402:800:631d:522c::f4a                 58(good)  1200(good)\nIndoorcam                  192.168.20.198  04:17:b6:db:f7:68  NOFP     DQK-IoT  AP G0         1        GN    DQK-IoT  fe80::290:4cff:fec5:f768                51(good)  72(good)\nKs-Homepod                 192.168.1.240   ac:bc:b5:f2:7e:fb  NOFP     DQK      AP F1         36       AN    DQK      2402:800:631d:522c:521:976b:bf8d:c4e1   45(good)  72(good)\n"
        }"#;
        let clients = parse_aruba_show_clients(real_json);
        assert_eq!(clients.len(), 3);
        assert_eq!(clients[0].mac, "16:9B:5E:9B:8F:66");
        assert_eq!(clients[0].ssid, "DQK");
        assert_eq!(clients[0].band, "5GHz");
        assert_eq!(clients[1].mac, "04:17:B6:DB:F7:68");
        assert_eq!(clients[1].ssid, "DQK-IoT");
        assert_eq!(clients[1].band, "2.4GHz");
        assert_eq!(clients[2].mac, "AC:BC:B5:F2:7E:FB");
        assert_eq!(clients[2].ssid, "DQK");
        assert_eq!(clients[2].band, "5GHz");
    }
}
