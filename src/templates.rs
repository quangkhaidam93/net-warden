use crate::models::{AlertEvent, AlertSeverity, DailyReportData};
use chrono::Local;

pub fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

pub fn render_daily_report_html(r: &DailyReportData) -> String {
    let (badge_bg, badge_fg) = match r.overall_status.as_str() {
        "CRITICAL" => ("#FEE2E2", "#991B1B"),
        "ATTENTION" => ("#FEF3C7", "#92400E"),
        _ => ("#DCFCE7", "#166534"),
    };

    let ai_block = if let Some(ref summary) = r.ai_summary {
        let formatted = html_escape(summary).replace('\n', "<br/>");
        format!(
            r#"<div style="background:#F5F3FF;border-left:4px solid #7C3AED;border-radius:8px;padding:16px 18px;margin-bottom:20px;">
                <div style="font-size:13px;font-weight:700;color:#5B21B6;text-transform:uppercase;letter-spacing:0.5px;margin-bottom:8px;">✨ AI Network Summary</div>
                <div style="font-size:14px;line-height:1.6;color:#1F2937;">{formatted}</div>
            </div>"#
        )
    } else if let Some(ref err) = r.ai_error {
        format!(
            r#"<div style="background:#FEF2F2;border-left:4px solid #DC2626;border-radius:8px;padding:12px 16px;margin-bottom:20px;font-size:13px;color:#7F1D1D;">
                <strong>AI Summary unavailable:</strong> {}
            </div>"#,
            html_escape(err)
        )
    } else {
        String::new()
    };

    let cleanup_text = if let Some(ref err) = r.cleanup.error {
        format!("Cleanup error: {}", html_escape(err))
    } else if r.cleanup.deleted_dirs.is_empty() {
        format!("0 folders (&gt;{}d)", r.cleanup.retention_days)
    } else {
        format!(
            "Deleted {} day(s) ({})",
            r.cleanup.deleted_dirs.len(),
            format_bytes(r.cleanup.freed_bytes)
        )
    };

    let mut new_devices_html = String::new();
    if r.total_new_devices == 0 {
        new_devices_html.push_str(
            r#"<div style="background:#F9FAFB;border:1px dashed #D1D5DB;border-radius:8px;padding:16px;text-align:center;color:#6B7280;font-size:14px;">
                Không phát hiện thiết bị mới nào trong 24 giờ qua.
            </div>"#,
        );
    } else {
        for v in &r.vlan_summaries {
            if v.new_devices.is_empty() {
                continue;
            }
            new_devices_html.push_str(&format!(
                r#"<div style="margin-bottom:16px;">
                    <div style="font-size:14px;font-weight:700;color:#111827;margin-bottom:8px;">
                        VLAN: <span style="color:#2563EB;">{}</span> <span style="font-weight:400;color:#6B7280;">({})</span> — {} mới
                    </div>
                    <table width="100%" cellpadding="0" cellspacing="0" style="border-collapse:collapse;font-size:13px;border:1px solid #E5E7EB;border-radius:6px;overflow:hidden;">
                        <thead>
                            <tr style="background:#F3F4F6;color:#374151;text-align:left;">
                                <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">Hostname</th>
                                <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">IP</th>
                                <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">MAC / Vendor</th>
                                <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">Connection</th>
                                <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">First Seen</th>
                            </tr>
                        </thead>
                        <tbody>"#,
                html_escape(&v.vlan_name),
                html_escape(&v.subnet),
                v.new_devices.len()
            ));
            for d in &v.new_devices {
                let first_local = d.first_seen.with_timezone(&Local).format("%H:%M:%S").to_string();
                new_devices_html.push_str(&format!(
                    r#"<tr style="border-bottom:1px solid #F3F4F6;">
                        <td style="padding:8px 10px;font-weight:600;color:#111827;">{}</td>
                        <td style="padding:8px 10px;font-family:monospace;color:#374151;">{}</td>
                        <td style="padding:8px 10px;"><span style="font-family:monospace;color:#111827;">{}</span><br/><span style="font-size:11px;color:#6B7280;">{}</span></td>
                        <td style="padding:8px 10px;color:#374151;">{}</td>
                        <td style="padding:8px 10px;color:#6B7280;">{}</td>
                    </tr>"#,
                    html_escape(&d.hostname),
                    html_escape(&d.ip),
                    html_escape(&d.mac),
                    html_escape(&d.vendor),
                    html_escape(&d.connection),
                    html_escape(&first_local)
                ));
            }
            new_devices_html.push_str("</tbody></table></div>");
        }
    }

    let mut vlan_rows = String::new();
    for v in &r.vlan_summaries {
        let status_dot = if v.up {
            r#"<span style="color:#16A34A;font-weight:700;">● UP</span>"#
        } else {
            r#"<span style="color:#DC2626;font-weight:700;">● DOWN</span>"#
        };
        vlan_rows.push_str(&format!(
            r#"<tr style="border-bottom:1px solid #F3F4F6;">
                <td style="padding:8px 10px;font-weight:600;color:#111827;">{}</td>
                <td style="padding:8px 10px;font-family:monospace;color:#4B5563;">{}</td>
                <td style="padding:8px 10px;">{}</td>
                <td style="padding:8px 10px;text-align:center;">{}</td>
                <td style="padding:8px 10px;text-align:center;font-weight:700;color:{};">+{}</td>
                <td style="padding:8px 10px;color:#4B5563;">↓ {} / ↑ {}</td>
            </tr>"#,
            html_escape(&v.vlan_name),
            html_escape(&v.subnet),
            status_dot,
            v.active_devices_24h,
            if v.new_devices_count > 0 { "#D97706" } else { "#6B7280" },
            v.new_devices_count,
            format_bytes(v.rx_bytes),
            format_bytes(v.tx_bytes)
        ));
    }

    let router_health = if let Some(ref sys) = r.system {
        format!(
            r#"<div style="font-size:13px;color:#374151;line-height:1.7;">
                <strong>Router:</strong> {} ({}) &nbsp;|&nbsp;
                <strong>Uptime:</strong> {} &nbsp;|&nbsp;
                <strong>Load:</strong> {:.2} / {:.2} / {:.2} &nbsp;|&nbsp;
                <strong>RAM Used:</strong> {:.1}%
            </div>"#,
            html_escape(&sys.hostname),
            html_escape(&sys.openwrt_version),
            format_uptime(sys.uptime_secs),
            sys.load_1m,
            sys.load_5m,
            sys.load_15m,
            sys.mem_used_pct()
        )
    } else {
        r#"<div style="font-size:13px;color:#6B7280;">No router telemetry received yet.</div>"#.to_string()
    };

    let alerts_block = if r.alerts_24h.is_empty() {
        r#"<div style="font-size:13px;color:#16A34A;">No alerts recorded in the last 24 hours.</div>"#.to_string()
    } else {
        let mut items = String::new();
        for a in r.alerts_24h.iter().take(10) {
            let color = if a.severity == AlertSeverity::Critical {
                "#DC2626"
            } else {
                "#D97706"
            };
            let ts = a.created_at.with_timezone(&Local).format("%H:%M:%S").to_string();
            items.push_str(&format!(
                r#"<li style="margin-bottom:6px;font-size:13px;color:#374151;">
                    <span style="color:{color};font-weight:700;">[{}]</span> {} — <span style="color:#6B7280;">{ts}</span>
                </li>"#,
                a.severity,
                html_escape(&a.title)
            ));
        }
        format!("<ul style=\"margin:0;padding-left:18px;\">{items}</ul>")
    };

    let gen_time = r
        .generated_at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    format!(
        r#"<!DOCTYPE html>
<html lang="vi">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1.0"></head>
<body style="margin:0;padding:24px 12px;background-color:#F4F6F8;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#111827;">
  <div style="max-width:740px;margin:0 auto;background:#FFFFFF;border-radius:12px;overflow:hidden;box-shadow:0 4px 16px rgba(0,0,0,0.06);">
    <!-- Header -->
    <div style="background:linear-gradient(135deg,#0F172A 0%,#1E293B 100%);padding:24px 28px;color:#FFFFFF;">
      <table width="100%" cellpadding="0" cellspacing="0">
        <tr>
          <td>
            <div style="font-size:12px;text-transform:uppercase;letter-spacing:1px;color:#94A3B8;">Net Warden · Home Network Report</div>
            <div style="font-size:22px;font-weight:700;margin-top:4px;">Daily Report — {}</div>
            <div style="font-size:13px;color:#CBD5E1;margin-top:4px;">Router: {}</div>
          </td>
          <td style="text-align:right;vertical-align:top;">
            <span style="display:inline-block;background:{badge_bg};color:{badge_fg};font-size:12px;font-weight:700;padding:6px 12px;border-radius:999px;">{}</span>
          </td>
        </tr>
      </table>
    </div>

    <div style="padding:24px 28px;">
      {ai_block}

      <!-- KPI Cards -->
      <table width="100%" cellpadding="0" cellspacing="0" style="margin-bottom:24px;">
        <tr>
          <td width="24%" style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:8px;padding:12px;text-align:center;">
            <div style="font-size:11px;color:#64748B;text-transform:uppercase;">Active (24h)</div>
            <div style="font-size:22px;font-weight:700;color:#0F172A;margin-top:4px;">{}</div>
          </td>
          <td width="2%"></td>
          <td width="24%" style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:8px;padding:12px;text-align:center;">
            <div style="font-size:11px;color:#64748B;text-transform:uppercase;">New Devices</div>
            <div style="font-size:22px;font-weight:700;color:{};margin-top:4px;">+{}</div>
          </td>
          <td width="2%"></td>
          <td width="24%" style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:8px;padding:12px;text-align:center;">
            <div style="font-size:11px;color:#64748B;text-transform:uppercase;">VLANs</div>
            <div style="font-size:22px;font-weight:700;color:#0F172A;margin-top:4px;">{}</div>
          </td>
          <td width="2%"></td>
          <td width="22%" style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:8px;padding:12px;text-align:center;">
            <div style="font-size:11px;color:#64748B;text-transform:uppercase;">NAS Cleanup</div>
            <div style="font-size:12px;font-weight:600;color:#334155;margin-top:8px;">{cleanup_text}</div>
          </td>
        </tr>
      </table>

      <!-- New Devices -->
      <h2 style="font-size:16px;font-weight:700;color:#0F172A;margin:0 0 12px 0;border-bottom:2px solid #F1F5F9;padding-bottom:6px;">
        🆕 Thiết bị mới theo VLAN
      </h2>
      {new_devices_html}

      <!-- VLAN Overview -->
      <h2 style="font-size:16px;font-weight:700;color:#0F172A;margin:24px 0 12px 0;border-bottom:2px solid #F1F5F9;padding-bottom:6px;">
        🌐 Tổng quan VLAN
      </h2>
      <table width="100%" cellpadding="0" cellspacing="0" style="border-collapse:collapse;font-size:13px;border:1px solid #E5E7EB;">
        <thead>
          <tr style="background:#F3F4F6;color:#374151;text-align:left;">
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">VLAN</th>
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">Subnet</th>
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">Status</th>
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;text-align:center;">Active</th>
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;text-align:center;">New</th>
            <th style="padding:8px 10px;border-bottom:1px solid #E5E7EB;">Traffic</th>
          </tr>
        </thead>
        <tbody>{vlan_rows}</tbody>
      </table>

      <!-- Router Health & Alerts -->
      <h2 style="font-size:16px;font-weight:700;color:#0F172A;margin:24px 0 10px 0;border-bottom:2px solid #F1F5F9;padding-bottom:6px;">
        🩺 Router Health & Alerts (24h)
      </h2>
      <div style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:8px;padding:14px;">
        {router_health}
        <div style="margin-top:10px;padding-top:10px;border-top:1px solid #E2E8F0;">{alerts_block}</div>
      </div>
    </div>

    <div style="background:#F8FAFC;border-top:1px solid #E2E8F0;padding:14px 28px;font-size:12px;color:#64748B;">
      Generated at {gen_time} · Synology NAS Path: <code>{}</code> · Net Warden v{}
    </div>
  </div>
</body>
</html>"#,
        html_escape(&r.date),
        html_escape(&r.router_hostname),
        html_escape(&r.overall_status),
        r.total_active_devices,
        if r.total_new_devices > 0 { "#D97706" } else { "#16A34A" },
        r.total_new_devices,
        r.vlan_summaries.len(),
        html_escape(&r.nas_path),
        env!("CARGO_PKG_VERSION")
    )
}

pub fn render_alert_html(alert: &AlertEvent, ai_analysis: Option<&str>) -> String {
    let (header_bg, badge_bg) = match alert.severity {
        AlertSeverity::Critical => ("#991B1B", "#DC2626"),
        AlertSeverity::Warning => ("#92400E", "#D97706"),
    };
    let ts = alert
        .created_at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();

    let ai_section = if let Some(text) = ai_analysis {
        format!(
            r#"<div style="background:#F5F3FF;border-left:4px solid #7C3AED;border-radius:6px;padding:12px 14px;margin-top:16px;">
                <div style="font-size:12px;font-weight:700;color:#5B21B6;text-transform:uppercase;margin-bottom:4px;">✨ AI Analysis</div>
                <div style="font-size:13px;line-height:1.5;color:#1F2937;">{}</div>
            </div>"#,
            html_escape(text).replace('\n', "<br/>")
        )
    } else {
        String::new()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="vi">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1.0"></head>
<body style="margin:0;padding:24px 12px;background-color:#F4F6F8;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#111827;">
  <div style="max-width:620px;margin:0 auto;background:#FFFFFF;border-radius:12px;overflow:hidden;box-shadow:0 4px 16px rgba(0,0,0,0.08);">
    <div style="background:{header_bg};padding:20px 24px;color:#FFFFFF;">
      <span style="display:inline-block;background:{badge_bg};font-size:11px;font-weight:700;padding:4px 10px;border-radius:999px;letter-spacing:0.5px;">{}</span>
      <div style="font-size:19px;font-weight:700;margin-top:8px;">{}</div>
      <div style="font-size:12px;color:#FEE2E2;margin-top:4px;">Component: {} · Time: {ts}</div>
    </div>
    <div style="padding:20px 24px;">
      <div style="font-size:13px;font-weight:700;color:#374151;margin-bottom:6px;">Chi tiết sự cố:</div>
      <pre style="background:#F8FAFC;border:1px solid #E2E8F0;border-radius:6px;padding:12px;font-size:13px;white-space:pre-wrap;word-break:break-word;color:#1E293B;margin:0;">{}</pre>
      {ai_section}
    </div>
    <div style="background:#F8FAFC;border-top:1px solid #E2E8F0;padding:12px 24px;font-size:12px;color:#64748B;">
      Net Warden Alert System · Key: <code>{}</code>
    </div>
  </div>
</body>
</html>"#,
        alert.severity,
        html_escape(&alert.title),
        html_escape(&alert.component),
        html_escape(&alert.details),
        html_escape(&alert.key)
    )
}
