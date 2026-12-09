use crate::templates::{format_bytes, format_uptime};
use crate::tui::app::{Tab, TuiApp};
use chrono::{Local, Utc};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, Tabs, Wrap};
use ratatui::Frame;

pub fn render(f: &mut Frame, app: &TuiApp) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header Status Bar
            Constraint::Length(3), // Navigation Tabs
            Constraint::Min(10),   // Main Content
            Constraint::Length(2), // Footer Keybindings
        ])
        .split(f.area());

    render_header(f, app, chunks[0]);
    render_tabs(f, app, chunks[1]);

    match app.active_tab {
        Tab::Overview => render_overview(f, app, chunks[2]),
        Tab::Devices => render_devices(f, app, chunks[2]),
        Tab::Reports => render_reports(f, app, chunks[2]),
        Tab::Alerts => render_alerts(f, app, chunks[2]),
        Tab::Settings => render_settings(f, app, chunks[2]),
        Tab::VlanMap => render_vlan_map(f, app, chunks[2]),
    }

    render_footer(f, app, chunks[3]);
}

fn render_header(f: &mut Frame, app: &TuiApp, area: Rect) {
    let nas_span = if app.nas_ok {
        Span::styled(" NAS: OK ", Style::default().fg(Color::Black).bg(Color::Green))
    } else {
        Span::styled(" NAS: ERROR ", Style::default().fg(Color::White).bg(Color::Red))
    };

    let agent_span = if let Some(ref ag) = app.agent {
        let age = Utc::now().signed_duration_since(ag.last_seen).num_seconds();
        let effective_timeout = ag
            .interval_sec
            .map(|s| s.saturating_mul(2).saturating_add(60))
            .unwrap_or(0)
            .max(app.cfg.alert.heartbeat_timeout_secs);
        if age <= effective_timeout as i64 {
            Span::styled(
                format!(" Agent: {} ({}s ago) ", ag.router_hostname, age),
                Style::default().fg(Color::Black).bg(Color::Cyan),
            )
        } else {
            Span::styled(
                format!(" Agent: OFFLINE ({}s ago) ", age),
                Style::default().fg(Color::White).bg(Color::Red),
            )
        }
    } else {
        Span::styled(
            " Agent: Waiting for telemetry ",
            Style::default().fg(Color::Black).bg(Color::Yellow),
        )
    };

    let line = Line::from(vec![
        Span::styled(
            " NET WARDEN ",
            Style::default()
                .fg(Color::White)
                .bg(Color::Blue)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        nas_span,
        Span::raw("  "),
        agent_span,
        Span::raw(format!(
            "  Date: {}  Devices: {}  VLANs: {}",
            Local::now().format("%Y-%m-%d"),
            app.devices.len(),
            app.vlans.len()
        )),
    ]);

    let p = Paragraph::new(line).block(Block::default().borders(Borders::ALL));
    f.render_widget(p, area);
}

fn render_tabs(f: &mut Frame, app: &TuiApp, area: Rect) {
    let titles: Vec<Line> = Tab::all()
        .iter()
        .map(|t| Line::from(t.title()))
        .collect();
    let tabs = Tabs::new(titles)
        .select(app.active_tab as usize)
        .block(Block::default().borders(Borders::ALL).title("Navigation"))
        .highlight_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        );
    f.render_widget(tabs, area);
}

fn render_overview(f: &mut Frame, app: &TuiApp, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    // Left: Router Health + VLAN summary
    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(6)])
        .split(cols[0]);

    let health_text = if let Some(ref ag) = app.agent {
        if let Some(ref sys) = ag.system {
            vec![
                Line::from(format!("Router: {} ({})", sys.hostname, sys.openwrt_version)),
                Line::from(format!("Uptime: {}", format_uptime(sys.uptime_secs))),
                Line::from(format!(
                    "CPU Load: {:.2} / {:.2} / {:.2}",
                    sys.load_1m, sys.load_5m, sys.load_15m
                )),
                Line::from(format!(
                    "RAM Used: {:.1}% ({} KB free)",
                    sys.mem_used_pct(),
                    sys.mem_free_kb
                )),
            ]
        } else {
            vec![Line::from("No system metrics yet.")]
        }
    } else {
        vec![Line::from(
            "No OpenWrt agent connected yet. Run `net-warden serve` and start the OpenWrt agent.",
        )]
    };

    let health = Paragraph::new(health_text)
        .block(Block::default().borders(Borders::ALL).title("Router Health"))
        .wrap(Wrap { trim: true });
    f.render_widget(health, left_rows[0]);

    let mut grouped_vlans: std::collections::BTreeMap<String, (String, bool, u64, u64, usize)> =
        std::collections::BTreeMap::new();
    for v in &app.vlans {
        let name = app.cfg.display_vlan(&v.name);
        grouped_vlans
            .entry(name)
            .and_modify(|e| {
                if e.0.is_empty() {
                    e.0 = v.subnet.clone();
                }
                e.1 = e.1 || v.up;
                e.2 = e.2.max(v.rx_bytes);
                e.3 = e.3.max(v.tx_bytes);
            })
            .or_insert_with(|| (v.subnet.clone(), v.up, v.rx_bytes, v.tx_bytes, 0));
    }
    for d in &app.devices {
        let name = app.cfg.display_vlan(&d.vlan);
        let entry = grouped_vlans
            .entry(name)
            .or_insert_with(|| (String::new(), true, 0, 0, 0));
        entry.4 += 1;
    }

    let vlan_rows: Vec<Row> = grouped_vlans
        .into_iter()
        .map(|(name, (subnet, up, rx, tx, dev_count))| {
            Row::new(vec![
                Cell::from(name),
                Cell::from(subnet),
                Cell::from(if up { "UP" } else { "DOWN" }),
                Cell::from(dev_count.to_string()),
                Cell::from(format!("{} / {}", format_bytes(rx), format_bytes(tx))),
            ])
        })
        .collect();

    let vlan_table = Table::new(
        vlan_rows,
        [
            Constraint::Length(14),
            Constraint::Length(18),
            Constraint::Length(6),
            Constraint::Length(8),
            Constraint::Min(16),
        ],
    )
    .header(
        Row::new(vec!["VLAN", "Subnet", "State", "Devices", "RX / TX"])
            .style(Style::default().add_modifier(Modifier::BOLD)),
    )
    .block(Block::default().borders(Borders::ALL).title("VLANs"));
    f.render_widget(vlan_table, left_rows[1]);

    // Right: Recent / New devices
    let since = Utc::now() - chrono::Duration::hours(24);
    let recent_rows: Vec<Row> = app
        .devices
        .iter()
        .filter(|d| d.first_seen >= since)
        .take(20)
        .map(|d| {
            Row::new(vec![
                Cell::from(if d.hostname.is_empty() {
                    "—".to_string()
                } else {
                    d.hostname.clone()
                }),
                Cell::from(d.last_ip.clone()),
                Cell::from(app.cfg.display_vlan(&d.vlan)),
                Cell::from(d.vendor.clone()),
            ])
        })
        .collect();

    let new_table = Table::new(
        recent_rows,
        [
            Constraint::Length(18),
            Constraint::Length(15),
            Constraint::Length(12),
            Constraint::Min(15),
        ],
    )
    .header(
        Row::new(vec!["Hostname", "IP", "VLAN", "Vendor"])
            .style(Style::default().add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title("New Devices (Last 24h)"),
    );
    f.render_widget(new_table, cols[1]);
}

fn render_devices(f: &mut Frame, app: &TuiApp, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    let vlan_badge = app.vlan_filter.as_deref().unwrap_or("All");
    let conn_badge = app.conn_filter.as_deref().unwrap_or("All");
    let time_badge = app.time_filter.as_deref().unwrap_or("All");
    let search_label = if app.search_mode {
        format!(
            "VLAN: {vlan_badge} | Conn: {conn_badge} | Scope: {time_badge} | Search (typing): {}_",
            app.search_query
        )
    } else if app.search_query.is_empty() {
        format!(
            "VLAN: {vlan_badge} ('v') | Conn: {conn_badge} ('w') | Scope: {time_badge} ('o') | '/':Search 't':Trust 'd':Del Esc:Clear"
        )
    } else {
        format!(
            "VLAN: {vlan_badge} ('v') | Conn: {conn_badge} ('w') | Scope: {time_badge} ('o') | Search: '{}' ('/' edit, Esc clear)",
            app.search_query
        )
    };
    let search_box = Paragraph::new(search_label)
        .block(Block::default().borders(Borders::ALL).title("Device Filter"));
    f.render_widget(search_box, chunks[0]);

    let filtered = app.filtered_devices();
    let rows: Vec<Row> = filtered
        .iter()
        .enumerate()
        .map(|(idx, d)| {
            let style = if idx == app.selected_device_idx {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let name = d
                .alias
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if d.hostname.is_empty() {
                        "—".to_string()
                    } else {
                        d.hostname.clone()
                    }
                });
            let last_seen = d.last_seen.with_timezone(&Local).format("%m-%d %H:%M").to_string();
            Row::new(vec![
                Cell::from(if d.trusted { "✓" } else { "•" }),
                Cell::from(name),
                Cell::from(d.last_ip.clone()),
                Cell::from(d.mac.clone()),
                Cell::from(app.cfg.display_vlan(&d.vlan)),
                Cell::from(d.vendor.clone()),
                Cell::from(d.connection_type.clone()),
                Cell::from(last_seen),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(17),
            Constraint::Length(15),
            Constraint::Length(18),
            Constraint::Length(10),
            Constraint::Length(18),
            Constraint::Min(18),
            Constraint::Length(12),
        ],
    )
    .header(
        Row::new(vec![
            "Tr",
            "Name",
            "IP",
            "MAC",
            "VLAN",
            "Vendor",
            "Connection",
            "Last Seen",
        ])
        .style(Style::default().add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!("Devices ({})", filtered.len())),
    );
    f.render_widget(table, chunks[1]);
}

fn render_reports(f: &mut Frame, app: &TuiApp, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(34), Constraint::Percentage(66)])
        .split(area);

    let left_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(cols[0]);

    let day_rows: Vec<Row> = app
        .daily_folders
        .iter()
        .enumerate()
        .map(|(idx, (day, count))| {
            let style = if idx == app.selected_day_idx {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new(vec![Cell::from(day.clone()), Cell::from(count.to_string())]).style(style)
        })
        .collect();
    let days_table = Table::new(day_rows, [Constraint::Length(14), Constraint::Min(10)])
        .header(
            Row::new(vec!["Date (↑/↓)", "Snapshots"])
                .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(
                    "NAS Daily Data (Retention: {}d)",
                    app.cfg.storage.retention_days
                )),
        );
    f.render_widget(days_table, left_rows[0]);

    let rep_rows: Vec<Row> = app
        .saved_reports
        .iter()
        .map(|r| Row::new(vec![Cell::from(r.clone())]))
        .collect();
    let rep_table = Table::new(rep_rows, [Constraint::Min(16)])
        .header(
            Row::new(vec!["HTML Reports ('g': gen, 'c': clean)"])
                .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(Block::default().borders(Borders::ALL).title("Saved Reports"));
    f.render_widget(rep_table, left_rows[1]);

    // Right pane: Selected Day Detail
    if let Some(ref day) = app.selected_day_summary {
        let right_rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(6), Constraint::Min(8)])
            .split(cols[1]);

        let time_range = match (&day.first_snapshot_time, &day.last_snapshot_time) {
            (Some(a), Some(b)) => format!("{a} → {b}"),
            _ => "No snapshots".to_string(),
        };
        let info_lines = vec![
            Line::from(format!(
                "Date: {}  |  Snapshots: {} ({})  |  HTML Report: {}",
                day.date,
                day.snapshot_count,
                time_range,
                if day.has_html_report { "Yes" } else { "No" }
            )),
            Line::from(format!(
                "Router: {}  |  Last Uptime: {}  |  Avg Load: {:.2}  |  RAM: {:.1}%",
                day.router_hostname,
                format_uptime(day.last_uptime_secs),
                day.avg_load_1m,
                day.last_mem_used_pct
            )),
            Line::from(format!(
                "VLANs: {}  |  Devices seen on this day: {}",
                day.vlans.len(),
                day.devices.len()
            )),
        ];
        let info_p = Paragraph::new(info_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!("Day Overview: {}", day.date)),
            )
            .wrap(Wrap { trim: true });
        f.render_widget(info_p, right_rows[0]);

        let dev_rows: Vec<Row> = day
            .devices
            .iter()
            .map(|d| {
                let host = if d.hostname.is_empty() {
                    "—".to_string()
                } else {
                    d.hostname.clone()
                };
                Row::new(vec![
                    Cell::from(host),
                    Cell::from(d.ip.clone()),
                    Cell::from(d.mac.clone()),
                    Cell::from(app.cfg.display_vlan(&d.vlan)),
                    Cell::from(d.vendor.clone()),
                    Cell::from(format!("{}–{}", d.first_seen_time, d.last_seen_time)),
                ])
            })
            .collect();

        let dev_table = Table::new(
            dev_rows,
            [
                Constraint::Length(16),
                Constraint::Length(14),
                Constraint::Length(18),
                Constraint::Length(10),
                Constraint::Length(16),
                Constraint::Min(17),
            ],
        )
        .header(
            Row::new(vec!["Hostname", "IP", "MAC", "VLAN", "Vendor", "Seen Window"])
                .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!("Devices Seen on {}", day.date)),
        );
        f.render_widget(dev_table, right_rows[1]);
    } else {
        let empty = Paragraph::new("No daily data found on NAS yet.")
            .block(Block::default().borders(Borders::ALL).title("Day Overview"));
        f.render_widget(empty, cols[1]);
    }
}

fn render_alerts(f: &mut Frame, app: &TuiApp, area: Rect) {
    let rows: Vec<Row> = app
        .alerts
        .iter()
        .map(|a| {
            let ts = a.created_at.with_timezone(&Local).format("%m-%d %H:%M:%S").to_string();
            Row::new(vec![
                Cell::from(ts),
                Cell::from(a.severity.to_string()),
                Cell::from(a.component.clone()),
                Cell::from(a.title.clone()),
                Cell::from(if a.emailed { "Yes" } else { "No" }),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(16),
            Constraint::Length(10),
            Constraint::Length(18),
            Constraint::Min(28),
            Constraint::Length(8),
        ],
    )
    .header(
        Row::new(vec!["Time", "Severity", "Component", "Title", "Emailed"])
            .style(Style::default().add_modifier(Modifier::BOLD)),
    )
    .block(Block::default().borders(Borders::ALL).title("Alert History"));
    f.render_widget(table, area);
}

fn render_settings(f: &mut Frame, app: &TuiApp, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(8)])
        .split(area);

    let items = app.settings_items();
    let header_text = if app.setting_edit_mode {
        let label = items
            .get(app.selected_setting_idx)
            .map(|(k, _, _)| *k)
            .unwrap_or("Setting");
        let is_secret = items
            .get(app.selected_setting_idx)
            .map(|(_, _, s)| *s)
            .unwrap_or(false);
        let display_val = if is_secret {
            "*".repeat(app.setting_edit_input.chars().count())
        } else {
            app.setting_edit_input.clone()
        };
        format!("Editing '{label}': {display_val}_   (Enter: Save, Esc: Cancel)")
    } else {
        format!(
            "↑/↓: Select  |  Enter/Space: Edit or Toggle  |  K: Encrypt secrets  |  File: {}",
            app.cfg_path.display()
        )
    };

    let header = Paragraph::new(header_text)
        .block(Block::default().borders(Borders::ALL).title("Interactive Settings (Shortcut: S or 5)"));
    f.render_widget(header, chunks[0]);

    // Window rows around selected_setting_idx so it fits nicely on smaller terminals
    let visible_rows = chunks[1].height.saturating_sub(3) as usize;
    let start = if visible_rows > 0 && app.selected_setting_idx >= visible_rows {
        app.selected_setting_idx + 1 - visible_rows
    } else {
        0
    };

    let rows: Vec<Row> = items
        .iter()
        .enumerate()
        .skip(start)
        .map(|(idx, (key, val, _))| {
            let style = if idx == app.selected_setting_idx {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Row::new(vec![Cell::from(*key), Cell::from(val.clone())]).style(style)
        })
        .collect();

    let table = Table::new(rows, [Constraint::Length(30), Constraint::Min(30)])
        .header(
            Row::new(vec!["Setting", "Value"])
                .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title("Configuration (e:TestEmail, a:TestAI, g:RunReport)"),
        );
    f.render_widget(table, chunks[1]);
}

fn render_vlan_map(f: &mut Frame, app: &TuiApp, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    let keys = app.discovered_vlan_keys();
    let prompt_text = if app.vlan_edit_mode {
        let raw = keys
            .get(app.selected_vlan_idx)
            .map(|s| s.as_str())
            .unwrap_or("");
        format!(
            "Rename VLAN '{raw}' -> {}_   (Enter: Save to config.toml, Esc: Cancel)",
            app.vlan_edit_input
        )
    } else {
        "↑/↓: Select VLAN  |  Enter or 'e': Set friendly name (e.g. Home, IoT)  |  'x': Clear mapping"
            .to_string()
    };

    let header = Paragraph::new(prompt_text)
        .block(Block::default().borders(Borders::ALL).title("VLAN Name Mapping"));
    f.render_widget(header, chunks[0]);

    let rows: Vec<Row> = keys
        .iter()
        .enumerate()
        .map(|(idx, raw)| {
            let style = if idx == app.selected_vlan_idx {
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let subnet = app
                .vlans
                .iter()
                .find(|v| &v.name == raw)
                .map(|v| v.subnet.clone())
                .unwrap_or_else(|| "—".to_string());
            let dev_count = app.devices.iter().filter(|d| &d.vlan == raw).count();
            let mapped = app
                .cfg
                .vlan_names
                .get(raw)
                .cloned()
                .unwrap_or_else(|| "(unmapped)".to_string());

            Row::new(vec![
                Cell::from(raw.clone()),
                Cell::from(subnet),
                Cell::from(dev_count.to_string()),
                Cell::from(mapped),
            ])
            .style(style)
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(18),
            Constraint::Length(20),
            Constraint::Length(10),
            Constraint::Min(24),
        ],
    )
    .header(
        Row::new(vec!["Raw VLAN", "Subnet", "Devices", "Mapped Name (Report / TUI)"])
            .style(Style::default().add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!("Discovered VLANs ({})", keys.len())),
    );
    f.render_widget(table, chunks[1]);
}

fn render_footer(f: &mut Frame, app: &TuiApp, area: Rect) {
    let text = Line::from(vec![
        Span::styled(
            " q:Quit  Tab/Shift+Tab/1-6:Tabs  S:Settings  r:Refresh  g:RunReport  c:Cleanup  e:TestEmail  a:TestAI ",
            Style::default().fg(Color::Yellow),
        ),
        Span::raw(" | "),
        Span::styled(app.status_msg.clone(), Style::default().fg(Color::Green)),
    ]);
    let p = Paragraph::new(text);
    f.render_widget(p, area);
}
