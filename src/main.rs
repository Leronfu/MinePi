#![allow(dead_code, unused_imports)]

mod app;
mod config;
mod hardware;
mod helper;
mod importer;
mod monitor;
mod providers;
mod server;
mod ui;
mod zerotier;

use anyhow::{Context, Result};
use app::App;
use clap::Parser;
use config::AppPaths;
use crossterm::{
    cursor::Show,
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use tracing::info;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

#[derive(Parser, Debug)]
#[command(
    name = "minepi",
    version = "0.1.0 (with itzg/mc-image-helper, Apache-2.0)",
    author = "Leronfu",
    about = "Fast Minecraft server deployment and monitoring for Linux and SBCs",
    long_about = "MinePi is a TUI/CLI utility for deploying and managing Minecraft servers on single-board computers (Raspberry Pi, Orange Pi) and Linux servers.\nIncludes itzg/mc-image-helper (Apache License 2.0)."
)]
struct Cli {
    /// Force 7-bit ASCII banners and symbols (safe for non-UTF8 terminals)
    #[arg(long)]
    ascii_safe: bool,

    /// Set custom logging filter (e.g. debug, trace, info)
    #[arg(long, default_value = "info")]
    log_level: String,
}

fn setup_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        // Clean up terminal mode before printing panic backtrace
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
        default_hook(panic_info);
    }));
}

fn init_logging(paths: &AppPaths, log_level: &str) -> Result<()> {
    let logs_dir = paths.logs_dir();
    let file_appender = tracing_appender::rolling::never(logs_dir, "minepi.log");

    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(log_level));

    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(file_appender)
        .with_ansi(false)
        .with_target(true);

    tracing_subscriber::registry()
        .with(env_filter)
        .with(file_layer)
        .init();

    info!("MinePi logging initialized. Version: 0.1.0");
    info!("Data directory: {:?}", paths.data_dir);
    info!("Logs directory: {:?}", paths.logs_dir());
    Ok(())
}

fn restore_terminal<B: ratatui::backend::Backend + io::Write>(
    terminal: &mut Terminal<B>,
) -> Result<()> {
    disable_raw_mode().context("Failed to disable terminal raw mode")?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, Show)
        .context("Failed to leave alternate screen")?;
    terminal.show_cursor().context("Failed to restore cursor")?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    setup_panic_hook();

    let paths = AppPaths::new().context("Failed to initialize application paths")?;
    paths
        .ensure_directories()
        .context("Failed to create application directories")?;

    init_logging(&paths, &cli.log_level).context("Failed to initialize file logger")?;

    let ascii_safe = cli.ascii_safe || ui::is_ascii_terminal();

    enable_raw_mode().context("Failed to enable terminal raw mode")?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).context("Failed to enter alternate screen")?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).context("Failed to initialize TUI terminal")?;

    let mut app = App::new(paths, ascii_safe);
    let run_res = app.run(&mut terminal).await;

    // Always restore the terminal even if run returned an error
    let restore_res = restore_terminal(&mut terminal);

    if let Err(e) = run_res {
        eprintln!("Application error: {:#}", e);
    }
    if let Err(e) = restore_res {
        eprintln!("Terminal restore error: {:#}", e);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_paths() {
        let paths = AppPaths::new().expect("Should resolve paths");
        assert!(paths.logs_dir().ends_with("logs"));
        assert!(paths.servers_dir().ends_with("servers"));
        assert!(paths.tools_cache_dir().ends_with("tools"));
    }

    #[test]
    fn test_banners() {
        let banner_utf8 = ui::get_banner(false);
        assert!(!banner_utf8.is_empty());
        let banner_ascii = ui::get_banner(true);
        assert!(!banner_ascii.is_empty());
    }

    #[test]
    fn test_app_state_navigation() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let paths = AppPaths::new().expect("Should resolve paths");
        let mut app = App::new(paths, false);
        assert_eq!(app.screen, app::AppScreen::FirstRunProbe);

        // Populate recommendation report as background probe would
        let hw = crate::hardware::HardwareReport {
            cpu_arch: "aarch64".to_string(),
            cpu_cores: 4,
            total_ram_mb: 3840,
            available_ram_mb: 3200,
            ..Default::default()
        };
        app.recommendation = Some(crate::hardware::recommend_for_hardware(hw));

        // Probe -> Dashboard -> Help -> Esc -> Dashboard
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);

        app.handle_key(KeyCode::Char('?'), KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Help);
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);

        // Start Wizard: Dashboard -> WizardVersion
        app.handle_key(KeyCode::Char('n'), KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardVersion);
        assert_eq!(app.wizard.version_tab, app::VersionTab::Recommended);

        // Switch tabs in WizardVersion and test AllVersions -> WizardLoader -> WizardMods
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.wizard.version_tab, app::VersionTab::AllVersions);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardLoader);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardMods);
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardLoader);
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardVersion);

        // Recommended preset skips WizardLoader and goes directly to WizardMods
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.wizard.version_tab, app::VersionTab::Recommended);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardMods);
        assert!(app.wizard.came_from_preset);

        // Apply SBC Optimization Pack, switch provider, & search input
        app.handle_key(KeyCode::Char('o'), KeyModifiers::NONE);
        assert!(app.wizard.mod_browser.selected_mods.len() >= 4);

        assert_eq!(
            app.wizard.mod_browser.provider,
            crate::providers::ProviderKind::Modrinth
        );
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(
            app.wizard.mod_browser.provider,
            crate::providers::ProviderKind::CurseForge
        );
        app.handle_key(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(
            app.wizard.mod_browser.provider,
            crate::providers::ProviderKind::Modrinth
        );

        app.handle_key(KeyCode::Char('/'), KeyModifiers::NONE);
        assert!(app.wizard.mod_browser.search_active);
        app.handle_key(KeyCode::Char('l'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('i'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('t'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert!(!app.wizard.mod_browser.search_active);
        assert_eq!(app.wizard.mod_browser.search_query, "lit");

        // WizardMods -> WizardReview
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardReview);

        // Navigate review fields & adjust RAM + direct numeric input
        let initial_ram = app.wizard.memory_mb;
        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // Port
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.wizard.editing_field, Some(app::ReviewField::Port));
        for _ in 0..5 {
            app.handle_key(KeyCode::Backspace, KeyModifiers::NONE);
        }
        for ch in "25566".chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.wizard.port, 25566);
        assert_eq!(app.wizard.editing_field, None);

        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // RamMb
        app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        assert_eq!(app.wizard.memory_mb, initial_ram + 256);

        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // MaxPlayers
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.wizard.editing_field, Some(app::ReviewField::MaxPlayers));
        for _ in 0..4 {
            app.handle_key(KeyCode::Backspace, KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Char('3'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('5'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.wizard.max_players, 35);

        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // ViewDistance
        app.handle_key(KeyCode::Right, KeyModifiers::NONE);
        let vd_after_right = app.wizard.view_distance;
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        for _ in 0..3 {
            app.handle_key(KeyCode::Backspace, KeyModifiers::NONE);
        }
        app.handle_key(KeyCode::Char('1'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('2'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.wizard.view_distance, 12);
        assert_ne!(vd_after_right, 0);

        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // SimulationDistance
        app.handle_key(KeyCode::Left, KeyModifiers::NONE);
        assert!(app.wizard.simulation_distance >= 2);

        // Toggle EULA
        app.handle_key(KeyCode::Down, KeyModifiers::NONE); // Eula
        assert!(!app.wizard.eula_accepted);
        app.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert!(app.wizard.eula_accepted);

        // Back navigation with Esc
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::WizardMods);
    }

    #[test]
    fn test_dashboard_server_deletion() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let paths = AppPaths::new().expect("Should resolve paths");
        let mut app = App::new(paths, false);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE); // Dashboard

        let tmp_dir = std::env::temp_dir().join("minepi_test_delete_srv");
        let _ = std::fs::create_dir_all(&tmp_dir);
        app.servers = vec![crate::server::ServerInstance {
            id: "test-del-1".to_string(),
            name: "test-del".to_string(),
            path: tmp_dir.clone(),
            version: "1.21.4".to_string(),
            loader: "Paper".to_string(),
            port: 25565,
            memory_mb: 1024,
            max_players: 20,
            pid: None,
            status: crate::server::ServerStatus::Stopped,
        }];
        app.selected_server = 0;

        app.handle_key(KeyCode::Char('d'), KeyModifiers::NONE);
        assert!(app.confirm_delete);
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        assert!(!app.confirm_delete);
        assert!(app.servers.is_empty());
        assert!(!tmp_dir.exists());
    }

    #[test]
    fn test_import_prism_tui_flow() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let paths = AppPaths::new().expect("Should resolve paths");
        let mut app = App::new(paths, false);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE); // Dashboard
        app.handle_key(KeyCode::Char('i'), KeyModifiers::NONE); // ImportPrism
        assert_eq!(app.screen, app::AppScreen::ImportPrism);
        assert_eq!(app.import.step, app::ImportStep::SelectFile);

        // Simulate PrismAnalyzed transition to Preview
        app.import.mods = vec![crate::importer::ModFilterItem {
            entry: crate::importer::PrismModEntry {
                zip_path: "mods/sodium.jar".into(),
                filename: "sodium.jar".into(),
                sha1: "abc".into(),
                size_bytes: 10,
                meta_client_only: Some("fabric.mod.json".into()),
            },
            included: false,
            client_reason: Some(crate::importer::FilterReason::KnownClientStoplist(
                "sodium".into(),
            )),
        }];
        app.import.step = app::ImportStep::Preview;

        // Toggle mod inclusion manually with Space and toggle EULA with 'e'
        assert_eq!(app.import.included_mods_count(), 0);
        app.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        assert_eq!(app.import.included_mods_count(), 1);
        app.handle_key(KeyCode::Char('e'), KeyModifiers::NONE);
        assert!(app.import.eula_accepted);

        // Esc goes back to SelectFile, Esc again returns to Dashboard
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.import.step, app::ImportStep::SelectFile);
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);
    }

    #[test]
    fn test_server_console_tui_flow() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let tmp = std::env::temp_dir().join("minepi_console_tui_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let paths = AppPaths {
            data_dir: tmp.join("data"),
            cache_dir: tmp.join("cache"),
            config_dir: tmp.join("config"),
        };
        paths.ensure_directories().expect("ensure dirs");

        let mut app = App::new(paths, false);
        assert_eq!(app.screen, app::AppScreen::FirstRunProbe);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);

        let srv_dir = tmp.join("srv1");
        std::fs::create_dir_all(&srv_dir).expect("mkdir srv1");
        app.servers.push(crate::server::ServerInstance {
            id: "srv-1".into(),
            name: "test-srv".into(),
            path: srv_dir.clone(),
            version: "1.21.4".into(),
            loader: "Purpur".into(),
            port: 25565,
            memory_mb: 2048,
            max_players: 20,
            pid: None,
            status: crate::server::ServerStatus::Stopped,
        });

        // Open console with 'c'
        app.handle_key(KeyCode::Char('c'), KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::ServerConsole);

        // Typing 'q' or 'say hi' inside console should go into command_input, NOT quit app
        app.handle_key(KeyCode::Char('s'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('a'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('y'), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char(' '), KeyModifiers::NONE);
        app.handle_key(KeyCode::Char('q'), KeyModifiers::NONE);
        assert!(app.running);
        assert_eq!(app.console.command_input, "say q");

        app.handle_key(KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.console.command_input.is_empty());
        let cin = std::fs::read_to_string(srv_dir.join(".minepi/console.in")).expect("console.in");
        assert_eq!(cin, "say q\n");

        // Esc returns to Dashboard
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_adaptive_banner() {
        assert!(ui::should_show_full_banner(80, 24));
        assert!(!ui::should_show_full_banner(40, 24));
        assert!(!ui::should_show_full_banner(80, 18));
        assert_eq!(ui::check_mark(true, true), "[x]");
        assert_eq!(ui::check_mark(false, true), "[✓]");
    }

    #[test]
    fn test_modules_scaffolding() {
        let paths = AppPaths::new().expect("Should resolve paths");
        let report = crate::hardware::HardwareReport::probe_host(&paths.data_dir);
        assert!(!report.cpu_arch.is_empty());

        let _ = crate::helper::McImageHelper::default();
        let _ = crate::providers::ModSummary {
            id: "lithium".into(),
            slug: "lithium".into(),
            name: "Lithium".into(),
            summary: "Optimization mod".into(),
            downloads: 1000,
            provider: crate::providers::ProviderKind::Modrinth,
            server_side: crate::providers::SideSupport::Required,
            url: "https://modrinth.com/mod/lithium".into(),
        };
        let _ = crate::importer::PrismInstanceInfo::default();
        let _ = crate::server::ServerStatus::Stopped;
        let _ = crate::monitor::HostMetrics::default();
    }

    #[test]
    fn test_zerotier_tui_flow() {
        use crossterm::event::{KeyCode, KeyModifiers};

        let paths = AppPaths::new().expect("Should resolve paths");
        let mut app = App::new(paths, false);
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE); // Dashboard
        assert_eq!(app.screen, app::AppScreen::Dashboard);

        app.handle_key(KeyCode::Char('z'), KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::ZeroTier);

        app.zerotier.status.installed = true;
        app.handle_key(KeyCode::Char('/'), KeyModifiers::NONE);
        assert!(app.zerotier.editing_network_id);
        for ch in "8056C2E21C000001".chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        assert_eq!(app.zerotier.network_id_input, "8056c2e21c000001");
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert!(!app.zerotier.editing_network_id);

        app.handle_key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(app.screen, app::AppScreen::Dashboard);
    }
}
