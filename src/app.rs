use crate::config::{AppConfig, AppPaths};
use crate::hardware::{
    fetch_mojang_release_versions, recommend_for_hardware, HardwareReport, HardwareTier,
    LoaderKind, MinecraftVersionInfo, RecommendationReport,
};
use crate::helper::{check_java_for_version, HelperProgress, McImageHelper};
use crate::importer::{
    extract_prism_to_server, fetch_modrinth_unsupported_hashes, filter_prism_mods,
    inspect_prism_zip, ModFilterItem, PrismArchiveAnalysis,
};
use crate::monitor::{query_server_players, MonitorSnapshot, SystemMonitor};
use crate::providers::curseforge::CurseForgeClient;
use crate::providers::modrinth::ModrinthClient;
use crate::providers::{
    resolve_and_download_mods, target_mods_subdir, ModProvider, ModSummary, ProviderKind,
    SearchQuery, SideSupport,
};
use crate::server::runner::{
    read_server_log_tail, send_console_command, start_server_detached, stop_server_graceful,
};
use crate::server::state::{
    load_state, reconcile_server_states, save_state_atomic, LinuxProcessInspector, ProcessInspector,
};
use crate::server::{tune, ServerInstance, ServerStatus};
use crate::ui::screens;
use crate::zerotier::{
    fetch_zerotier_status, install_zerotier, join_zerotier_network, leave_zerotier_network,
    ZeroTierStatus,
};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{backend::Backend, Terminal};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{error, info};

#[derive(Debug)]
pub enum AppEvent {
    Input(Event),
    Tick,
    HardwareProbed(Box<RecommendationReport>),
    MinecraftVersionsLoaded(Vec<MinecraftVersionInfo>),
    ModsSearchResults {
        provider: ProviderKind,
        items: Vec<ModSummary>,
    },
    SbcPackLoaded(Vec<ModSummary>),
    ModsInstalled {
        count: usize,
        warnings: Vec<String>,
    },
    InstallProgress {
        percent: u16,
        stage: String,
    },
    InstallCompleted {
        server: ServerInstance,
        warnings: Vec<String>,
    },
    InstallFailed(String),
    PrismAnalyzed {
        zip_path: std::path::PathBuf,
        analysis: PrismArchiveAnalysis,
        filtered_mods: Vec<ModFilterItem>,
    },
    MonitorUpdated(MonitorSnapshot),
    ServerStarted {
        server_id: String,
        pid: u32,
    },
    ServerStopped {
        server_id: String,
    },
    ServerActionFailed {
        server_id: String,
        message: String,
    },
    ToastInfo(String),
    ToastError(String),
    ZeroTierUpdated(ZeroTierStatus),
    ZeroTierActionDone {
        ok: bool,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    FirstRunProbe,
    Dashboard,
    WizardVersion,
    WizardLoader,
    WizardMods,
    WizardReview,
    ServerMods,
    ServerConsole,
    ImportPrism,
    ZeroTier,
    About,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionTab {
    Recommended,
    AllVersions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewField {
    ServerName,
    Port,
    RamMb,
    MaxPlayers,
    ViewDistance,
    SimulationDistance,
    Eula,
    CreateButton,
}

impl ReviewField {
    fn next(self) -> Self {
        match self {
            Self::ServerName => Self::Port,
            Self::Port => Self::RamMb,
            Self::RamMb => Self::MaxPlayers,
            Self::MaxPlayers => Self::ViewDistance,
            Self::ViewDistance => Self::SimulationDistance,
            Self::SimulationDistance => Self::Eula,
            Self::Eula => Self::CreateButton,
            Self::CreateButton => Self::ServerName,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::ServerName => Self::CreateButton,
            Self::Port => Self::ServerName,
            Self::RamMb => Self::Port,
            Self::MaxPlayers => Self::RamMb,
            Self::ViewDistance => Self::MaxPlayers,
            Self::SimulationDistance => Self::ViewDistance,
            Self::Eula => Self::SimulationDistance,
            Self::CreateButton => Self::Eula,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModBrowserState {
    pub provider: ProviderKind,
    pub search_results: Vec<ModSummary>,
    pub selected_mods: Vec<ModSummary>,
    pub mod_index: usize,
    pub search_query: String,
    pub search_active: bool,
    pub searching: bool,
}

impl Default for ModBrowserState {
    fn default() -> Self {
        Self {
            provider: ProviderKind::Modrinth,
            search_results: default_curated_mods(),
            selected_mods: Vec::new(),
            mod_index: 0,
            search_query: String::new(),
            search_active: false,
            searching: false,
        }
    }
}

impl ModBrowserState {
    pub fn is_selected(&self, mod_id: &str) -> bool {
        self.selected_mods.iter().any(|m| m.id == mod_id)
    }

    pub fn toggle_current(&mut self) {
        if let Some(item) = self.search_results.get(self.mod_index).cloned() {
            if let Some(pos) = self.selected_mods.iter().position(|m| m.id == item.id) {
                self.selected_mods.remove(pos);
            } else {
                self.selected_mods.push(item);
            }
        }
    }

    pub fn add_all_missing(&mut self, items: Vec<ModSummary>) -> usize {
        let mut added = 0;
        for item in items {
            if !self.is_selected(&item.id) {
                if !self.search_results.iter().any(|r| r.id == item.id) {
                    self.search_results.push(item.clone());
                }
                self.selected_mods.push(item);
                added += 1;
            }
        }
        added
    }
}

fn default_curated_mods() -> Vec<ModSummary> {
    vec![
        ModSummary {
            id: "gvQqBUqZ".to_string(),
            slug: "lithium".to_string(),
            name: "Lithium".to_string(),
            summary: "No-compromise game logic optimization mod for Fabric/NeoForge".to_string(),
            downloads: 20_000_000,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Required,
            url: "https://modrinth.com/mod/lithium".to_string(),
        },
        ModSummary {
            id: "uXXizFIs".to_string(),
            slug: "ferrite-core".to_string(),
            name: "FerriteCore".to_string(),
            summary: "Reduces Minecraft server RAM usage by 30-45% (essential for SBCs)"
                .to_string(),
            downloads: 18_000_000,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Required,
            url: "https://modrinth.com/mod/ferrite-core".to_string(),
        },
        ModSummary {
            id: "fQEb0iXm".to_string(),
            slug: "krypton".to_string(),
            name: "Krypton".to_string(),
            summary: "Optimizes the Minecraft networking stack using Velocity natives".to_string(),
            downloads: 6_000_000,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Required,
            url: "https://modrinth.com/mod/krypton".to_string(),
        },
        ModSummary {
            id: "nmDcB62a".to_string(),
            slug: "modernfix".to_string(),
            name: "ModernFix".to_string(),
            summary: "All-in-one mod improving startup speed and lowering peak memory usage"
                .to_string(),
            downloads: 14_000_000,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Optional,
            url: "https://modrinth.com/mod/modernfix".to_string(),
        },
        ModSummary {
            id: "l6YH9Als".to_string(),
            slug: "spark".to_string(),
            name: "spark".to_string(),
            summary: "Performance profiler for CPU, TPS, and memory diagnostics".to_string(),
            downloads: 12_000_000,
            provider: ProviderKind::Modrinth,
            server_side: SideSupport::Required,
            url: "https://modrinth.com/mod/spark".to_string(),
        },
    ]
}

#[derive(Debug, Clone)]
pub struct WizardState {
    pub version_tab: VersionTab,
    pub preset_index: usize,
    pub version_index: usize,
    pub selected_mc_version: String,
    pub selected_loader: LoaderKind,
    pub loader_index: usize,
    pub available_loaders: Vec<LoaderKind>,
    pub mod_browser: ModBrowserState,
    pub server_name: String,
    pub port: u16,
    pub memory_mb: u32,
    pub max_players: u32,
    pub view_distance: u8,
    pub simulation_distance: u8,
    pub eula_accepted: bool,
    pub review_field: ReviewField,
    pub editing_field: Option<ReviewField>,
    pub edit_buffer: String,
    pub came_from_preset: bool,
    pub installing: bool,
    pub install_progress: u16,
    pub install_stage: String,
}

impl Default for WizardState {
    fn default() -> Self {
        Self {
            version_tab: VersionTab::Recommended,
            preset_index: 0,
            version_index: 0,
            selected_mc_version: "1.21.4".to_string(),
            selected_loader: LoaderKind::Purpur,
            loader_index: 0,
            available_loaders: vec![
                LoaderKind::Paper,
                LoaderKind::Purpur,
                LoaderKind::Fabric,
                LoaderKind::Quilt,
                LoaderKind::NeoForge,
                LoaderKind::Forge,
                LoaderKind::Vanilla,
            ],
            mod_browser: ModBrowserState::default(),
            server_name: "minepi-server".to_string(),
            port: 25565,
            memory_mb: 2048,
            max_players: 20,
            view_distance: 7,
            simulation_distance: 5,
            eula_accepted: false,
            review_field: ReviewField::ServerName,
            editing_field: None,
            edit_buffer: String::new(),
            came_from_preset: false,
            installing: false,
            install_progress: 0,
            install_stage: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStep {
    SelectFile,
    Preview,
    Installing,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: std::path::PathBuf,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct ImportState {
    pub step: ImportStep,
    pub current_dir: std::path::PathBuf,
    pub dir_entries: Vec<FileEntry>,
    pub file_index: usize,
    pub path_input: String,
    pub editing_path: bool,
    pub analyzing: bool,
    pub zip_path: Option<std::path::PathBuf>,
    pub server_name: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub extra_dirs: Vec<String>,
    pub mods: Vec<ModFilterItem>,
    pub mod_index: usize,
    pub eula_accepted: bool,
    pub install_progress: u16,
    pub install_stage: String,
}

impl Default for ImportState {
    fn default() -> Self {
        let start_dir = dirs::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let mut state = Self {
            step: ImportStep::SelectFile,
            current_dir: start_dir.clone(),
            dir_entries: Vec::new(),
            file_index: 0,
            path_input: start_dir.to_string_lossy().to_string(),
            editing_path: false,
            analyzing: false,
            zip_path: None,
            server_name: String::new(),
            mc_version: String::new(),
            loader: LoaderKind::Fabric,
            extra_dirs: Vec::new(),
            mods: Vec::new(),
            mod_index: 0,
            eula_accepted: false,
            install_progress: 0,
            install_stage: String::new(),
        };
        state.refresh_dir();
        state
    }
}

impl ImportState {
    pub fn refresh_dir(&mut self) {
        let mut entries = Vec::new();
        if let Some(parent) = self.current_dir.parent() {
            entries.push(FileEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }

        if let Ok(read_dir) = std::fs::read_dir(&self.current_dir) {
            let mut dirs_list = Vec::new();
            let mut zips_list = Vec::new();

            for item in read_dir.flatten() {
                let path = item.path();
                let name = item.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    dirs_list.push(FileEntry {
                        name,
                        path,
                        is_dir: true,
                    });
                } else if name.to_lowercase().ends_with(".zip") {
                    zips_list.push(FileEntry {
                        name,
                        path,
                        is_dir: false,
                    });
                }
            }

            dirs_list.sort_by_key(|a| a.name.to_lowercase());
            zips_list.sort_by_key(|a| a.name.to_lowercase());
            entries.extend(dirs_list);
            entries.extend(zips_list);
        }

        self.dir_entries = entries;
        self.file_index = 0;
    }

    pub fn included_mods_count(&self) -> usize {
        self.mods.iter().filter(|m| m.included).count()
    }

    pub fn excluded_mods_count(&self) -> usize {
        self.mods.iter().filter(|m| !m.included).count()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ZeroTierState {
    pub status: ZeroTierStatus,
    pub loading: bool,
    pub busy: bool,
    pub selected_network: usize,
    pub editing_network_id: bool,
    pub network_id_input: String,
}

#[derive(Debug, Clone, Default)]
pub struct ConsoleState {
    pub log_lines: Vec<String>,
    pub command_input: String,
    pub scroll_from_bottom: usize,
}

#[derive(Debug, Clone)]
pub struct ToastNotification {
    pub message: String,
    pub is_error: bool,
    pub ticks_remaining: u8,
}

pub struct App {
    pub running: bool,
    pub ascii_safe: bool,
    pub paths: AppPaths,
    pub config: AppConfig,
    pub screen: AppScreen,
    pub previous_screen: AppScreen,
    pub recommendation: Option<RecommendationReport>,
    pub cached_mojang_versions: Option<Vec<MinecraftVersionInfo>>,
    pub servers: Vec<ServerInstance>,
    pub selected_server: usize,
    pub confirm_delete: bool,
    pub monitor: MonitorSnapshot,
    pub console: ConsoleState,
    pub wizard: WizardState,
    pub server_mods_browser: ModBrowserState,
    pub import: ImportState,
    pub zerotier: ZeroTierState,
    pub toast: Option<ToastNotification>,
    pub tick_count: u64,
    event_tx: Option<mpsc::UnboundedSender<AppEvent>>,
    system_monitor: Option<std::sync::Arc<std::sync::Mutex<SystemMonitor>>>,
}

impl App {
    pub fn new(paths: AppPaths, ascii_safe: bool) -> Self {
        let config = AppConfig::load_or_default(&paths);
        let mut servers = load_state(&paths.state_file()).unwrap_or_default();
        if !servers.is_empty() {
            reconcile_server_states(&mut servers, &LinuxProcessInspector);
            let _ = save_state_atomic(&paths.state_file(), &servers);
        }
        let initial_screen = if servers.is_empty() {
            AppScreen::FirstRunProbe
        } else {
            AppScreen::Dashboard
        };

        Self {
            running: true,
            ascii_safe,
            paths,
            config,
            screen: initial_screen,
            previous_screen: AppScreen::Dashboard,
            recommendation: None,
            cached_mojang_versions: None,
            servers,
            selected_server: 0,
            confirm_delete: false,
            monitor: MonitorSnapshot::default(),
            console: ConsoleState::default(),
            wizard: WizardState::default(),
            server_mods_browser: ModBrowserState::default(),
            import: ImportState::default(),
            zerotier: ZeroTierState::default(),
            toast: None,
            tick_count: 0,
            event_tx: None,
            system_monitor: Some(Arc::new(std::sync::Mutex::new(SystemMonitor::new()))),
        }
    }

    pub fn persist_state(&self) {
        if let Err(e) = save_state_atomic(&self.paths.state_file(), &self.servers) {
            error!("Failed to persist state.json: {}", e);
        }
    }

    pub fn show_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastNotification {
            message: message.into(),
            is_error,
            ticks_remaining: 5,
        });
    }

    fn active_mod_browser_mut(&mut self) -> &mut ModBrowserState {
        if self.screen == AppScreen::ServerMods {
            &mut self.server_mods_browser
        } else {
            &mut self.wizard.mod_browser
        }
    }

    pub fn active_mod_browser(&self) -> &ModBrowserState {
        if self.screen == AppScreen::ServerMods {
            &self.server_mods_browser
        } else {
            &self.wizard.mod_browser
        }
    }

    pub async fn run<B: Backend>(&mut self, terminal: &mut Terminal<B>) -> Result<()> {
        let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
        self.event_tx = Some(tx.clone());

        let shutdown_flag = Arc::new(AtomicBool::new(false));

        // 1. Dedicated non-blocking terminal input reader
        let input_tx = tx.clone();
        let input_shutdown = Arc::clone(&shutdown_flag);
        tokio::task::spawn_blocking(move || {
            while !input_shutdown.load(Ordering::Relaxed) {
                match event::poll(Duration::from_millis(100)) {
                    Ok(true) => match event::read() {
                        Ok(ev) => {
                            if input_tx.send(AppEvent::Input(ev)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            error!("Terminal input read error: {}", e);
                            let _ = input_tx
                                .send(AppEvent::ToastError(format!("Input read error: {}", e)));
                        }
                    },
                    Ok(false) => {}
                    Err(e) => {
                        error!("Terminal poll error: {}", e);
                        break;
                    }
                }
            }
        });

        // 2. 1-second background ticker
        let tick_tx = tx.clone();
        let tick_shutdown = Arc::clone(&shutdown_flag);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            while !tick_shutdown.load(Ordering::Relaxed) {
                interval.tick().await;
                if tick_tx.send(AppEvent::Tick).is_err() {
                    break;
                }
            }
        });

        // 3. Initial background hardware probe
        self.spawn_hardware_probe();
        self.spawn_zerotier_refresh();

        // 3b. Fetch full list of Minecraft release versions from Mojang in background
        if let Some(tx_versions) = self.event_tx.clone() {
            tokio::spawn(async move {
                let client = reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(10))
                    .build();
                if let Ok(client) = client {
                    if let Ok(versions) = fetch_mojang_release_versions(&client).await {
                        let _ = tx_versions.send(AppEvent::MinecraftVersionsLoaded(versions));
                    }
                }
            });
        }

        terminal.draw(|f| screens::render(self, f))?;

        while self.running {
            if let Some(ev) = rx.recv().await {
                match ev {
                    AppEvent::Input(Event::Key(key)) => {
                        if key.kind == KeyEventKind::Press {
                            self.handle_key(key.code, key.modifiers);
                        }
                    }
                    AppEvent::Input(Event::Resize(_, _)) => {}
                    AppEvent::Input(_) => {}
                    AppEvent::Tick => {
                        self.tick_count = self.tick_count.wrapping_add(1);
                        if let Some(toast) = &mut self.toast {
                            if toast.ticks_remaining > 0 {
                                toast.ticks_remaining -= 1;
                            }
                            if toast.ticks_remaining == 0 {
                                self.toast = None;
                            }
                        }
                        if self.tick_count % 2 == 0 {
                            self.spawn_monitor_sample();
                        }
                        if self.screen == AppScreen::ServerConsole {
                            self.refresh_console_logs();
                        }
                    }
                    AppEvent::HardwareProbed(mut report) => {
                        info!("Hardware probe completed: tier={:?}", report.tier);
                        if let Some(versions) = &self.cached_mojang_versions {
                            report.all_versions = versions.clone();
                        }
                        self.recommendation = Some(*report);
                    }
                    AppEvent::MinecraftVersionsLoaded(versions) => {
                        info!(
                            "Loaded {} Minecraft release versions from Mojang",
                            versions.len()
                        );
                        if let Some(rec) = &mut self.recommendation {
                            rec.all_versions = versions.clone();
                        }
                        self.cached_mojang_versions = Some(versions);
                    }
                    AppEvent::ModsSearchResults { provider, items } => {
                        let count = items.len();
                        let browser = self.active_mod_browser_mut();
                        browser.searching = false;
                        browser.search_results = items;
                        browser.mod_index = 0;
                        self.show_toast(
                            format!("{}: found {} results.", provider.as_str(), count),
                            false,
                        );
                    }
                    AppEvent::SbcPackLoaded(items) => {
                        let browser = self.active_mod_browser_mut();
                        browser.searching = false;
                        let added = browser.add_all_missing(items);
                        self.show_toast(
                            format!("SBC Performance Pack: added {} mods.", added),
                            false,
                        );
                    }
                    AppEvent::ModsInstalled { count, warnings } => {
                        self.server_mods_browser.searching = false;
                        self.server_mods_browser.selected_mods.clear();
                        let msg = if warnings.is_empty() {
                            format!("Installed {} mods/plugins.", count)
                        } else {
                            format!("Installed {} files. Warning: {}", count, warnings[0])
                        };
                        self.show_toast(msg, !warnings.is_empty() && count == 0);
                    }
                    AppEvent::InstallProgress { percent, stage } => {
                        self.wizard.install_progress = percent;
                        self.wizard.install_stage = stage.clone();
                        self.import.install_progress = percent;
                        self.import.install_stage = stage;
                    }
                    AppEvent::InstallCompleted { server, warnings } => {
                        let name = server.name.clone();
                        self.servers.push(server);
                        self.selected_server = self.servers.len().saturating_sub(1);
                        self.wizard.installing = false;
                        self.import.step = ImportStep::SelectFile;
                        self.screen = AppScreen::Dashboard;
                        self.persist_state();
                        if let Some(first_warn) = warnings.first() {
                            self.show_toast(
                                format!("Server '{}' created (warning: {})", name, first_warn),
                                false,
                            );
                        } else {
                            self.show_toast(
                                format!("Server '{}' created and configured!", name),
                                false,
                            );
                        }
                    }
                    AppEvent::MonitorUpdated(snap) => {
                        // Reconcile if a tracked running server's PID exited externally
                        let mut changed = false;
                        for srv in &mut self.servers {
                            if srv.status == ServerStatus::Running
                                && !snap.servers.contains_key(&srv.id)
                            {
                                if let Some(pid) = srv.pid {
                                    if !LinuxProcessInspector.is_pid_alive(pid) {
                                        srv.status = ServerStatus::Stopped;
                                        srv.pid = None;
                                        changed = true;
                                    }
                                }
                            }
                        }
                        if changed {
                            self.persist_state();
                        }
                        self.monitor = snap;
                    }
                    AppEvent::ServerStarted { server_id, pid } => {
                        if let Some(srv) = self.servers.iter_mut().find(|s| s.id == server_id) {
                            srv.pid = Some(pid);
                            srv.status = ServerStatus::Running;
                            let name = srv.name.clone();
                            self.persist_state();
                            self.show_toast(
                                format!("Server '{}' started (PID {}).", name, pid),
                                false,
                            );
                        }
                    }
                    AppEvent::ServerStopped { server_id } => {
                        if let Some(srv) = self.servers.iter_mut().find(|s| s.id == server_id) {
                            srv.pid = None;
                            srv.status = ServerStatus::Stopped;
                            let name = srv.name.clone();
                            self.persist_state();
                            self.show_toast(format!("Server '{}' stopped.", name), false);
                        }
                    }
                    AppEvent::ServerActionFailed { server_id, message } => {
                        if let Some(srv) = self.servers.iter_mut().find(|s| s.id == server_id) {
                            if srv.status == ServerStatus::Starting {
                                srv.status = ServerStatus::Stopped;
                                srv.pid = None;
                            } else if srv.status == ServerStatus::Stopping {
                                srv.status = ServerStatus::Running;
                            }
                            self.persist_state();
                        }
                        self.show_toast(message, true);
                    }
                    AppEvent::InstallFailed(msg) => {
                        self.wizard.installing = false;
                        if self.import.step == ImportStep::Installing {
                            self.import.step = ImportStep::Preview;
                        }
                        self.show_toast(msg, true);
                    }
                    AppEvent::PrismAnalyzed {
                        zip_path,
                        analysis,
                        filtered_mods,
                    } => {
                        self.import.analyzing = false;
                        self.import.zip_path = Some(zip_path);
                        self.import.server_name = sanitize_server_name(&analysis.instance_name);
                        self.import.mc_version = analysis.mc_version;
                        self.import.loader = analysis.loader;
                        self.import.extra_dirs = analysis.extra_dirs_found;
                        self.import.mods = filtered_mods;
                        self.import.mod_index = 0;
                        self.import.step = ImportStep::Preview;
                    }
                    AppEvent::ToastInfo(msg) => {
                        self.show_toast(msg, false);
                    }
                    AppEvent::ToastError(msg) => {
                        self.active_mod_browser_mut().searching = false;
                        self.import.analyzing = false;
                        self.show_toast(msg, true);
                    }
                    AppEvent::ZeroTierUpdated(st) => {
                        self.zerotier.loading = false;
                        self.zerotier.status = st;
                        if self.zerotier.selected_network >= self.zerotier.status.networks.len() {
                            self.zerotier.selected_network =
                                self.zerotier.status.networks.len().saturating_sub(1);
                        }
                    }
                    AppEvent::ZeroTierActionDone { ok, message } => {
                        self.zerotier.busy = false;
                        self.show_toast(message, !ok);
                        self.spawn_zerotier_refresh();
                    }
                }

                if self.running {
                    terminal.draw(|f| screens::render(self, f))?;
                }
            } else {
                break;
            }
        }

        shutdown_flag.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn spawn_hardware_probe(&mut self) {
        if let Some(tx) = &self.event_tx {
            let tx = tx.clone();
            let data_dir = self.paths.data_dir.clone();
            tokio::task::spawn_blocking(move || {
                let hw = HardwareReport::probe_host(&data_dir);
                let rec = recommend_for_hardware(hw);
                let _ = tx.send(AppEvent::HardwareProbed(Box::new(rec)));
            });
        }
    }

    fn init_wizard(&mut self) {
        let mut wizard = WizardState::default();
        if let Some(rec) = &self.recommendation {
            if let Some(first) = rec.recommended_presets.first() {
                wizard.selected_mc_version = first.mc_version.clone();
                wizard.selected_loader = first.loader;
                wizard.memory_mb = first.recommended_xmx_mb;
                wizard.view_distance = first.view_distance;
                wizard.simulation_distance = first.simulation_distance;
                wizard.server_name = format!(
                    "minepi-{}-{}",
                    first.loader.as_str().to_lowercase(),
                    first.mc_version
                );
            }
        }
        self.wizard = wizard;
    }

    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            self.running = false;
            return;
        }

        if self.screen == AppScreen::WizardReview && self.wizard.installing {
            return;
        }
        if self.screen == AppScreen::ImportPrism
            && (self.import.step == ImportStep::Installing || self.import.analyzing)
        {
            return;
        }

        if self.screen == AppScreen::ImportPrism && self.import.editing_path {
            self.handle_import_path_input(code);
            return;
        }
        if self.screen == AppScreen::ServerConsole {
            self.handle_console_keys(code);
            return;
        }

        if matches!(self.screen, AppScreen::WizardMods | AppScreen::ServerMods)
            && self.active_mod_browser().search_active
        {
            self.handle_mod_search_input(code);
            return;
        }

        if self.screen == AppScreen::Dashboard && self.confirm_delete {
            match code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.confirm_delete = false;
                    self.delete_selected_server();
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.confirm_delete = false;
                    self.show_toast("Deletion cancelled.", false);
                }
                _ => {}
            }
            return;
        }

        if self.screen == AppScreen::WizardReview && self.wizard.editing_field.is_some() {
            self.handle_review_edit_input(code);
            return;
        }

        if self.screen == AppScreen::ZeroTier && self.zerotier.editing_network_id {
            self.handle_zerotier_input(code);
            return;
        }

        match (self.screen, code) {
            (AppScreen::About, KeyCode::Esc) | (AppScreen::Help, KeyCode::Esc) => {
                self.screen = self.previous_screen;
                return;
            }
            (AppScreen::About, KeyCode::Char('a')) | (AppScreen::Help, KeyCode::Char('?')) => {
                self.screen = self.previous_screen;
                return;
            }
            (_, KeyCode::Char('q')) => {
                self.running = false;
                return;
            }
            (_, KeyCode::Char('?')) => {
                self.previous_screen = self.screen;
                self.screen = AppScreen::Help;
                return;
            }
            (_, KeyCode::Char('a')) => {
                self.previous_screen = self.screen;
                self.screen = AppScreen::About;
                return;
            }
            _ => {}
        }

        match self.screen {
            AppScreen::FirstRunProbe => self.handle_probe_keys(code),
            AppScreen::Dashboard => self.handle_dashboard_keys(code),
            AppScreen::WizardVersion => self.handle_wizard_version_keys(code),
            AppScreen::WizardLoader => self.handle_wizard_loader_keys(code),
            AppScreen::WizardMods | AppScreen::ServerMods => self.handle_mod_browser_keys(code),
            AppScreen::WizardReview => self.handle_wizard_review_keys(code),
            AppScreen::ImportPrism => self.handle_import_prism_keys(code),
            AppScreen::ZeroTier => self.handle_zerotier_keys(code),
            AppScreen::ServerConsole | AppScreen::About | AppScreen::Help => {}
        }
    }

    fn handle_probe_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter | KeyCode::Esc => {
                self.screen = AppScreen::Dashboard;
            }
            KeyCode::Char('c') => {
                self.init_wizard();
                self.screen = AppScreen::WizardVersion;
            }
            KeyCode::Char('r') => {
                self.recommendation = None;
                self.spawn_hardware_probe();
            }
            _ => {}
        }
    }

    fn handle_dashboard_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                if !self.servers.is_empty() && self.selected_server > 0 {
                    self.selected_server -= 1;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.selected_server + 1 < self.servers.len() {
                    self.selected_server += 1;
                }
            }
            KeyCode::Char('n') => {
                self.init_wizard();
                self.screen = AppScreen::WizardVersion;
            }
            KeyCode::Char('c') | KeyCode::Enter => {
                if self.servers.get(self.selected_server).is_some() {
                    self.console = ConsoleState::default();
                    self.refresh_console_logs();
                    self.screen = AppScreen::ServerConsole;
                } else {
                    self.show_toast("No server selected to open console.", true);
                }
            }
            KeyCode::Char('m') | KeyCode::Char('e') => {
                if self.servers.get(self.selected_server).is_some() {
                    self.server_mods_browser = ModBrowserState::default();
                    self.screen = AppScreen::ServerMods;
                } else {
                    self.show_toast("No server selected to manage mods.", true);
                }
            }
            KeyCode::Char('p') => {
                self.screen = AppScreen::FirstRunProbe;
            }
            KeyCode::Char('i') => {
                self.import = ImportState::default();
                self.screen = AppScreen::ImportPrism;
            }
            KeyCode::Char('s') => {
                if let Some(srv) = self.servers.get_mut(self.selected_server) {
                    match srv.status {
                        ServerStatus::Stopped => {
                            srv.status = ServerStatus::Starting;
                            let srv_clone = srv.clone();
                            self.persist_state();
                            self.spawn_server_start(srv_clone);
                        }
                        ServerStatus::Running => {
                            srv.status = ServerStatus::Stopping;
                            let srv_clone = srv.clone();
                            self.persist_state();
                            self.spawn_server_stop(srv_clone);
                        }
                        ServerStatus::Starting | ServerStatus::Stopping => {
                            self.show_toast("Start/stop operation already in progress...", false);
                        }
                    }
                } else {
                    self.show_toast("No servers yet. Press [n] to create one.", false);
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(srv) = self.servers.get(self.selected_server) {
                    if matches!(srv.status, ServerStatus::Running | ServerStatus::Starting) {
                        self.show_toast("Stop the server [s] before deleting it.", true);
                    } else {
                        self.confirm_delete = true;
                    }
                } else {
                    self.show_toast("No servers to delete.", false);
                }
            }
            KeyCode::Char('z') => {
                self.screen = AppScreen::ZeroTier;
                self.spawn_zerotier_refresh();
            }
            _ => {}
        }
    }

    fn delete_selected_server(&mut self) {
        let Some(srv) = self.servers.get(self.selected_server).cloned() else {
            return;
        };
        if matches!(srv.status, ServerStatus::Running | ServerStatus::Starting) {
            self.show_toast("Stop the server [s] before deleting it.", true);
            return;
        }
        if srv.path.exists() {
            if let Err(e) = std::fs::remove_dir_all(&srv.path) {
                self.show_toast(
                    format!("Failed to delete server files '{}': {}", srv.name, e),
                    true,
                );
                return;
            }
        }
        self.servers.remove(self.selected_server);
        if self.servers.is_empty() {
            self.selected_server = 0;
        } else if self.selected_server >= self.servers.len() {
            self.selected_server = self.servers.len() - 1;
        }
        self.persist_state();
        self.show_toast(format!("Server '{}' deleted.", srv.name), false);
    }

    fn handle_wizard_version_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.screen = AppScreen::Dashboard;
            }
            KeyCode::Tab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l') => {
                self.wizard.version_tab = match self.wizard.version_tab {
                    VersionTab::Recommended => VersionTab::AllVersions,
                    VersionTab::AllVersions => VersionTab::Recommended,
                };
            }
            KeyCode::Up | KeyCode::Char('k') => match self.wizard.version_tab {
                VersionTab::Recommended => {
                    if self.wizard.preset_index > 0 {
                        self.wizard.preset_index -= 1;
                    }
                }
                VersionTab::AllVersions => {
                    if self.wizard.version_index > 0 {
                        self.wizard.version_index -= 1;
                    }
                }
            },
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(rec) = &self.recommendation {
                    match self.wizard.version_tab {
                        VersionTab::Recommended => {
                            if self.wizard.preset_index + 1 < rec.recommended_presets.len() {
                                self.wizard.preset_index += 1;
                            }
                        }
                        VersionTab::AllVersions => {
                            if self.wizard.version_index + 1 < rec.all_versions.len() {
                                self.wizard.version_index += 1;
                            }
                        }
                    }
                }
            }
            KeyCode::Enter => {
                let mut next_screen = AppScreen::WizardLoader;
                if let Some(rec) = &self.recommendation {
                    self.wizard.max_players = tune::default_max_players(rec.tier);
                    match self.wizard.version_tab {
                        VersionTab::Recommended => {
                            if let Some(preset) =
                                rec.recommended_presets.get(self.wizard.preset_index)
                            {
                                self.wizard.selected_mc_version = preset.mc_version.clone();
                                self.wizard.selected_loader = preset.loader;
                                self.wizard.memory_mb = preset.recommended_xmx_mb;
                                self.wizard.view_distance = preset.view_distance;
                                self.wizard.simulation_distance = preset.simulation_distance;
                                self.wizard.server_name = format!(
                                    "minepi-{}-{}",
                                    preset.loader.as_str().to_lowercase(),
                                    preset.mc_version
                                );
                                self.wizard.came_from_preset = true;
                                next_screen = AppScreen::WizardMods;
                                self.wizard.available_loaders = vec![
                                    LoaderKind::Paper,
                                    LoaderKind::Purpur,
                                    LoaderKind::Fabric,
                                    LoaderKind::Quilt,
                                    LoaderKind::NeoForge,
                                    LoaderKind::Forge,
                                    LoaderKind::Vanilla,
                                ];
                                self.wizard.loader_index = self
                                    .wizard
                                    .available_loaders
                                    .iter()
                                    .position(|&l| l == preset.loader)
                                    .unwrap_or(0);

                                // Pre-select preset optimization mods if present
                                let preselect: Vec<ModSummary> = self
                                    .wizard
                                    .mod_browser
                                    .search_results
                                    .iter()
                                    .filter(|m| {
                                        preset
                                            .optimization_mods
                                            .iter()
                                            .any(|om| om.eq_ignore_ascii_case(&m.name))
                                    })
                                    .cloned()
                                    .collect();
                                self.wizard.mod_browser.selected_mods = preselect;
                            }
                        }
                        VersionTab::AllVersions => {
                            self.wizard.came_from_preset = false;
                            if let Some(ver) = rec.all_versions.get(self.wizard.version_index) {
                                self.wizard.selected_mc_version = ver.version.clone();
                                self.wizard.available_loaders = ver.supported_loaders.clone();
                                self.wizard.loader_index = 0;
                                if let Some(&first_loader) = self.wizard.available_loaders.first() {
                                    self.wizard.selected_loader = first_loader;
                                }
                            }
                        }
                    }
                }
                self.screen = next_screen;
            }
            _ => {}
        }
    }

    fn handle_wizard_loader_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.screen = AppScreen::WizardVersion;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.wizard.loader_index > 0 {
                    self.wizard.loader_index -= 1;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.wizard.loader_index + 1 < self.wizard.available_loaders.len() {
                    self.wizard.loader_index += 1;
                }
            }
            KeyCode::Enter => {
                if let Some(&loader) = self.wizard.available_loaders.get(self.wizard.loader_index) {
                    self.wizard.selected_loader = loader;
                    self.wizard.server_name = format!(
                        "minepi-{}-{}",
                        loader.as_str().to_lowercase(),
                        self.wizard.selected_mc_version
                    );
                }
                self.screen = AppScreen::WizardMods;
            }
            _ => {}
        }
    }

    fn current_mod_context(&self) -> (String, LoaderKind) {
        if self.screen == AppScreen::ServerMods {
            if let Some(srv) = self.servers.get(self.selected_server) {
                let loader = parse_loader_kind(&srv.loader);
                return (srv.version.clone(), loader);
            }
        }
        (
            self.wizard.selected_mc_version.clone(),
            self.wizard.selected_loader,
        )
    }

    fn handle_mod_search_input(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.active_mod_browser_mut().search_active = false;
            }
            KeyCode::Enter => {
                self.active_mod_browser_mut().search_active = false;
                self.spawn_mod_search();
            }
            KeyCode::Backspace => {
                self.active_mod_browser_mut().search_query.pop();
            }
            KeyCode::Char(c) => {
                self.active_mod_browser_mut().search_query.push(c);
            }
            _ => {}
        }
    }

    fn handle_mod_browser_keys(&mut self, code: KeyCode) {
        let is_server_mods = self.screen == AppScreen::ServerMods;

        match code {
            KeyCode::Esc => {
                self.screen = if is_server_mods {
                    AppScreen::Dashboard
                } else if self.wizard.came_from_preset {
                    AppScreen::WizardVersion
                } else {
                    AppScreen::WizardLoader
                };
            }
            KeyCode::Tab => {
                let new_provider = match self.active_mod_browser().provider {
                    ProviderKind::Modrinth => ProviderKind::CurseForge,
                    ProviderKind::CurseForge => ProviderKind::Modrinth,
                };
                self.active_mod_browser_mut().provider = new_provider;

                if new_provider == ProviderKind::CurseForge
                    && self.config.resolve_curseforge_api_key().is_none()
                {
                    self.show_toast(
                        "CURSEFORGE_API_KEY is not set — switch to Modrinth [Tab] or configure a key.",
                        true,
                    );
                }
            }
            KeyCode::Char('/') => {
                self.active_mod_browser_mut().search_active = true;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let browser = self.active_mod_browser_mut();
                if browser.mod_index > 0 {
                    browser.mod_index -= 1;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let browser = self.active_mod_browser_mut();
                if browser.mod_index + 1 < browser.search_results.len() {
                    browser.mod_index += 1;
                }
            }
            KeyCode::Char(' ') => {
                self.active_mod_browser_mut().toggle_current();
            }
            KeyCode::Char('o') => {
                self.spawn_sbc_pack_fetch();
            }
            KeyCode::Enter => {
                if is_server_mods {
                    self.spawn_server_mods_download();
                } else {
                    self.screen = AppScreen::WizardReview;
                }
            }
            _ => {}
        }
    }

    fn spawn_mod_search(&mut self) {
        let (mc_version, loader) = self.current_mod_context();
        let cf_key = self.config.resolve_curseforge_api_key();
        let (query_text, provider) = {
            let browser = self.active_mod_browser();
            (browser.search_query.clone(), browser.provider)
        };

        if provider == ProviderKind::CurseForge && cf_key.is_none() {
            self.show_toast(
                "CURSEFORGE_API_KEY is not set. Search unavailable; use Modrinth.",
                true,
            );
            return;
        }

        self.active_mod_browser_mut().searching = true;
        if let Some(tx) = self.event_tx.clone() {
            tokio::spawn(async move {
                let client = reqwest::Client::new();
                let q = SearchQuery {
                    query: query_text,
                    mc_version,
                    loader,
                    limit: 20,
                    offset: 0,
                };
                let res = match provider {
                    ProviderKind::Modrinth => ModrinthClient::new(client).search(&q).await,
                    ProviderKind::CurseForge => {
                        CurseForgeClient::new(client, cf_key).search(&q).await
                    }
                };
                match res {
                    Ok(items) => {
                        let _ = tx.send(AppEvent::ModsSearchResults { provider, items });
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ToastError(format!("Search error: {}", e)));
                    }
                }
            });
        }
    }

    fn spawn_sbc_pack_fetch(&mut self) {
        let (mc_version, loader) = self.current_mod_context();
        if let Some(tx) = self.event_tx.clone() {
            self.active_mod_browser_mut().searching = true;
            tokio::spawn(async move {
                let client = reqwest::Client::new();
                let mr = ModrinthClient::new(client);
                match mr.fetch_sbc_performance_pack(&mc_version, loader).await {
                    Ok(items) if !items.is_empty() => {
                        let _ = tx.send(AppEvent::SbcPackLoaded(items));
                    }
                    Ok(_) => {
                        let _ = tx.send(AppEvent::SbcPackLoaded(default_curated_mods()));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ToastError(format!(
                            "Failed to fetch SBC pack from Modrinth: {}",
                            e
                        )));
                    }
                }
            });
        } else {
            // Offline/unit-test fallback
            let defaults = default_curated_mods();
            let added = self.active_mod_browser_mut().add_all_missing(defaults);
            self.show_toast(format!("SBC Performance Pack: +{} mods.", added), false);
        }
    }

    fn spawn_server_mods_download(&mut self) {
        let Some(srv) = self.servers.get(self.selected_server).cloned() else {
            return;
        };
        let selected = self.server_mods_browser.selected_mods.clone();
        if selected.is_empty() {
            self.show_toast("Select mods/plugins with [Space] before installing.", true);
            return;
        }
        let loader = parse_loader_kind(&srv.loader);
        let dest_dir = srv.path.join(target_mods_subdir(loader));
        let cf_key = self.config.resolve_curseforge_api_key();

        self.server_mods_browser.searching = true;
        if let Some(tx) = &self.event_tx {
            let tx = tx.clone();
            tokio::spawn(async move {
                let client = reqwest::Client::new();
                let mut total_count = 0;
                let mut all_warnings = Vec::new();

                let mr_mods: Vec<ModSummary> = selected
                    .iter()
                    .filter(|m| m.provider == ProviderKind::Modrinth)
                    .cloned()
                    .collect();
                if !mr_mods.is_empty() {
                    let mr = ModrinthClient::new(client.clone());
                    match resolve_and_download_mods(&mr, &mr_mods, &srv.version, loader, &dest_dir)
                        .await
                    {
                        Ok(res) => {
                            total_count += res.downloaded_files.len();
                            all_warnings.extend(res.warnings);
                        }
                        Err(e) => all_warnings.push(format!("Modrinth: {}", e)),
                    }
                }

                let cf_mods: Vec<ModSummary> = selected
                    .iter()
                    .filter(|m| m.provider == ProviderKind::CurseForge)
                    .cloned()
                    .collect();
                if !cf_mods.is_empty() {
                    let cf = CurseForgeClient::new(client, cf_key);
                    match resolve_and_download_mods(&cf, &cf_mods, &srv.version, loader, &dest_dir)
                        .await
                    {
                        Ok(res) => {
                            total_count += res.downloaded_files.len();
                            all_warnings.extend(res.warnings);
                        }
                        Err(e) => all_warnings.push(format!("CurseForge: {}", e)),
                    }
                }

                let _ = tx.send(AppEvent::ModsInstalled {
                    count: total_count,
                    warnings: all_warnings,
                });
            });
        }
    }

    fn handle_review_edit_input(&mut self, code: KeyCode) {
        let Some(field) = self.wizard.editing_field else {
            return;
        };

        match code {
            KeyCode::Esc => {
                self.wizard.editing_field = None;
                self.wizard.edit_buffer.clear();
            }
            KeyCode::Enter => {
                let raw = self.wizard.edit_buffer.trim().to_string();
                match field {
                    ReviewField::ServerName => {
                        self.wizard.server_name = if raw.is_empty() {
                            "minepi-server".to_string()
                        } else {
                            raw
                        };
                    }
                    ReviewField::Port => {
                        if let Ok(val) = raw.parse::<u16>() {
                            self.wizard.port = val.clamp(1024, 65535);
                        } else {
                            self.show_toast("Invalid port (enter 1024–65535).", true);
                        }
                    }
                    ReviewField::RamMb => {
                        if let Ok(val) = raw.parse::<u32>() {
                            self.wizard.memory_mb = val.clamp(256, 65536);
                        } else {
                            self.show_toast("Invalid RAM in MB (enter 256–65536).", true);
                        }
                    }
                    ReviewField::MaxPlayers => {
                        if let Ok(val) = raw.parse::<u32>() {
                            self.wizard.max_players = val.clamp(1, 1000);
                        } else {
                            self.show_toast("Invalid max players (enter 1–1000).", true);
                        }
                    }
                    ReviewField::ViewDistance => {
                        if let Ok(val) = raw.parse::<u8>() {
                            self.wizard.view_distance = val.clamp(2, 32);
                        } else {
                            self.show_toast("Invalid view-distance (enter 2–32).", true);
                        }
                    }
                    ReviewField::SimulationDistance => {
                        if let Ok(val) = raw.parse::<u8>() {
                            self.wizard.simulation_distance = val.clamp(2, 32);
                        } else {
                            self.show_toast("Invalid simulation-distance (enter 2–32).", true);
                        }
                    }
                    _ => {}
                }
                self.wizard.editing_field = None;
                self.wizard.edit_buffer.clear();
            }
            KeyCode::Backspace => {
                self.wizard.edit_buffer.pop();
            }
            KeyCode::Char(c) => match field {
                ReviewField::ServerName
                    if (c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                        && self.wizard.edit_buffer.len() < 32 =>
                {
                    self.wizard.edit_buffer.push(c);
                }
                ReviewField::Port
                | ReviewField::RamMb
                | ReviewField::MaxPlayers
                | ReviewField::ViewDistance
                | ReviewField::SimulationDistance
                    if c.is_ascii_digit() && self.wizard.edit_buffer.len() < 6 =>
                {
                    self.wizard.edit_buffer.push(c);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_wizard_review_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.screen = AppScreen::WizardMods;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.wizard.review_field = self.wizard.review_field.prev();
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                self.wizard.review_field = self.wizard.review_field.next();
            }
            KeyCode::Left | KeyCode::Char('h') => match self.wizard.review_field {
                ReviewField::Port => {
                    self.wizard.port = self.wizard.port.saturating_sub(1).max(1024);
                }
                ReviewField::RamMb => {
                    self.wizard.memory_mb = self.wizard.memory_mb.saturating_sub(256).max(256);
                }
                ReviewField::MaxPlayers => {
                    self.wizard.max_players = self.wizard.max_players.saturating_sub(1).max(1);
                }
                ReviewField::ViewDistance => {
                    self.wizard.view_distance = self.wizard.view_distance.saturating_sub(1).max(2);
                }
                ReviewField::SimulationDistance => {
                    self.wizard.simulation_distance =
                        self.wizard.simulation_distance.saturating_sub(1).max(2);
                }
                _ => {}
            },
            KeyCode::Right | KeyCode::Char('l') => match self.wizard.review_field {
                ReviewField::Port => {
                    self.wizard.port = self.wizard.port.saturating_add(1);
                }
                ReviewField::RamMb => {
                    self.wizard.memory_mb = self.wizard.memory_mb.saturating_add(256).min(65536);
                }
                ReviewField::MaxPlayers => {
                    self.wizard.max_players = self.wizard.max_players.saturating_add(1).min(1000);
                }
                ReviewField::ViewDistance => {
                    self.wizard.view_distance = self.wizard.view_distance.saturating_add(1).min(32);
                }
                ReviewField::SimulationDistance => {
                    self.wizard.simulation_distance =
                        self.wizard.simulation_distance.saturating_add(1).min(32);
                }
                _ => {}
            },
            KeyCode::Char(' ') => {
                if self.wizard.review_field == ReviewField::Eula {
                    self.wizard.eula_accepted = !self.wizard.eula_accepted;
                }
            }
            KeyCode::Enter => match self.wizard.review_field {
                ReviewField::ServerName => {
                    self.wizard.editing_field = Some(ReviewField::ServerName);
                    self.wizard.edit_buffer = self.wizard.server_name.clone();
                }
                ReviewField::Port => {
                    self.wizard.editing_field = Some(ReviewField::Port);
                    self.wizard.edit_buffer = self.wizard.port.to_string();
                }
                ReviewField::RamMb => {
                    self.wizard.editing_field = Some(ReviewField::RamMb);
                    self.wizard.edit_buffer = self.wizard.memory_mb.to_string();
                }
                ReviewField::MaxPlayers => {
                    self.wizard.editing_field = Some(ReviewField::MaxPlayers);
                    self.wizard.edit_buffer = self.wizard.max_players.to_string();
                }
                ReviewField::ViewDistance => {
                    self.wizard.editing_field = Some(ReviewField::ViewDistance);
                    self.wizard.edit_buffer = self.wizard.view_distance.to_string();
                }
                ReviewField::SimulationDistance => {
                    self.wizard.editing_field = Some(ReviewField::SimulationDistance);
                    self.wizard.edit_buffer = self.wizard.simulation_distance.to_string();
                }
                ReviewField::Eula => {
                    self.wizard.eula_accepted = !self.wizard.eula_accepted;
                }
                ReviewField::CreateButton => {
                    if !self.wizard.eula_accepted {
                        self.show_toast(
                            "You must accept the Minecraft EULA before creating!",
                            true,
                        );
                    } else {
                        self.start_wizard_install();
                    }
                }
            },
            _ => {}
        }
    }

    fn start_wizard_install(&mut self) {
        let Some(rec) = &self.recommendation else {
            self.show_toast("Waiting for hardware probe to finish.", true);
            return;
        };

        let java_bin = match check_java_for_version(
            &rec.hardware.java_installations,
            &self.wizard.selected_mc_version,
        ) {
            Ok(java) => java.path.clone(),
            Err(missing) => {
                self.show_toast(missing.install_hint, true);
                return;
            }
        };

        self.wizard.installing = true;
        self.wizard.install_progress = 5;
        self.wizard.install_stage = "Preparing server directory...".to_string();

        let server_dir = self.paths.servers_dir().join(&self.wizard.server_name);
        let tools_cache_dir = self.paths.tools_cache_dir();
        let mc_version = self.wizard.selected_mc_version.clone();
        let loader = self.wizard.selected_loader;
        let server_name = self.wizard.server_name.clone();
        let port = self.wizard.port;
        let memory_mb = self.wizard.memory_mb;
        let max_players = self.wizard.max_players;
        let view_distance = self.wizard.view_distance;
        let simulation_distance = self.wizard.simulation_distance;
        let eula_accepted = self.wizard.eula_accepted;
        let selected_mods = self.wizard.mod_browser.selected_mods.clone();
        let cf_key = self.config.resolve_curseforge_api_key();
        let tier: HardwareTier = rec.tier;
        let hardware = rec.hardware.clone();
        let server_id = format!("srv-{}", self.servers.len() + 1);

        if let Some(tx) = &self.event_tx {
            let tx = tx.clone();
            tokio::spawn(async move {
                let helper = McImageHelper::new(tools_cache_dir);
                let client = reqwest::Client::new();

                let (helper_tx, mut helper_rx) = mpsc::unbounded_channel::<HelperProgress>();
                let fwd_tx = tx.clone();
                let fwd_task = tokio::spawn(async move {
                    while let Some(prog) = helper_rx.recv().await {
                        match prog {
                            HelperProgress::CheckingCache => {
                                let _ = fwd_tx.send(AppEvent::InstallProgress {
                                    percent: 10,
                                    stage: "Checking mc-image-helper cache...".to_string(),
                                });
                            }
                            HelperProgress::DownloadingRelease { percent, message } => {
                                let _ = fwd_tx.send(AppEvent::InstallProgress {
                                    percent,
                                    stage: message,
                                });
                            }
                            HelperProgress::Extracting => {
                                let _ = fwd_tx.send(AppEvent::InstallProgress {
                                    percent: 35,
                                    stage: "Extracting mc-image-helper...".to_string(),
                                });
                            }
                            HelperProgress::RunningCommand { line } => {
                                let _ = fwd_tx.send(AppEvent::InstallProgress {
                                    percent: 55,
                                    stage: line,
                                });
                            }
                        }
                    }
                });

                let helper_bin = match helper.ensure_installed(&client, Some(&helper_tx)).await {
                    Ok(bin) => bin,
                    Err(e) => {
                        drop(helper_tx);
                        let _ = fwd_task.await;
                        let _ = tx.send(AppEvent::InstallFailed(format!(
                            "Failed to download mc-image-helper: {}",
                            e
                        )));
                        return;
                    }
                };

                let _ = tx.send(AppEvent::InstallProgress {
                    percent: 45,
                    stage: format!("Downloading {} {} core...", loader.as_str(), mc_version),
                });

                let install_res = match helper
                    .install_server(
                        &helper_bin,
                        loader,
                        &mc_version,
                        &server_dir,
                        Some(&helper_tx),
                    )
                    .await
                {
                    Ok(res) => res,
                    Err(e) => {
                        drop(helper_tx);
                        let _ = fwd_task.await;
                        let _ = tx.send(AppEvent::InstallFailed(format!(
                            "Server core installation error: {}",
                            e
                        )));
                        return;
                    }
                };

                drop(helper_tx);
                let _ = fwd_task.await;

                let _ = tx.send(AppEvent::InstallProgress {
                    percent: 75,
                    stage: "Generating SBC-tuned configs and JVM flags...".to_string(),
                });

                let tune_params = tune::ServerTuneParams {
                    name: server_name.clone(),
                    port,
                    memory_mb,
                    max_players,
                    view_distance,
                    simulation_distance,
                    tier,
                    loader,
                    eula_accepted,
                    java_bin,
                    server_entrypoint: install_res.server_entrypoint,
                    hardware,
                };

                if let Err(e) = tune::apply_server_configs(&server_dir, &tune_params) {
                    let _ = tx.send(AppEvent::InstallFailed(format!(
                        "Failed to write server configs: {}",
                        e
                    )));
                    return;
                }

                let mut warnings = Vec::new();
                if !selected_mods.is_empty() {
                    let _ = tx.send(AppEvent::InstallProgress {
                        percent: 88,
                        stage: format!(
                            "Downloading {} selected mods/plugins and dependencies...",
                            selected_mods.len()
                        ),
                    });
                    let mods_dir = server_dir.join(target_mods_subdir(loader));

                    let mr_mods: Vec<ModSummary> = selected_mods
                        .iter()
                        .filter(|m| m.provider == ProviderKind::Modrinth)
                        .cloned()
                        .collect();
                    if !mr_mods.is_empty() {
                        let mr = ModrinthClient::new(client.clone());
                        match resolve_and_download_mods(
                            &mr,
                            &mr_mods,
                            &mc_version,
                            loader,
                            &mods_dir,
                        )
                        .await
                        {
                            Ok(res) => warnings.extend(res.warnings),
                            Err(e) => warnings.push(format!("Modrinth: {}", e)),
                        }
                    }

                    let cf_mods: Vec<ModSummary> = selected_mods
                        .iter()
                        .filter(|m| m.provider == ProviderKind::CurseForge)
                        .cloned()
                        .collect();
                    if !cf_mods.is_empty() {
                        let cf = CurseForgeClient::new(client, cf_key);
                        match resolve_and_download_mods(
                            &cf,
                            &cf_mods,
                            &mc_version,
                            loader,
                            &mods_dir,
                        )
                        .await
                        {
                            Ok(res) => warnings.extend(res.warnings),
                            Err(e) => warnings.push(format!("CurseForge: {}", e)),
                        }
                    }
                }

                let _ = tx.send(AppEvent::InstallProgress {
                    percent: 100,
                    stage: "Done!".to_string(),
                });

                let server = ServerInstance {
                    id: server_id,
                    name: server_name,
                    path: server_dir,
                    version: mc_version,
                    loader: loader.as_str().to_string(),
                    port,
                    memory_mb,
                    max_players,
                    pid: None,
                    status: ServerStatus::Stopped,
                };

                let _ = tx.send(AppEvent::InstallCompleted { server, warnings });
            });
        }
    }

    fn handle_import_path_input(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.import.editing_path = false;
            }
            KeyCode::Enter => {
                self.import.editing_path = false;
                let path = std::path::PathBuf::from(self.import.path_input.trim());
                if path.is_dir() {
                    self.import.current_dir = path;
                    self.import.refresh_dir();
                } else if path.is_file() {
                    self.spawn_prism_analyze(path);
                } else {
                    self.show_toast("Specified path does not exist.", true);
                }
            }
            KeyCode::Backspace => {
                self.import.path_input.pop();
            }
            KeyCode::Char(c) => {
                self.import.path_input.push(c);
            }
            _ => {}
        }
    }

    fn handle_import_prism_keys(&mut self, code: KeyCode) {
        match self.import.step {
            ImportStep::SelectFile => match code {
                KeyCode::Esc => {
                    self.screen = AppScreen::Dashboard;
                }
                KeyCode::Char('/') => {
                    self.import.editing_path = true;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.import.file_index > 0 {
                        self.import.file_index -= 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.import.file_index + 1 < self.import.dir_entries.len() {
                        self.import.file_index += 1;
                    }
                }
                KeyCode::Enter => {
                    if let Some(entry) =
                        self.import.dir_entries.get(self.import.file_index).cloned()
                    {
                        if entry.is_dir {
                            self.import.current_dir = entry.path.clone();
                            self.import.path_input = entry.path.to_string_lossy().to_string();
                            self.import.refresh_dir();
                        } else {
                            self.spawn_prism_analyze(entry.path);
                        }
                    }
                }
                _ => {}
            },
            ImportStep::Preview => match code {
                KeyCode::Esc => {
                    self.import.step = ImportStep::SelectFile;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.import.mod_index > 0 {
                        self.import.mod_index -= 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.import.mod_index + 1 < self.import.mods.len() {
                        self.import.mod_index += 1;
                    }
                }
                KeyCode::Char(' ') => {
                    if let Some(m) = self.import.mods.get_mut(self.import.mod_index) {
                        m.included = !m.included;
                    }
                }
                KeyCode::Char('e') => {
                    self.import.eula_accepted = !self.import.eula_accepted;
                }
                KeyCode::Enter => {
                    if !self.import.eula_accepted {
                        self.show_toast(
                            "Press [e] to accept the Minecraft EULA before importing!",
                            true,
                        );
                    } else {
                        self.spawn_prism_install();
                    }
                }
                _ => {}
            },
            ImportStep::Installing => {}
        }
    }

    fn spawn_prism_analyze(&mut self, zip_path: std::path::PathBuf) {
        self.import.analyzing = true;
        if let Some(tx) = self.event_tx.clone() {
            tokio::spawn(async move {
                let zp = zip_path.clone();
                let analysis_res =
                    tokio::task::spawn_blocking(move || inspect_prism_zip(&zp)).await;
                let analysis = match analysis_res {
                    Ok(Ok(a)) => a,
                    Ok(Err(e)) => {
                        let _ = tx.send(AppEvent::ToastError(format!(
                            "Failed to read Prism archive: {}",
                            e
                        )));
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ToastError(format!("Task error: {}", e)));
                        return;
                    }
                };

                let hashes: Vec<String> = analysis.mods.iter().map(|m| m.sha1.clone()).collect();
                let client = reqwest::Client::new();
                let unsupported = fetch_modrinth_unsupported_hashes(&client, &hashes).await;
                let filtered = filter_prism_mods(analysis.mods.clone(), &unsupported);

                let _ = tx.send(AppEvent::PrismAnalyzed {
                    zip_path,
                    analysis,
                    filtered_mods: filtered,
                });
            });
        }
    }

    fn spawn_prism_install(&mut self) {
        let Some(rec) = &self.recommendation else {
            self.show_toast("Waiting for hardware probe to finish.", true);
            return;
        };
        let Some(zip_path) = self.import.zip_path.clone() else {
            self.show_toast("No archive selected.", true);
            return;
        };

        let java_bin =
            match check_java_for_version(&rec.hardware.java_installations, &self.import.mc_version)
            {
                Ok(java) => java.path.clone(),
                Err(missing) => {
                    self.show_toast(missing.install_hint, true);
                    return;
                }
            };

        self.import.step = ImportStep::Installing;
        self.import.install_progress = 5;
        self.import.install_stage = "Extracting Prism Launcher archive...".to_string();

        let server_name = self.import.server_name.clone();
        let server_dir = self.paths.servers_dir().join(&server_name);
        let tools_cache_dir = self.paths.tools_cache_dir();
        let mc_version = self.import.mc_version.clone();
        let loader = self.import.loader;
        let eula_accepted = self.import.eula_accepted;
        let tier = rec.tier;
        let hardware = rec.hardware.clone();
        let memory_mb = crate::hardware::calculate_recommended_xmx_mb(hardware.total_ram_mb, tier);
        let (view_distance, simulation_distance) = match tier {
            HardwareTier::Tier1Low => (5, 4),
            HardwareTier::Tier2Mid => (7, 5),
            HardwareTier::Tier3High => (10, 6),
        };
        let selected_zip_paths: std::collections::HashSet<String> = self
            .import
            .mods
            .iter()
            .filter(|m| m.included)
            .map(|m| m.entry.zip_path.clone())
            .collect();
        let server_id = format!("srv-{}", self.servers.len() + 1);

        if let Some(tx) = self.event_tx.clone() {
            tokio::spawn(async move {
                let s_dir = server_dir.clone();
                let extract_res = tokio::task::spawn_blocking(move || {
                    extract_prism_to_server(&zip_path, &s_dir, &selected_zip_paths)
                })
                .await;

                match extract_res {
                    Ok(Ok(extracted_count)) => {
                        let _ = tx.send(AppEvent::InstallProgress {
                            percent: 35,
                            stage: format!(
                                "Extracted {} server mods. Installing {} {}...",
                                extracted_count,
                                loader.as_str(),
                                mc_version
                            ),
                        });
                    }
                    Ok(Err(e)) => {
                        let _ = tx.send(AppEvent::InstallFailed(format!(
                            "Failed to extract Prism archive: {}",
                            e
                        )));
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::InstallFailed(format!("Task error: {}", e)));
                        return;
                    }
                }

                let helper = McImageHelper::new(tools_cache_dir);
                let client = reqwest::Client::new();
                let helper_bin = match helper.ensure_installed(&client, None).await {
                    Ok(bin) => bin,
                    Err(e) => {
                        let _ = tx.send(AppEvent::InstallFailed(format!(
                            "Failed to download mc-image-helper: {}",
                            e
                        )));
                        return;
                    }
                };

                let _ = tx.send(AppEvent::InstallProgress {
                    percent: 60,
                    stage: format!("Installing loader {} {}...", loader.as_str(), mc_version),
                });

                let install_res = match helper
                    .install_server(&helper_bin, loader, &mc_version, &server_dir, None)
                    .await
                {
                    Ok(res) => res,
                    Err(e) => {
                        let _ = tx.send(AppEvent::InstallFailed(format!(
                            "Loader installation error: {}",
                            e
                        )));
                        return;
                    }
                };

                let _ = tx.send(AppEvent::InstallProgress {
                    percent: 85,
                    stage: "Applying SBC optimizations and generating start.sh...".to_string(),
                });

                let tune_params = tune::ServerTuneParams {
                    name: server_name.clone(),
                    port: 25565,
                    memory_mb,
                    max_players: tune::default_max_players(tier),
                    view_distance,
                    simulation_distance,
                    tier,
                    loader,
                    eula_accepted,
                    java_bin,
                    server_entrypoint: install_res.server_entrypoint,
                    hardware,
                };

                if let Err(e) = tune::apply_server_configs(&server_dir, &tune_params) {
                    let _ = tx.send(AppEvent::InstallFailed(format!(
                        "Failed to write server configs: {}",
                        e
                    )));
                    return;
                }

                let server = ServerInstance {
                    id: server_id,
                    name: server_name,
                    path: server_dir,
                    version: mc_version,
                    loader: loader.as_str().to_string(),
                    port: 25565,
                    memory_mb,
                    max_players: tune::default_max_players(tier),
                    pid: None,
                    status: ServerStatus::Stopped,
                };

                let _ = tx.send(AppEvent::InstallCompleted {
                    server,
                    warnings: vec![],
                });
            });
        }
    }

    fn spawn_monitor_sample(&mut self) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        let Some(mon_arc) = self.system_monitor.clone() else {
            return;
        };
        let servers = self.servers.clone();
        tokio::spawn(async move {
            let servers_for_ping = servers.clone();
            let snap_opt = tokio::task::spawn_blocking(move || {
                mon_arc.lock().ok().map(|mut mon| mon.sample(&servers))
            })
            .await
            .ok()
            .flatten();

            if let Some(mut snap) = snap_opt {
                for srv in servers_for_ping
                    .iter()
                    .filter(|s| s.status == ServerStatus::Running)
                {
                    if let Some((online, max)) = query_server_players(srv.port).await {
                        if let Some(metrics) = snap.servers.get_mut(&srv.id) {
                            metrics.players_online = Some(online);
                            metrics.players_max = Some(max);
                        }
                    }
                }
                let _ = tx.send(AppEvent::MonitorUpdated(snap));
            }
        });
    }

    fn spawn_server_start(&mut self, server: ServerInstance) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        let server_id = server.id.clone();
        tokio::spawn(async move {
            match start_server_detached(&server).await {
                Ok(pid) => {
                    let _ = tx.send(AppEvent::ServerStarted { server_id, pid });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ServerActionFailed {
                        server_id,
                        message: format!("Failed to start '{}': {}", server.name, e),
                    });
                }
            }
        });
    }

    fn spawn_server_stop(&mut self, server: ServerInstance) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        let server_id = server.id.clone();
        tokio::spawn(async move {
            match stop_server_graceful(&server).await {
                Ok(()) => {
                    let _ = tx.send(AppEvent::ServerStopped { server_id });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ServerActionFailed {
                        server_id,
                        message: format!("Failed to stop '{}': {}", server.name, e),
                    });
                }
            }
        });
    }

    pub fn refresh_console_logs(&mut self) {
        if let Some(srv) = self.servers.get(self.selected_server) {
            self.console.log_lines = read_server_log_tail(&srv.path, 200);
        }
    }

    fn handle_console_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.screen = AppScreen::Dashboard;
            }
            KeyCode::Up | KeyCode::PageUp => {
                self.console.scroll_from_bottom = self.console.scroll_from_bottom.saturating_add(5);
            }
            KeyCode::Down | KeyCode::PageDown => {
                self.console.scroll_from_bottom = self.console.scroll_from_bottom.saturating_sub(5);
            }
            KeyCode::Backspace => {
                self.console.command_input.pop();
            }
            KeyCode::Enter => {
                let cmd = self.console.command_input.trim().to_string();
                self.console.command_input.clear();
                if !cmd.is_empty() {
                    if let Some(srv) = self.servers.get(self.selected_server) {
                        if let Err(e) = send_console_command(&srv.path, &cmd) {
                            self.show_toast(format!("Failed to send command: {}", e), true);
                        } else {
                            self.console.scroll_from_bottom = 0;
                            self.refresh_console_logs();
                        }
                    }
                }
            }
            KeyCode::Char(c) => {
                self.console.command_input.push(c);
            }
            _ => {}
        }
    }

    fn handle_zerotier_input(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.zerotier.editing_network_id = false;
            }
            KeyCode::Enter => {
                self.zerotier.editing_network_id = false;
                let nwid = self.zerotier.network_id_input.trim().to_string();
                if !nwid.is_empty() {
                    self.spawn_zerotier_join(nwid);
                }
            }
            KeyCode::Backspace => {
                self.zerotier.network_id_input.pop();
            }
            KeyCode::Char(c)
                if c.is_ascii_hexdigit() && self.zerotier.network_id_input.len() < 16 =>
            {
                self.zerotier.network_id_input.push(c.to_ascii_lowercase());
            }
            _ => {}
        }
    }

    fn handle_zerotier_keys(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.screen = AppScreen::Dashboard;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.zerotier.selected_network > 0 {
                    self.zerotier.selected_network -= 1;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.zerotier.selected_network + 1 < self.zerotier.status.networks.len() {
                    self.zerotier.selected_network += 1;
                }
            }
            KeyCode::Char('/') | KeyCode::Char('n') | KeyCode::Enter => {
                if !self.zerotier.status.installed {
                    self.show_toast("ZeroTier is not installed. Press [i] to install.", true);
                } else {
                    self.zerotier.editing_network_id = true;
                    self.zerotier.network_id_input.clear();
                }
            }
            KeyCode::Char('l') | KeyCode::Delete => {
                if let Some(net) = self
                    .zerotier
                    .status
                    .networks
                    .get(self.zerotier.selected_network)
                {
                    let nwid = net.id.clone();
                    self.spawn_zerotier_leave(nwid);
                } else {
                    self.show_toast("No ZeroTier network selected.", false);
                }
            }
            KeyCode::Char('i') => {
                if self.zerotier.status.installed {
                    self.show_toast("ZeroTier is already installed.", false);
                } else {
                    self.spawn_zerotier_install();
                }
            }
            KeyCode::Char('r') => {
                self.spawn_zerotier_refresh();
            }
            _ => {}
        }
    }

    pub fn spawn_zerotier_refresh(&mut self) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        self.zerotier.loading = true;
        tokio::spawn(async move {
            let status = fetch_zerotier_status().await;
            let _ = tx.send(AppEvent::ZeroTierUpdated(status));
        });
    }

    fn spawn_zerotier_join(&mut self, network_id: String) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        self.zerotier.busy = true;
        tokio::spawn(async move {
            match join_zerotier_network(&network_id).await {
                Ok(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: true, message });
                }
                Err(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: false, message });
                }
            }
        });
    }

    fn spawn_zerotier_leave(&mut self, network_id: String) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        self.zerotier.busy = true;
        tokio::spawn(async move {
            match leave_zerotier_network(&network_id).await {
                Ok(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: true, message });
                }
                Err(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: false, message });
                }
            }
        });
    }

    fn spawn_zerotier_install(&mut self) {
        let Some(tx) = self.event_tx.clone() else {
            return;
        };
        self.zerotier.busy = true;
        self.show_toast("Installing ZeroTier...", false);
        tokio::spawn(async move {
            match install_zerotier().await {
                Ok(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: true, message });
                }
                Err(message) => {
                    let _ = tx.send(AppEvent::ZeroTierActionDone { ok: false, message });
                }
            }
        });
    }
}

fn sanitize_server_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "prism-server".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

fn parse_loader_kind(name: &str) -> LoaderKind {
    match name.to_lowercase().as_str() {
        "paper" => LoaderKind::Paper,
        "purpur" => LoaderKind::Purpur,
        "fabric" => LoaderKind::Fabric,
        "quilt" => LoaderKind::Quilt,
        "neoforge" => LoaderKind::NeoForge,
        "forge" => LoaderKind::Forge,
        _ => LoaderKind::Vanilla,
    }
}
