pub mod app;
pub mod ui;

use crate::ai::AiClient;
use crate::config::AppConfig;
use crate::email::Mailer;
use crate::models::{AlertEvent, AlertSeverity};
use crate::report::run_daily_report;
use crate::storage::Storage;
use crate::templates::render_alert_html;
use anyhow::Result;
use app::{Tab, TuiApp};
use chrono::Utc;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

pub async fn run_tui(cfg: AppConfig, cfg_path: PathBuf, storage: Storage) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = TuiApp::new(cfg, cfg_path, storage);
    let res = event_loop(&mut terminal, &mut app).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut TuiApp,
) -> Result<()> {
    let mut last_tick = std::time::Instant::now();

    loop {
        terminal.draw(|f| ui::render(f, app))?;

        if event::poll(Duration::from_millis(200))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if app.search_mode {
                    match key.code {
                        KeyCode::Enter | KeyCode::Esc => {
                            app.search_mode = false;
                        }
                        KeyCode::Backspace => {
                            app.search_query.pop();
                            app.selected_device_idx = 0;
                        }
                        KeyCode::Char(c) => {
                            app.search_query.push(c);
                            app.selected_device_idx = 0;
                        }
                        _ => {}
                    }
                    continue;
                }

                if app.vlan_edit_mode {
                    match key.code {
                        KeyCode::Enter => {
                            let val = app.vlan_edit_input.clone();
                            app.save_selected_vlan_mapping(Some(val));
                            app.vlan_edit_mode = false;
                            app.vlan_edit_input.clear();
                        }
                        KeyCode::Esc => {
                            app.vlan_edit_mode = false;
                            app.vlan_edit_input.clear();
                        }
                        KeyCode::Backspace => {
                            app.vlan_edit_input.pop();
                        }
                        KeyCode::Char(c) => {
                            app.vlan_edit_input.push(c);
                        }
                        _ => {}
                    }
                    continue;
                }

                if app.setting_edit_mode {
                    match key.code {
                        KeyCode::Enter => {
                            let val = app.setting_edit_input.clone();
                            app.save_selected_setting(&val);
                            app.setting_edit_mode = false;
                            app.setting_edit_input.clear();
                        }
                        KeyCode::Esc => {
                            app.setting_edit_mode = false;
                            app.setting_edit_input.clear();
                        }
                        KeyCode::Backspace => {
                            app.setting_edit_input.pop();
                        }
                        KeyCode::Char(c) => {
                            app.setting_edit_input.push(c);
                        }
                        _ => {}
                    }
                    continue;
                }

                match key.code {
                    KeyCode::Char('q') => app.should_quit = true,
                    KeyCode::Tab => app.active_tab = app.active_tab.next(),
                    KeyCode::BackTab => app.active_tab = app.active_tab.prev(),
                    KeyCode::Char('1') => app.active_tab = Tab::Overview,
                    KeyCode::Char('2') => app.active_tab = Tab::Devices,
                    KeyCode::Char('3') => app.active_tab = Tab::Reports,
                    KeyCode::Char('4') => app.active_tab = Tab::Alerts,
                    KeyCode::Char('5') | KeyCode::Char('S') | KeyCode::Char('s') => {
                        app.active_tab = Tab::Settings;
                    }
                    KeyCode::Char('6') => app.active_tab = Tab::VlanMap,
                    KeyCode::Char('r') => {
                        app.refresh();
                        app.status_msg = "Refreshed".to_string();
                    }
                    KeyCode::Char('/') if app.active_tab == Tab::Devices => {
                        app.search_mode = true;
                    }
                    KeyCode::Char('v') if app.active_tab == Tab::Devices => {
                        app.cycle_vlan_filter();
                    }
                    KeyCode::Char('w') if app.active_tab == Tab::Devices => {
                        app.cycle_conn_filter();
                    }
                    KeyCode::Char('o') if app.active_tab == Tab::Devices => {
                        app.cycle_time_filter();
                    }
                    KeyCode::Char('d') if app.active_tab == Tab::Devices => {
                        app.delete_selected_device();
                    }
                    KeyCode::Esc if app.active_tab == Tab::Devices => {
                        app.search_query.clear();
                        app.vlan_filter = None;
                        app.conn_filter = None;
                        app.time_filter = Some("Online".to_string());
                        app.selected_device_idx = 0;
                    }
                    KeyCode::Down | KeyCode::Char('j') if app.active_tab == Tab::Devices => {
                        let max = app.filtered_devices().len();
                        if max > 0 && app.selected_device_idx + 1 < max {
                            app.selected_device_idx += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') if app.active_tab == Tab::Devices => {
                        if app.selected_device_idx > 0 {
                            app.selected_device_idx -= 1;
                        }
                    }
                    KeyCode::Down | KeyCode::Char('j') if app.active_tab == Tab::Reports => {
                        let max = app.daily_folders.len();
                        if max > 0 && app.selected_day_idx + 1 < max {
                            app.selected_day_idx += 1;
                            app.load_selected_day();
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') if app.active_tab == Tab::Reports => {
                        if app.selected_day_idx > 0 {
                            app.selected_day_idx -= 1;
                            app.load_selected_day();
                        }
                    }
                    KeyCode::Enter if app.active_tab == Tab::Reports => {
                        app.load_selected_day();
                    }
                    KeyCode::Down | KeyCode::Char('j') if app.active_tab == Tab::VlanMap => {
                        let max = app.discovered_vlan_keys().len();
                        if max > 0 && app.selected_vlan_idx + 1 < max {
                            app.selected_vlan_idx += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') if app.active_tab == Tab::VlanMap => {
                        if app.selected_vlan_idx > 0 {
                            app.selected_vlan_idx -= 1;
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('e') if app.active_tab == Tab::VlanMap => {
                        let keys = app.discovered_vlan_keys();
                        if let Some(raw) = keys.get(app.selected_vlan_idx) {
                            app.vlan_edit_input =
                                app.cfg.vlan_names.get(raw).cloned().unwrap_or_default();
                            app.vlan_edit_mode = true;
                        }
                    }
                    KeyCode::Char('x') if app.active_tab == Tab::VlanMap => {
                        app.save_selected_vlan_mapping(None);
                    }
                    KeyCode::Down | KeyCode::Char('j') if app.active_tab == Tab::Settings => {
                        let max = app.settings_items().len();
                        if max > 0 && app.selected_setting_idx + 1 < max {
                            app.selected_setting_idx += 1;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') if app.active_tab == Tab::Settings => {
                        if app.selected_setting_idx > 0 {
                            app.selected_setting_idx -= 1;
                        }
                    }
                    KeyCode::Enter | KeyCode::Char(' ') if app.active_tab == Tab::Settings => {
                        app.begin_edit_selected_setting();
                    }
                    KeyCode::Char('K') if app.active_tab == Tab::Settings => {
                        app.encrypt_all_secrets();
                    }
                    KeyCode::Char('t') if app.active_tab == Tab::Devices => {
                        app.toggle_selected_device_trusted();
                    }
                    KeyCode::Char('g') => {
                        app.status_msg = "Generating daily report...".to_string();
                        terminal.draw(|f| ui::render(f, app))?;
                        match run_daily_report(&app.storage, &app.cfg, app.cfg.email.enabled).await
                        {
                            Ok((rep, path)) => {
                                app.status_msg = format!(
                                    "Report saved: {} (+{} new)",
                                    path.display(),
                                    rep.total_new_devices
                                );
                                app.refresh();
                            }
                            Err(err) => {
                                app.status_msg = format!("Report error: {err}");
                            }
                        }
                    }
                    KeyCode::Char('c') => {
                        let res = app.storage.cleanup_old_days(app.cfg.storage.retention_days);
                        app.status_msg = if let Some(err) = res.error {
                            format!("Cleanup error: {err}")
                        } else {
                            format!("Cleanup done: {} dir(s) deleted", res.deleted_dirs.len())
                        };
                        app.refresh();
                    }
                    KeyCode::Char('e') => {
                        app.status_msg = "Sending test email...".to_string();
                        terminal.draw(|f| ui::render(f, app))?;
                        let mailer = Mailer::new(app.cfg.email.clone());
                        let ev = AlertEvent {
                            id: None,
                            key: "tui-test".to_string(),
                            severity: AlertSeverity::Warning,
                            component: "TUI/Test".to_string(),
                            title: "Net Warden Test Email".to_string(),
                            details: "This is a test email triggered from Net Warden TUI."
                                .to_string(),
                            created_at: Utc::now(),
                            emailed: false,
                        };
                        let html = render_alert_html(&ev, None);
                        match mailer
                            .send_html("[Net Warden] Test Email", &html, "Net Warden Test Email")
                            .await
                        {
                            Ok(()) => app.status_msg = "Test email sent!".to_string(),
                            Err(err) => app.status_msg = format!("Email error: {err}"),
                        }
                    }
                    KeyCode::Char('a') => {
                        app.status_msg = "Testing AI connection...".to_string();
                        terminal.draw(|f| ui::render(f, app))?;
                        let ai = AiClient::new(app.cfg.ai.clone());
                        match ai.test_connection().await {
                            Ok(msg) => app.status_msg = format!("AI OK: {msg}"),
                            Err(err) => app.status_msg = format!("AI error: {err}"),
                        }
                    }
                    _ => {}
                }
            }
        }

        if last_tick.elapsed() >= Duration::from_secs(5) {
            app.refresh();
            last_tick = std::time::Instant::now();
        }

        if app.should_quit {
            break;
        }
    }

    Ok(())
}
