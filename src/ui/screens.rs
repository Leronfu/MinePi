use crate::app::{App, AppScreen, ImportStep, ReviewField, VersionTab};
use crate::hardware::LoaderKind;
use crate::providers::ProviderKind;
use crate::server::ServerStatus;
use crate::ui::{bullet, check_mark, get_banner, should_show_full_banner, spinner_frame};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Borders, Clear, Gauge, List, ListItem, ListState, Paragraph, Tabs, Wrap,
    },
    Frame,
};

pub fn render(app: &App, f: &mut Frame) {
    let size = f.area();
    let full_banner = should_show_full_banner(size.width, size.height);
    let header_height = if full_banner { 8 } else { 3 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height),
            Constraint::Min(10),
            Constraint::Length(3),
        ])
        .split(size);

    render_header(app, f, chunks[0], full_banner);

    match app.screen {
        AppScreen::FirstRunProbe => render_first_run_probe(app, f, chunks[1]),
        AppScreen::Dashboard => render_dashboard(app, f, chunks[1]),
        AppScreen::WizardVersion => render_wizard_version(app, f, chunks[1]),
        AppScreen::WizardLoader => render_wizard_loader(app, f, chunks[1]),
        AppScreen::WizardMods => render_mod_browser(app, f, chunks[1], false),
        AppScreen::ServerMods => render_mod_browser(app, f, chunks[1], true),
        AppScreen::WizardReview => render_wizard_review(app, f, chunks[1]),
        AppScreen::ServerConsole => render_server_console(app, f, chunks[1]),
        AppScreen::ImportPrism => render_import_prism(app, f, chunks[1]),
        AppScreen::ZeroTier => render_zerotier(app, f, chunks[1]),
        AppScreen::About => render_about(app, f, chunks[1]),
        AppScreen::Help => render_help(app, f, chunks[1]),
    }

    render_footer(app, f, chunks[2]);

    if app.screen == AppScreen::Dashboard && app.confirm_delete {
        render_delete_confirm_modal(app, f, size);
    }

    if let Some(toast) = &app.toast {
        render_toast(f, size, &toast.message, toast.is_error);
    }
}

fn render_header(app: &App, f: &mut Frame, area: Rect, full_banner: bool) {
    let header_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Green));

    if full_banner {
        let banner_text = get_banner(app.ascii_safe);
        let header = Paragraph::new(banner_text)
            .block(header_block)
            .alignment(Alignment::Center)
            .style(
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            );
        f.render_widget(header, area);
    } else {
        let header = Paragraph::new(Line::from(vec![
            Span::styled(
                " MinePi v0.1.0 ",
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" — "),
            Span::styled(
                "SBC Minecraft Server Manager",
                Style::default().fg(Color::Green),
            ),
        ]))
        .block(header_block)
        .alignment(Alignment::Center);
        f.render_widget(header, area);
    }
}

fn render_first_run_probe(app: &App, f: &mut Frame, area: Rect) {
    let block = Block::default()
        .title(" [ Host Hardware Analysis ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));

    let Some(rec) = &app.recommendation else {
        let spin = spinner_frame(app.ascii_safe, app.tick_count);
        let loading = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                format!(
                    " {} Scanning CPU, RAM, storage, and installed Java runtimes...",
                    spin
                ),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
        ])
        .block(block)
        .alignment(Alignment::Center);
        f.render_widget(loading, area);
        return;
    };

    let hw = &rec.hardware;
    let b = bullet(app.ascii_safe);
    let board_str = hw
        .board_model
        .as_deref()
        .unwrap_or("Standard Linux / WSL Host");

    let storage_str = match &hw.storage {
        Some(s) => format!(
            "{:.1} GB free of {:.1} GB ({})",
            s.available_gb,
            s.total_gb,
            s.storage_type.label()
        ),
        None => "Unknown".to_string(),
    };

    let java_str = if hw.java_installations.is_empty() {
        "Not found (OpenJDK 17/21 required)".to_string()
    } else {
        hw.java_installations
            .iter()
            .map(|j| {
                format!(
                    "Java {} ({})",
                    j.major_version,
                    j.vendor.as_deref().unwrap_or("JVM")
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled("Board / Host:  ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                board_str,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Architecture:  ", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(
                "{} ({} cores, {})",
                hw.cpu_arch, hw.cpu_cores, hw.cpu_brand
            )),
        ]),
        Line::from(vec![
            Span::styled("Memory (RAM):  ", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(
                "{} MB total / {} MB available (Swap: {} MB)",
                hw.total_ram_mb, hw.available_ram_mb, hw.total_swap_mb
            )),
        ]),
        Line::from(vec![
            Span::styled("SBC Profile:   ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                &rec.tier_label,
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Storage:       ", Style::default().fg(Color::DarkGray)),
            Span::raw(storage_str),
        ]),
        Line::from(vec![
            Span::styled("Java (JVM):    ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                java_str,
                if hw.java_installations.is_empty() {
                    Style::default().fg(Color::Red)
                } else {
                    Style::default().fg(Color::Cyan)
                },
            ),
        ]),
    ];

    if !rec.warnings.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Warnings:",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
        for w in &rec.warnings {
            lines.push(Line::from(Span::styled(
                format!(" {} {}", b, w),
                Style::default().fg(Color::Yellow),
            )));
        }
    }

    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            " [Enter] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" Go to Dashboard   "),
        Span::styled(
            " [c] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" Create Server Now"),
    ]));

    let paragraph = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    f.render_widget(paragraph, area);
}

fn render_dashboard(app: &App, f: &mut Frame, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);

    // Left: Server list
    let list_block = Block::default()
        .title(" [ Minecraft Servers ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Green));

    if app.servers.is_empty() {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "No servers created yet.",
                Style::default().fg(Color::Yellow),
            )),
            Line::from(""),
            Line::from("Press [n] to launch the server creation wizard"),
            Line::from("or [i] to import a Prism Launcher modpack (.zip)."),
        ])
        .block(list_block)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
        f.render_widget(empty, chunks[0]);
    } else {
        let items: Vec<ListItem> = app
            .servers
            .iter()
            .map(|srv| {
                let (status_str, color) = match srv.status {
                    ServerStatus::Running => ("RUNNING", Color::Green),
                    ServerStatus::Stopped => ("STOPPED", Color::DarkGray),
                    ServerStatus::Starting => ("STARTING", Color::Yellow),
                    ServerStatus::Stopping => ("STOPPING", Color::Yellow),
                };
                let metrics_suffix = if let Some(m) = app.monitor.servers.get(&srv.id) {
                    format!(
                        " | {} MB ({:.0}%) CPU {:.1}%",
                        m.rss_mb, m.ram_percent_of_xmx, m.cpu_percent
                    )
                } else {
                    String::new()
                };
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("[{}] ", status_str),
                        Style::default().fg(color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(&srv.name, Style::default().fg(Color::White)),
                    Span::styled(
                        format!(" ({} {}, {} MB)", srv.loader, srv.version, srv.memory_mb),
                        Style::default().fg(Color::Gray),
                    ),
                    Span::styled(metrics_suffix, Style::default().fg(Color::Cyan)),
                ]))
            })
            .collect();

        let list = List::new(items)
            .block(list_block)
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");

        let mut state = ListState::default();
        state.select(Some(app.selected_server));
        f.render_stateful_widget(list, chunks[0], &mut state);
    }

    // Right: Details + Host stats
    let right_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(6), Constraint::Length(7)])
        .split(chunks[1]);

    let detail_block = Block::default()
        .title(" [ Server Details ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));

    let detail_lines = if let Some(srv) = app.servers.get(app.selected_server) {
        let players_line = if srv.status == ServerStatus::Running {
            if let Some(m) = app.monitor.servers.get(&srv.id) {
                match (m.players_online, m.players_max) {
                    (Some(online), Some(max)) => format!("Players:  {} / {}", online, max),
                    _ => format!("Players:  0 / {}", srv.max_players),
                }
            } else {
                format!("Players:  0 / {}", srv.max_players)
            }
        } else {
            format!("Players:  0 / {} (offline)", srv.max_players)
        };
        let mut lines = vec![
            Line::from(format!("Name:     {}", srv.name)),
            Line::from(format!("Version:  {} ({})", srv.version, srv.loader)),
            Line::from(format!("Port:     {}", srv.port)),
            Line::from(format!("RAM -Xmx: {} MB", srv.memory_mb)),
            Line::from(Span::styled(
                players_line,
                Style::default().fg(Color::Green),
            )),
            Line::from(format!(
                "PID:      {}",
                srv.pid
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "-".to_string())
            )),
        ];
        if let Some(m) = app.monitor.servers.get(&srv.id) {
            lines.push(Line::from(Span::styled(
                format!(
                    "Usage:    {} MB ({:.1}% -Xmx) | CPU {:.1}%",
                    m.rss_mb, m.ram_percent_of_xmx, m.cpu_percent
                ),
                Style::default().fg(Color::Cyan),
            )));
        }
        if let Some(zt_ip) = app.zerotier.status.primary_ipv4() {
            lines.push(Line::from(Span::styled(
                format!("ZeroTier: {}:{}", zt_ip, srv.port),
                Style::default().fg(Color::Green),
            )));
        }
        lines.push(Line::from(format!(
            "Path:     {}",
            srv.path.to_string_lossy()
        )));
        lines
    } else {
        vec![
            Line::from(Span::styled(
                "Select a server on the left to inspect details and live metrics.",
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(""),
            Line::from("Quick Actions:"),
            Line::from(" [n] Create Server (Wizard)"),
            Line::from(" [i] Import Prism .zip"),
            Line::from(" [p] Hardware Summary"),
        ]
    };
    f.render_widget(
        Paragraph::new(detail_lines)
            .block(detail_block)
            .wrap(Wrap { trim: true }),
        right_chunks[0],
    );

    let host_block = Block::default()
        .title(" [ Host ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));

    let host_lines = if app.monitor.host.total_memory_mb > 0 {
        let temp_str = app
            .monitor
            .host
            .cpu_temp_celsius
            .map(|t| format!(" | Temp: {:.1}°C", t))
            .unwrap_or_default();
        let tier_str = app
            .recommendation
            .as_ref()
            .map(|r| r.tier_label.as_str())
            .unwrap_or("Probing...");
        vec![
            Line::from(format!(
                "CPU: {:.1}%{}",
                app.monitor.host.cpu_usage_percent, temp_str
            )),
            Line::from(format!(
                "RAM: {} MB free / {} MB total",
                app.monitor.host.available_memory_mb, app.monitor.host.total_memory_mb
            )),
            Line::from(format!("Tier: {}", tier_str)),
        ]
    } else if let Some(rec) = &app.recommendation {
        vec![
            Line::from(format!(
                "CPU: {} ({} cores)",
                rec.hardware.cpu_arch, rec.hardware.cpu_cores
            )),
            Line::from(format!(
                "RAM: {} / {} MB free",
                rec.hardware.available_ram_mb, rec.hardware.total_ram_mb
            )),
            Line::from(format!("Tier: {}", rec.tier_label)),
        ]
    } else {
        vec![Line::from("Scanning host...")]
    };
    f.render_widget(
        Paragraph::new(host_lines)
            .block(host_block)
            .wrap(Wrap { trim: true }),
        right_chunks[1],
    );
}

fn render_wizard_version(app: &App, f: &mut Frame, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(8)])
        .split(area);

    let tab_titles = vec![
        Line::from(" Recommended for Your Hardware "),
        Line::from(" All Minecraft Versions "),
    ];
    let selected_tab = match app.wizard.version_tab {
        VersionTab::Recommended => 0,
        VersionTab::AllVersions => 1,
    };
    let tabs = Tabs::new(tab_titles)
        .block(
            Block::default()
                .title(" [ Step 1/4: Select Minecraft Version ] ")
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded),
        )
        .select(selected_tab)
        .style(Style::default().fg(Color::Gray))
        .highlight_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        );
    f.render_widget(tabs, chunks[0]);

    let body_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .split(chunks[1]);

    let list_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));

    let desc_block = Block::default()
        .title(" [ Description & Parameters ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));

    let Some(rec) = &app.recommendation else {
        f.render_widget(
            Paragraph::new("Waiting for hardware analysis...").block(list_block),
            body_chunks[0],
        );
        return;
    };

    match app.wizard.version_tab {
        VersionTab::Recommended => {
            let items: Vec<ListItem> = rec
                .recommended_presets
                .iter()
                .map(|p| {
                    ListItem::new(Line::from(vec![Span::styled(
                        &p.name,
                        Style::default().fg(Color::White),
                    )]))
                })
                .collect();

            let list = List::new(items)
                .block(list_block)
                .highlight_style(
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("> ");
            let mut state = ListState::default();
            state.select(Some(app.wizard.preset_index));
            f.render_stateful_widget(list, body_chunks[0], &mut state);

            let detail_lines =
                if let Some(preset) = rec.recommended_presets.get(app.wizard.preset_index) {
                    let mut lines = vec![
                        Line::from(Span::styled(
                            &preset.name,
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from(preset.description.clone()),
                        Line::from(""),
                        Line::from(format!("MC Version:    {}", preset.mc_version)),
                        Line::from(format!("Loader:        {}", preset.loader.as_str())),
                        Line::from(format!("Rec. RAM:      {} MB", preset.recommended_xmx_mb)),
                        Line::from(format!(
                            "Distance:      view={}, sim={}",
                            preset.view_distance, preset.simulation_distance
                        )),
                        Line::from(format!(
                            "Req. Java:     Java {}+",
                            preset.required_java_major
                        )),
                    ];
                    if !preset.optimization_mods.is_empty() {
                        lines.push(Line::from(format!(
                            "Mods (SBC):    {}",
                            preset.optimization_mods.join(", ")
                        )));
                    }
                    lines
                } else {
                    vec![Line::from("No presets available")]
                };
            f.render_widget(
                Paragraph::new(detail_lines)
                    .block(desc_block)
                    .wrap(Wrap { trim: true }),
                body_chunks[1],
            );
        }
        VersionTab::AllVersions => {
            let items: Vec<ListItem> = rec
                .all_versions
                .iter()
                .map(|v| {
                    ListItem::new(Line::from(format!(
                        "Minecraft {}  (Java {}+, min {} MB RAM)",
                        v.version, v.required_java, v.min_recommended_ram_mb
                    )))
                })
                .collect();

            let list = List::new(items)
                .block(list_block)
                .highlight_style(
                    Style::default()
                        .fg(Color::Yellow)
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("> ");
            let mut state = ListState::default();
            state.select(Some(app.wizard.version_index));
            f.render_stateful_widget(list, body_chunks[0], &mut state);

            let detail_lines = if let Some(ver) = rec.all_versions.get(app.wizard.version_index) {
                let loaders: Vec<&str> = ver.supported_loaders.iter().map(|l| l.as_str()).collect();
                vec![
                    Line::from(Span::styled(
                        format!("Minecraft {}", ver.version),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(""),
                    Line::from(format!("Required Java:     Java {}+", ver.required_java)),
                    Line::from(format!(
                        "Min. RAM (rec.):   {} MB",
                        ver.min_recommended_ram_mb
                    )),
                    Line::from(format!("Loaders:           {}", loaders.join(", "))),
                ]
            } else {
                vec![]
            };
            f.render_widget(
                Paragraph::new(detail_lines)
                    .block(desc_block)
                    .wrap(Wrap { trim: true }),
                body_chunks[1],
            );
        }
    }
}

fn render_wizard_loader(app: &App, f: &mut Frame, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(area);

    let list_block = Block::default()
        .title(format!(
            " [ Step 2/4: Loader for MC {} ] ",
            app.wizard.selected_mc_version
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));

    let items: Vec<ListItem> = app
        .wizard
        .available_loaders
        .iter()
        .map(|loader| {
            let tag = match loader {
                LoaderKind::Purpur | LoaderKind::Paper => " (SBC Recommended)",
                LoaderKind::Fabric => " (Fast Mods)",
                _ => "",
            };
            ListItem::new(format!("{}{}", loader.as_str(), tag))
        })
        .collect();

    let list = List::new(items)
        .block(list_block)
        .highlight_style(
            Style::default()
                .fg(Color::Yellow)
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    let mut state = ListState::default();
    state.select(Some(app.wizard.loader_index));
    f.render_stateful_widget(list, chunks[0], &mut state);

    let selected_loader = app
        .wizard
        .available_loaders
        .get(app.wizard.loader_index)
        .copied()
        .unwrap_or(LoaderKind::Paper);

    let hint = match selected_loader {
        LoaderKind::Paper => "High-performance Spigot fork. Great TPS on Raspberry Pi with Bukkit/Spigot/Paper plugin support.",
        LoaderKind::Purpur => "Paper fork with extra fine-grained mob, redstone, and entity optimizations. Ideal for SBCs.",
        LoaderKind::Fabric => "Lightweight and fast mod loader. With Lithium + FerriteCore + Krypton it outperforms Vanilla.",
        LoaderKind::Quilt => "Fabric fork with extended APIs. Compatible with most Fabric optimization mods.",
        LoaderKind::NeoForge => "Modern heavy-mod loader (1.20.4+). High RAM usage; recommended for Tier 3 (8+ GB).",
        LoaderKind::Forge => "Classic loader for large modpacks. High memory footprint; 4-8+ GB RAM recommended.",
        LoaderKind::Vanilla => "Official Mojang server with no optimizations or mod/plugin support. Not recommended for low-end SBCs.",
    };

    let hint_block = Block::default()
        .title(" [ SBC Performance Notes ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));

    let text = vec![
        Line::from(Span::styled(
            selected_loader.as_str(),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(hint),
        Line::from(""),
        Line::from(Span::styled(
            "Press [Enter] to continue to mods/plugins selection.",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    f.render_widget(
        Paragraph::new(text)
            .block(hint_block)
            .wrap(Wrap { trim: true }),
        chunks[1],
    );
}

fn render_mod_browser(app: &App, f: &mut Frame, area: Rect, is_server_mods: bool) {
    let browser = app.active_mod_browser();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(6),
        ])
        .split(area);

    // 1. Source tabs: Modrinth vs CurseForge
    let title_prefix = if is_server_mods {
        let srv_name = app
            .servers
            .get(app.selected_server)
            .map(|s| s.name.as_str())
            .unwrap_or("server");
        format!(" [ Mods & Plugins for '{}' ] ", srv_name)
    } else {
        " [ Step 3/4: Mod & Plugin Browser ] ".to_string()
    };

    let selected_tab = match browser.provider {
        ProviderKind::Modrinth => 0,
        ProviderKind::CurseForge => 1,
    };
    let tabs = Tabs::new(vec![
        Line::from(" Modrinth API v2 "),
        Line::from(" CurseForge API v1 "),
    ])
    .block(
        Block::default()
            .title(title_prefix)
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded),
    )
    .select(selected_tab)
    .style(Style::default().fg(Color::Gray))
    .highlight_style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    );
    f.render_widget(tabs, chunks[0]);

    // 2. Search bar
    let search_title = if browser.searching {
        let spin = spinner_frame(app.ascii_safe, app.tick_count);
        format!(
            " [ {} Querying {} API... ] ",
            spin,
            browser.provider.as_str()
        )
    } else if browser.search_active {
        " [ Search (type query and press Enter, Esc to cancel) ] ".to_string()
    } else {
        " [ Search (/ type, Enter search, Tab source, o SBC pack) ] ".to_string()
    };
    let search_border = if browser.search_active {
        Color::Yellow
    } else {
        Color::Cyan
    };
    let search_bar = Paragraph::new(format!("> {}", browser.search_query)).block(
        Block::default()
            .title(search_title)
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(search_border)),
    );
    f.render_widget(search_bar, chunks[1]);

    // 3. Results list + Description pane
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(chunks[2]);

    let items: Vec<ListItem> = browser
        .search_results
        .iter()
        .map(|m| {
            let selected = browser.is_selected(&m.id);
            let mark = check_mark(app.ascii_safe, selected);
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{} ", mark),
                    if selected {
                        Style::default()
                            .fg(Color::Green)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::DarkGray)
                    },
                ),
                Span::styled(
                    &m.name,
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" [{}]", m.provider.as_str()),
                    Style::default().fg(Color::Cyan),
                ),
            ]))
        })
        .collect();

    let list_title = if is_server_mods {
        format!(
            " [ Selected: {} | Space toggle, Enter install ] ",
            browser.selected_mods.len()
        )
    } else {
        format!(
            " [ Selected: {} | Space toggle, o SBC pack, Enter next ] ",
            browser.selected_mods.len()
        )
    };

    let list_block = Block::default()
        .title(list_title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Green));

    let list = List::new(items)
        .block(list_block)
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    let mut state = ListState::default();
    if !browser.search_results.is_empty() {
        state.select(Some(
            browser
                .mod_index
                .min(browser.search_results.len().saturating_sub(1)),
        ));
    }
    f.render_stateful_widget(list, body[0], &mut state);

    let desc_block = Block::default()
        .title(" [ Mod / Plugin Description ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::DarkGray));

    let desc_lines = if let Some(m) = browser.search_results.get(browser.mod_index) {
        vec![
            Line::from(Span::styled(
                &m.name,
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(m.summary.clone()),
            Line::from(""),
            Line::from(format!("Provider:     {}", m.provider.as_str())),
            Line::from(format!("Server-side:  {}", m.server_side.as_str())),
            Line::from(format!("Downloads:    {}", m.downloads)),
            Line::from(format!("URL:          {}", m.url)),
        ]
    } else {
        vec![Line::from("List is empty. Press [/] to search.")]
    };

    f.render_widget(
        Paragraph::new(desc_lines)
            .block(desc_block)
            .wrap(Wrap { trim: true }),
        body[1],
    );
}

fn render_wizard_review(app: &App, f: &mut Frame, area: Rect) {
    let block = Block::default()
        .title(" [ Step 4/4: Review & Install ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Magenta));

    if app.wizard.installing {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(3),
                Constraint::Length(3),
                Constraint::Min(2),
            ])
            .margin(2)
            .split(area);

        f.render_widget(block, area);

        let stage_text = Paragraph::new(vec![
            Line::from(Span::styled(
                format!("Creating server '{}'...", app.wizard.server_name),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(app.wizard.install_stage.clone()),
        ])
        .alignment(Alignment::Center);
        f.render_widget(stage_text, chunks[0]);

        let gauge = Gauge::default()
            .block(Block::default().borders(Borders::ALL).title(" Progress "))
            .gauge_style(Style::default().fg(Color::Green).bg(Color::Black))
            .percent(app.wizard.install_progress.min(100));
        f.render_widget(gauge, chunks[1]);
        return;
    }

    let field_style = |field: ReviewField| {
        if app.wizard.review_field == field {
            Style::default()
                .fg(Color::Yellow)
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        }
    };

    let format_field = |field: ReviewField, value: String, suffix: &str| -> String {
        if app.wizard.editing_field == Some(field) {
            format!(" {}_ ", app.wizard.edit_buffer)
        } else {
            format!(" {}{} ", value, suffix)
        }
    };

    let eula_mark = check_mark(app.ascii_safe, app.wizard.eula_accepted);

    let lines = vec![
        Line::from(vec![
            Span::styled(
                "  Server Name:         ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(ReviewField::ServerName, app.wizard.server_name.clone(), ""),
                field_style(ReviewField::ServerName),
            ),
            Span::styled("  (Enter to edit)", Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(vec![
            Span::styled(
                "  Port:                ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(ReviewField::Port, app.wizard.port.to_string(), ""),
                field_style(ReviewField::Port),
            ),
            Span::styled(
                "  (←/→ +/- 1, Enter to type)",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "  RAM (-Xmx):          ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(ReviewField::RamMb, app.wizard.memory_mb.to_string(), " MB"),
                field_style(ReviewField::RamMb),
            ),
            Span::styled(
                "  (←/→ +/- 256 MB, Enter to type)",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "  Max Players:         ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(
                    ReviewField::MaxPlayers,
                    app.wizard.max_players.to_string(),
                    "",
                ),
                field_style(ReviewField::MaxPlayers),
            ),
            Span::styled(
                "  (←/→ +/- 1, Enter to type [1..1000])",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "  View Distance:       ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(
                    ReviewField::ViewDistance,
                    app.wizard.view_distance.to_string(),
                    " chunks",
                ),
                field_style(ReviewField::ViewDistance),
            ),
            Span::styled(
                "  (←/→ +/- 1, Enter to type [2..32])",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "  Simulation Distance: ",
                Style::default().fg(Color::DarkGray),
            ),
            Span::styled(
                format_field(
                    ReviewField::SimulationDistance,
                    app.wizard.simulation_distance.to_string(),
                    " chunks",
                ),
                field_style(ReviewField::SimulationDistance),
            ),
            Span::styled(
                "  (←/→ +/- 1, Enter to type [2..32])",
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(""),
        Line::from(format!(
            "  Version / Core:      Minecraft {} ({})",
            app.wizard.selected_mc_version,
            app.wizard.selected_loader.as_str()
        )),
        Line::from(format!(
            "  Selected Mods:       {}",
            app.wizard.mod_browser.selected_mods.len()
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!(
                    " {} I accept the Minecraft EULA (https://aka.ms/MinecraftEULA) ",
                    eula_mark
                ),
                field_style(ReviewField::Eula),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                " [ Create & Configure Server ] ",
                if app.wizard.review_field == ReviewField::CreateButton {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                },
            ),
        ]),
    ];

    let paragraph = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    f.render_widget(paragraph, area);
}

fn render_about(app: &App, f: &mut Frame, area: Rect) {
    let block = Block::default()
        .title(" [ About ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Magenta));

    let b = bullet(app.ascii_safe);
    let text = vec![
        Line::from(Span::styled(
            "MinePi v0.1.0",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from("License: MIT"),
        Line::from(""),
        Line::from(Span::styled(
            "Third-Party Components:",
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(format!(
            "{} itzg/mc-image-helper (Apache License 2.0) — Geoff Bourne",
            b
        )),
        Line::from("  Used for downloading server cores, modpacks, and automated provisioning."),
        Line::from(""),
        Line::from("See THIRD_PARTY_NOTICES.md for details."),
        Line::from(""),
        Line::from(Span::styled(
            "Press [Esc] to return",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let paragraph = Paragraph::new(text).block(block).wrap(Wrap { trim: true });
    f.render_widget(paragraph, area);
}

fn render_help(_app: &App, f: &mut Frame, area: Rect) {
    let block = Block::default()
        .title(" [ Keybindings ] ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Yellow));

    let text = vec![
        Line::from(Span::styled(
            "General Controls (works over SSH without a mouse):",
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from("  ↑ / ↓ / ← / → / hjkl  - Navigate lists and adjust values"),
        Line::from("  Enter                 - Select / confirm action"),
        Line::from("  Tab                   - Switch tabs / fields"),
        Line::from("  Space                 - Toggle checkboxes (mods, EULA)"),
        Line::from("  /                     - Search mods or enter archive path"),
        Line::from("  Esc                   - Go back"),
        Line::from("  ? / a                 - Help / About"),
        Line::from("  q / Ctrl+C            - Quit MinePi (running servers stay alive)"),
    ];

    let paragraph = Paragraph::new(text).block(block).wrap(Wrap { trim: true });
    f.render_widget(paragraph, area);
}

fn render_footer(app: &App, f: &mut Frame, area: Rect) {
    let hints: Vec<(&str, &str)> = match app.screen {
        AppScreen::FirstRunProbe => vec![
            ("[Enter]", "Continue"),
            ("[c]", "Create Server"),
            ("[r]", "Refresh"),
            ("[q]", "Quit"),
        ],
        AppScreen::Dashboard => vec![
            ("[n]", "New"),
            ("[c/Enter]", "Console"),
            ("[s]", "Start/Stop"),
            ("[d]", "Delete"),
            ("[m]", "Mods"),
            ("[i]", "Import"),
            ("[z]", "ZeroTier"),
            ("[?]", "Help"),
            ("[q]", "Quit"),
        ],
        AppScreen::ServerConsole => vec![
            ("[Enter]", "Send Command"),
            ("[↑/↓]", "Scroll"),
            ("[Esc]", "Back to Dashboard"),
        ],
        AppScreen::WizardVersion => vec![
            ("[Tab/←/→]", "Tabs"),
            ("[↑/↓]", "Select"),
            ("[Enter]", "Next"),
            ("[Esc]", "Cancel"),
        ],
        AppScreen::WizardLoader => {
            vec![("[↑/↓]", "Select"), ("[Enter]", "Next"), ("[Esc]", "Back")]
        }
        AppScreen::WizardMods => vec![
            ("[Tab]", "Provider"),
            ("[/]", "Search"),
            ("[Space]", "Toggle"),
            ("[o]", "SBC Pack"),
            ("[Enter]", "Next"),
            ("[Esc]", "Back"),
        ],
        AppScreen::ServerMods => vec![
            ("[Tab]", "Provider"),
            ("[/]", "Search"),
            ("[Space]", "Toggle"),
            ("[o]", "SBC Pack"),
            ("[Enter]", "Install"),
            ("[Esc]", "Back"),
        ],
        AppScreen::WizardReview => vec![
            ("[↑/↓/Tab]", "Fields"),
            ("[←/→]", "Adjust"),
            ("[Space/Enter]", "Toggle/Create"),
            ("[Esc]", "Back"),
        ],
        AppScreen::ImportPrism => match app.import.step {
            ImportStep::SelectFile => vec![
                ("[/]", "Path"),
                ("[↑/↓]", "Select"),
                ("[Enter]", "Open"),
                ("[Esc]", "Back"),
            ],
            ImportStep::Preview => vec![
                ("[↑/↓]", "Mods"),
                ("[Space]", "Toggle"),
                ("[e]", "EULA"),
                ("[Enter]", "Import"),
                ("[Esc]", "Back"),
            ],
            ImportStep::Installing => vec![("", "Importing modpack...")],
        },
        AppScreen::ZeroTier => {
            if app.zerotier.editing_network_id {
                vec![("[Enter]", "Join"), ("[Esc]", "Cancel")]
            } else if !app.zerotier.status.installed {
                vec![
                    ("[i]", "Install ZeroTier"),
                    ("[r]", "Refresh"),
                    ("[Esc]", "Back"),
                ]
            } else {
                vec![
                    ("[//n]", "Join Network"),
                    ("[l/Del]", "Leave"),
                    ("[r]", "Refresh"),
                    ("[Esc]", "Back"),
                ]
            }
        }
        AppScreen::About | AppScreen::Help => vec![("[Esc]", "Back"), ("[q]", "Quit")],
    };

    let mut spans = Vec::new();
    for (key, desc) in hints {
        spans.push(Span::styled(
            format!(" {} ", key),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(format!("{}  ", desc)));
    }

    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(Color::DarkGray));

    let paragraph = Paragraph::new(Line::from(spans))
        .block(block)
        .alignment(Alignment::Center);

    f.render_widget(paragraph, area);
}

fn render_toast(f: &mut Frame, area: Rect, message: &str, is_error: bool) {
    let width = (message.chars().count() as u16 + 6)
        .min(area.width.saturating_sub(4))
        .max(24);
    let height = 3;
    let x = area.width.saturating_sub(width + 2);
    let y = area.height.saturating_sub(height + 3);
    let popup_area = Rect::new(x, y, width, height);

    let color = if is_error { Color::Red } else { Color::Green };
    let title = if is_error {
        " [ Error ] "
    } else {
        " [ Info ] "
    };

    f.render_widget(Clear, popup_area);
    let toast = Paragraph::new(message)
        .block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(color)),
        )
        .style(Style::default().fg(Color::White))
        .alignment(Alignment::Center);
    f.render_widget(toast, popup_area);
}

fn render_delete_confirm_modal(app: &App, f: &mut Frame, area: Rect) {
    let srv_name = app
        .servers
        .get(app.selected_server)
        .map(|s| s.name.as_str())
        .unwrap_or("unknown");

    let width = 56u16.min(area.width.saturating_sub(4));
    let height = 7u16;
    let x = area.width.saturating_sub(width) / 2;
    let y = area.height.saturating_sub(height) / 2;
    let popup_area = Rect::new(x, y, width, height);

    f.render_widget(Clear, popup_area);
    let modal = Paragraph::new(vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("Delete server '{}' and all its files?", srv_name),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                " [y/Enter] Delete ",
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
            Span::raw("   "),
            Span::styled(
                " [n/Esc] Cancel ",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ])
    .block(
        Block::default()
            .title(" [ Confirm Server Deletion ] ")
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Red)),
    )
    .alignment(Alignment::Center)
    .wrap(Wrap { trim: true });
    f.render_widget(modal, popup_area);
}

fn render_import_prism(app: &App, f: &mut Frame, area: Rect) {
    match app.import.step {
        ImportStep::SelectFile => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(3), Constraint::Min(6)])
                .split(area);

            let path_title = if app.import.analyzing {
                let spin = spinner_frame(app.ascii_safe, app.tick_count);
                format!(
                    " [ {} Analyzing archive and checking mods via Modrinth... ] ",
                    spin
                )
            } else if app.import.editing_path {
                " [ Enter path to Prism Launcher .zip (Enter confirm, Esc cancel) ] ".to_string()
            } else {
                " [ Import Prism Launcher .zip (/ enter path manually) ] ".to_string()
            };

            let border_color = if app.import.editing_path {
                Color::Yellow
            } else {
                Color::Cyan
            };
            let path_bar = Paragraph::new(format!("> {}", app.import.path_input)).block(
                Block::default()
                    .title(path_title)
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(border_color)),
            );
            f.render_widget(path_bar, chunks[0]);

            let items: Vec<ListItem> = app
                .import
                .dir_entries
                .iter()
                .map(|entry| {
                    if entry.is_dir {
                        ListItem::new(Line::from(vec![
                            Span::styled("[DIR] ", Style::default().fg(Color::Yellow)),
                            Span::styled(&entry.name, Style::default().fg(Color::White)),
                        ]))
                    } else {
                        ListItem::new(Line::from(vec![
                            Span::styled("[ZIP] ", Style::default().fg(Color::Green)),
                            Span::styled(&entry.name, Style::default().fg(Color::Cyan)),
                        ]))
                    }
                })
                .collect();

            let list = List::new(items)
                .block(
                    Block::default()
                        .title(format!(
                            " [ Files in {} ] ",
                            app.import.current_dir.to_string_lossy()
                        ))
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(Color::Green)),
                )
                .highlight_style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("> ");
            let mut state = ListState::default();
            if !app.import.dir_entries.is_empty() {
                state.select(Some(
                    app.import
                        .file_index
                        .min(app.import.dir_entries.len().saturating_sub(1)),
                ));
            }
            f.render_stateful_widget(list, chunks[1], &mut state);
        }
        ImportStep::Preview => {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(6), Constraint::Min(6)])
                .split(area);

            let eula_mark = check_mark(app.ascii_safe, app.import.eula_accepted);
            let info_lines = vec![
                Line::from(vec![
                    Span::styled("Server: ", Style::default().fg(Color::DarkGray)),
                    Span::styled(
                        &app.import.server_name,
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!(
                        "   |   MC {} ({})",
                        app.import.mc_version,
                        app.import.loader.as_str()
                    )),
                ]),
                Line::from(format!(
                    "Server mods: {}   |   Filtered (client-only): {}   |   Dirs: {}",
                    app.import.included_mods_count(),
                    app.import.excluded_mods_count(),
                    if app.import.extra_dirs.is_empty() {
                        "-".to_string()
                    } else {
                        app.import.extra_dirs.join(", ")
                    }
                )),
                Line::from(vec![Span::styled(
                    format!("{} EULA accepted (press [e] to toggle)", eula_mark),
                    if app.import.eula_accepted {
                        Style::default().fg(Color::Green)
                    } else {
                        Style::default().fg(Color::Red)
                    },
                )]),
            ];

            f.render_widget(
                Paragraph::new(info_lines).block(
                    Block::default()
                        .title(" [ Prism Launcher Import Preview ] ")
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(Color::Cyan)),
                ),
                chunks[0],
            );

            let items: Vec<ListItem> = app
                .import
                .mods
                .iter()
                .map(|m| {
                    let mark = check_mark(app.ascii_safe, m.included);
                    let mut spans = vec![
                        Span::styled(
                            format!("{} ", mark),
                            if m.included {
                                Style::default()
                                    .fg(Color::Green)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(Color::Red)
                            },
                        ),
                        Span::styled(&m.entry.filename, Style::default().fg(Color::White)),
                    ];
                    if let Some(reason) = &m.client_reason {
                        spans.push(Span::styled(
                            format!("  [CLIENT: {}]", reason.label()),
                            Style::default().fg(Color::Yellow),
                        ));
                    }
                    ListItem::new(Line::from(spans))
                })
                .collect();

            let list = List::new(items)
                .block(
                    Block::default()
                        .title(" [ Modpack Mods (Space toggle, Enter install) ] ")
                        .borders(Borders::ALL)
                        .border_type(BorderType::Rounded)
                        .border_style(Style::default().fg(Color::Green)),
                )
                .highlight_style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("> ");
            let mut state = ListState::default();
            if !app.import.mods.is_empty() {
                state.select(Some(
                    app.import
                        .mod_index
                        .min(app.import.mods.len().saturating_sub(1)),
                ));
            }
            f.render_stateful_widget(list, chunks[1], &mut state);
        }
        ImportStep::Installing => {
            let block = Block::default()
                .title(" [ Importing Prism Launcher Modpack ] ")
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(Color::Magenta));
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Min(3),
                    Constraint::Length(3),
                    Constraint::Min(2),
                ])
                .margin(2)
                .split(area);

            f.render_widget(block, area);
            let stage_text = Paragraph::new(vec![
                Line::from(Span::styled(
                    format!("Importing server '{}'...", app.import.server_name),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from(app.import.install_stage.clone()),
            ])
            .alignment(Alignment::Center);
            f.render_widget(stage_text, chunks[0]);

            let gauge = Gauge::default()
                .block(Block::default().borders(Borders::ALL).title(" Progress "))
                .gauge_style(Style::default().fg(Color::Green).bg(Color::Black))
                .percent(app.import.install_progress.min(100));
            f.render_widget(gauge, chunks[1]);
        }
    }
}

fn render_server_console(app: &App, f: &mut Frame, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(6), Constraint::Length(3)])
        .split(area);

    let (title, status_color) = if let Some(srv) = app.servers.get(app.selected_server) {
        let (st, col) = match srv.status {
            ServerStatus::Running => ("RUNNING", Color::Green),
            ServerStatus::Stopped => ("STOPPED", Color::DarkGray),
            ServerStatus::Starting => ("STARTING", Color::Yellow),
            ServerStatus::Stopping => ("STOPPING", Color::Yellow),
        };
        let metrics_info = if let Some(m) = app.monitor.servers.get(&srv.id) {
            format!(
                " | RAM: {} MB ({:.0}%) | CPU: {:.1}%",
                m.rss_mb, m.ram_percent_of_xmx, m.cpu_percent
            )
        } else {
            String::new()
        };
        (
            format!(" [ Console: {} [{}]{} ] ", srv.name, st, metrics_info),
            col,
        )
    } else {
        (" [ Server Console ] ".to_string(), Color::DarkGray)
    };

    let visible_height = chunks[0].height.saturating_sub(2) as usize;
    let total = app.console.log_lines.len();
    let end = total.saturating_sub(app.console.scroll_from_bottom);
    let start = end.saturating_sub(visible_height);

    let log_items: Vec<Line> = app.console.log_lines[start..end]
        .iter()
        .map(|l| Line::from(l.as_str()))
        .collect();

    let log_view = Paragraph::new(log_items)
        .block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(status_color)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(log_view, chunks[0]);

    let cmd_input = Paragraph::new(format!("> {}_", app.console.command_input)).block(
        Block::default()
            .title(" [ Server Command (Enter to send, Esc to Dashboard) ] ")
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Yellow)),
    );
    f.render_widget(cmd_input, chunks[1]);
}

fn render_zerotier(app: &App, f: &mut Frame, area: Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Length(3),
            Constraint::Min(6),
        ])
        .split(area);

    let zt = &app.zerotier.status;
    let spin = spinner_frame(app.ascii_safe, app.tick_count);
    let status_title = if app.zerotier.loading || app.zerotier.busy {
        format!(" [ {} ZeroTier Status ] ", spin)
    } else {
        " [ ZeroTier Status ] ".to_string()
    };

    let selected_port = app
        .servers
        .get(app.selected_server)
        .map(|s| s.port)
        .unwrap_or(25565);

    let mut status_lines = Vec::new();
    if !zt.installed {
        status_lines.push(Line::from(vec![
            Span::raw("  Service:   "),
            Span::styled(
                "NOT INSTALLED",
                Style::default()
                    .fg(Color::Red)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  — Press [i] to install ZeroTier or run: curl -s https://install.zerotier.com | sudo bash"),
        ]));
    } else {
        let state_span = if zt.online {
            Span::styled(
                "ONLINE",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                "OFFLINE",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            )
        };
        status_lines.push(Line::from(vec![
            Span::raw("  Daemon:    "),
            state_span,
            Span::raw(format!(
                "  |  Node ID: {}  |  Version: {}",
                zt.node_id.as_deref().unwrap_or("-"),
                zt.version.as_deref().unwrap_or("-")
            )),
        ]));
    }

    if let Some(ip) = zt.primary_ipv4() {
        status_lines.push(Line::from(vec![
            Span::raw("  Share IP:  "),
            Span::styled(
                format!("{}:{}", ip, selected_port),
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "  (give this address to friends in the same ZeroTier network)",
                Style::default().fg(Color::DarkGray),
            ),
        ]));
    } else {
        status_lines.push(Line::from(Span::styled(
            "  Share IP:  Not assigned yet (join a network and authorize this node in ZeroTier Central).",
            Style::default().fg(Color::DarkGray),
        )));
    }

    if let Some(err) = &zt.error {
        status_lines.push(Line::from(Span::styled(
            format!("  Note:      {}", err),
            Style::default().fg(Color::Yellow),
        )));
    }

    let status_widget = Paragraph::new(status_lines)
        .block(
            Block::default()
                .title(status_title)
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(Color::Green)),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(status_widget, chunks[0]);

    let input_title = if app.zerotier.editing_network_id {
        " [ Enter 16-char ZeroTier Network ID (Enter to join, Esc to cancel) ] "
    } else {
        " [ Join Network: press [/] or [n] to enter a 16-char Network ID ] "
    };
    let input_border = if app.zerotier.editing_network_id {
        Color::Yellow
    } else {
        Color::DarkGray
    };
    let cursor = if app.zerotier.editing_network_id {
        "_"
    } else {
        ""
    };
    let input_bar = Paragraph::new(format!("> {}{}", app.zerotier.network_id_input, cursor)).block(
        Block::default()
            .title(input_title)
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(input_border)),
    );
    f.render_widget(input_bar, chunks[1]);

    let net_block = Block::default()
        .title(format!(" [ Connected Networks ({}) ] ", zt.networks.len()))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan));

    if zt.networks.is_empty() {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from("No ZeroTier networks joined yet."),
            Line::from("Press [/] or [n] to join a Network ID (from my.zerotier.com)."),
        ])
        .block(net_block)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
        f.render_widget(empty, chunks[2]);
    } else {
        let items: Vec<ListItem> = zt
            .networks
            .iter()
            .map(|n| {
                let st_color = if n.status.eq_ignore_ascii_case("OK") {
                    Color::Green
                } else if n.status.eq_ignore_ascii_case("ACCESS_DENIED") {
                    Color::Red
                } else {
                    Color::Yellow
                };
                let ip_str = n.ipv4().unwrap_or_else(|| "pending IP...".to_string());
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("[{}] ", n.status),
                        Style::default().fg(st_color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(&n.id, Style::default().fg(Color::White)),
                    Span::raw(format!("  {}  ", n.name)),
                    Span::styled(
                        format!("IP: {} ({})", ip_str, n.device),
                        Style::default().fg(Color::Cyan),
                    ),
                ]))
            })
            .collect();

        let list = List::new(items)
            .block(net_block)
            .highlight_style(
                Style::default()
                    .bg(Color::DarkGray)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");
        let mut state = ListState::default();
        state.select(Some(app.zerotier.selected_network));
        f.render_stateful_widget(list, chunks[2], &mut state);
    }
}
