use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Gauge, List, ListItem, ListState, Paragraph, Row, Table, Wrap,
};

use crate::i18n::Lang;
use crate::models::{LogLevel, MAX_CONCURRENCY, MIN_CONCURRENCY, ProfileKind, SongStatus};
use crate::service::ServiceScope;
use crate::theme;
use crate::tui::state::{ActiveTab, AddFormField, AppState, Modal, SourcesPaneFocus};

pub fn draw(frame: &mut Frame, state: &mut AppState) {
    let root = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header + Tabs
            Constraint::Min(10),   // Main content
            Constraint::Length(3), // Footer + status / hints
        ])
        .split(frame.area());

    render_header(frame, state, root[0]);

    match state.tab {
        ActiveTab::Sources => render_sources_tab(frame, state, root[1]),
        ActiveTab::Library => render_library_tab(frame, state, root[1]),
        ActiveTab::Activity => render_activity_tab(frame, state, root[1]),
        ActiveTab::Config => render_config_tab(frame, state, root[1]),
    }

    render_footer(frame, state, root[2]);

    if let Some(modal) = state.modal.clone() {
        render_modal(frame, state, &modal);
    }
}

fn render_header(frame: &mut Frame, state: &AppState, area: Rect) {
    let lang = state.lang();
    let tab_labels = [
        ("1", lang.pick("Enlaces", "Links"), ActiveTab::Sources),
        ("2", lang.pick("Biblioteca", "Library"), ActiveTab::Library),
        ("3", lang.pick("Actividad", "Activity"), ActiveTab::Activity),
        ("4", "Config", ActiveTab::Config),
    ];

    let mut spans = vec![
        Span::styled(
            format!(" TETUSIC v{} ", env!("CARGO_PKG_VERSION")),
            Style::default()
                .bg(theme::ACCENT)
                .fg(theme::HEADER_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];

    for (num, label, tab) in tab_labels {
        let active = state.tab == tab;
        let text = if tab == ActiveTab::Activity && state.sync_running {
            format!(" {num} {label} {} ", state.spinner_char())
        } else {
            format!(" {num} {label} ")
        };
        if active {
            spans.push(Span::styled(
                text,
                Style::default()
                    .bg(theme::SELECTION_BG)
                    .fg(theme::ACCENT_SOFT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            spans.push(Span::styled(text, Style::default().fg(theme::TEXT_MUTED)));
        }
        spans.push(Span::raw(" "));
    }

    let music_dir_str = shorten_path(&state.effective_music_dir().to_string_lossy(), 28);
    spans.push(Span::styled("│ ", Style::default().fg(theme::BORDER_INACTIVE)));
    spans.push(Span::styled(
        format!("📁 {music_dir_str} "),
        Style::default().fg(theme::ACCENT_LIGHT),
    ));
    spans.push(Span::styled("│ ", Style::default().fg(theme::BORDER_INACTIVE)));
    spans.push(Span::styled(
        format!("{} {} ", state.counts.sources, lang.pick("enl", "lnk")),
        Style::default().fg(theme::TEXT_PRIMARY),
    ));
    spans.push(Span::styled(
        format!("{}✓ ", state.counts.downloaded),
        Style::default().fg(theme::STATUS_OK),
    ));
    spans.push(Span::styled(
        format!("{}○ ", state.counts.pending),
        Style::default().fg(theme::STATUS_PENDING),
    ));
    spans.push(Span::styled(
        format!("{}✗", state.counts.excluded),
        Style::default().fg(theme::STATUS_EXCLUDED),
    ));

    let header = Paragraph::new(Line::from(spans))
        .style(Style::default().bg(theme::HEADER_BG))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme::ACCENT)),
        );
    frame.render_widget(header, area);
}

fn render_sources_tab(frame: &mut Frame, state: &mut AppState, area: Rect) {
    let lang = state.lang();
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    // Filter bar
    let mut filter_spans = vec![Span::styled(
        lang.pick(" Tipo (t): ", " Type (t): "),
        Style::default().fg(theme::TEXT_MUTED),
    )];
    let options: [(Option<ProfileKind>, &str); 5] = [
        (None, lang.pick("Todos", "All")),
        (Some(ProfileKind::Album), "Album"),
        (Some(ProfileKind::Single), "Single"),
        (Some(ProfileKind::Mix), "Mix"),
        (Some(ProfileKind::Discography), "Discography"),
    ];
    for (opt, label) in options {
        let active = state.sources_profile_filter == opt;
        if active {
            filter_spans.push(Span::styled(
                format!("[{label}]"),
                Style::default()
                    .fg(theme::ACCENT_SOFT)
                    .bg(theme::SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            filter_spans.push(Span::styled(
                format!(" {label} "),
                Style::default().fg(theme::TEXT_MUTED),
            ));
        }
        filter_spans.push(Span::raw(" "));
    }

    filter_spans.push(Span::styled(
        lang.pick("   Buscar (/): ", "   Search (/): "),
        Style::default().fg(theme::TEXT_MUTED),
    ));
    let search_text = if state.sources_searching {
        format!("{}▏", state.sources_search)
    } else if state.sources_search.is_empty() {
        lang.pick("(pulsa / para filtrar enlaces)", "(press / to filter links)")
            .to_string()
    } else {
        state.sources_search.clone()
    };
    let search_style = if state.sources_searching {
        Style::default()
            .fg(theme::ACCENT_SOFT)
            .add_modifier(Modifier::BOLD)
    } else if state.sources_search.is_empty() {
        Style::default().fg(theme::BORDER_INACTIVE)
    } else {
        Style::default().fg(theme::ACCENT_LIGHT)
    };
    filter_spans.push(Span::styled(search_text, search_style));

    let filter_bar = Paragraph::new(Line::from(filter_spans)).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(theme::border_style(state.sources_searching)),
    );
    frame.render_widget(filter_bar, vert[0]);

    // Master-Detail split
    let panes = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(36), Constraint::Percentage(64)])
        .split(vert[1]);

    // Left pane: Sources
    let left_active = state.sources_focus == SourcesPaneFocus::SourceList;
    let filtered = state.filtered_sources();
    let src_items: Vec<ListItem> = if filtered.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            lang.pick(
                "  Sin enlaces. Pulsa 'a' para agregar uno.",
                "  No links yet. Press 'a' to add one.",
            ),
            Style::default().fg(theme::TEXT_MUTED),
        )))]
    } else {
        filtered
            .iter()
            .map(|item| {
                let tag_color = profile_color(item.source.profile);
                let stats = format!("{}/{}", item.downloaded_songs, item.active_songs());
                let excl = if item.excluded_songs > 0 {
                    format!(" {}✗", item.excluded_songs)
                } else {
                    String::new()
                };
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("[{}] ", item.source.profile.short_tag()),
                        Style::default().fg(tag_color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        truncate_str(&item.source.name, 26),
                        Style::default().fg(theme::TEXT_PRIMARY),
                    ),
                    Span::raw(" "),
                    Span::styled(stats, Style::default().fg(theme::STATUS_OK)),
                    Span::styled(excl, Style::default().fg(theme::STATUS_EXCLUDED)),
                ]))
            })
            .collect()
    };

    let sources_title = format!(
        " {} ({}) ",
        lang.pick("ENLACES", "LINKS"),
        filtered.len()
    );
    let sources_list = List::new(src_items)
        .block(
            Block::default()
                .title(Span::styled(sources_title, theme::title_style(left_active)))
                .borders(Borders::ALL)
                .border_style(theme::border_style(left_active)),
        )
        .highlight_style(theme::selected_row_style())
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(sources_list, panes[0], &mut state.sources_state);

    // Right pane: Songs of selected source + mini inspector
    let right_split = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(5), Constraint::Length(5)])
        .split(panes[1]);

    let right_active = state.sources_focus == SourcesPaneFocus::SongList;
    let song_panel_title = match state.selected_source() {
        Some(sel) => format!(
            " {} · {} [{}] ({}) ",
            lang.pick("CANCIONES", "SONGS"),
            truncate_str(&sel.source.name, 34),
            sel.source.profile.display_name(),
            state.current_source_songs.len()
        ),
        None => format!(" {} ", lang.pick("CANCIONES", "SONGS")),
    };

    let song_items: Vec<ListItem> = if state.current_source_songs.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            lang.pick(
                "  Selecciona un enlace para ver sus canciones (o sincroniza una discografía).",
                "  Select a link to view its songs (or sync a discography).",
            ),
            Style::default().fg(theme::TEXT_MUTED),
        )))]
    } else {
        state
            .current_source_songs
            .iter()
            .map(|song| {
                let st = song.status();
                let (badge_color, title_style, suffix) = match st {
                    SongStatus::Downloaded => (
                        theme::STATUS_OK,
                        Style::default().fg(theme::TEXT_PRIMARY),
                        String::new(),
                    ),
                    SongStatus::Pending => (
                        theme::STATUS_PENDING,
                        Style::default().fg(theme::TEXT_PRIMARY),
                        format!(" ({})", st.label(lang)),
                    ),
                    SongStatus::Excluded | SongStatus::ExcludedPendingDelete => (
                        theme::STATUS_EXCLUDED,
                        Style::default()
                            .fg(theme::TEXT_MUTED)
                            .add_modifier(Modifier::CROSSED_OUT),
                        format!(" ({})", st.label(lang)),
                    ),
                };

                let mut line_spans = vec![
                    Span::styled(
                        format!("[{}] ", st.symbol()),
                        Style::default()
                            .fg(badge_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("{} - {}", song.display_artist(), song.title),
                        title_style,
                    ),
                    Span::styled(
                        format!("  {}", song.display_duration()),
                        Style::default().fg(theme::TEXT_MUTED),
                    ),
                ];
                if !suffix.is_empty() {
                    line_spans.push(Span::styled(suffix, Style::default().fg(badge_color)));
                }
                ListItem::new(Line::from(line_spans))
            })
            .collect()
    };

    let songs_list = List::new(song_items)
        .block(
            Block::default()
                .title(Span::styled(
                    song_panel_title,
                    theme::title_style(right_active),
                ))
                .borders(Borders::ALL)
                .border_style(theme::border_style(right_active)),
        )
        .highlight_style(theme::selected_row_style())
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(songs_list, right_split[0], &mut state.source_songs_state);

    // Mini inspector
    let detail_lines = if let Some(song) = state.selected_source_song() {
        let st = song.status();
        let file_info = song
            .audio_path
            .as_deref()
            .unwrap_or(lang.pick("Sin descargar en disco", "Not downloaded on disk"));
        let err_line = if let Some(ref err) = song.last_error {
            Line::from(vec![
                Span::styled(" Error: ", Style::default().fg(theme::STATUS_EXCLUDED)),
                Span::styled(
                    truncate_str(err, 72),
                    Style::default().fg(theme::STATUS_EXCLUDED),
                ),
            ])
        } else {
            Line::from(vec![
                Span::styled(
                    lang.pick(" Archivo: ", " File: "),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
                Span::styled(
                    shorten_path(file_info, 68),
                    Style::default().fg(theme::TEXT_PRIMARY),
                ),
            ])
        };

        vec![
            Line::from(vec![
                Span::styled(
                    lang.pick(" Artista: ", " Artist: "),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
                Span::styled(
                    song.display_artist(),
                    Style::default().fg(theme::ACCENT_LIGHT),
                ),
                Span::styled(
                    lang.pick("  ·  Álbum: ", "  ·  Album: "),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
                Span::styled(song.display_album(), Style::default().fg(theme::TEXT_PRIMARY)),
                Span::styled(
                    lang.pick("  ·  Estado: ", "  ·  Status: "),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
                Span::styled(st.label(lang), Style::default().fg(status_color(st))),
            ]),
            Line::from(vec![
                Span::styled(" ID: ", Style::default().fg(theme::TEXT_MUTED)),
                Span::styled(&song.video_id, Style::default().fg(theme::TEXT_PRIMARY)),
                Span::styled("  ·  URL: ", Style::default().fg(theme::TEXT_MUTED)),
                Span::styled(
                    truncate_str(&song.webpage_url, 52),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
            ]),
            err_line,
        ]
    } else {
        vec![Line::from(Span::styled(
            lang.pick(" Sin canción seleccionada.", " No song selected."),
            Style::default().fg(theme::TEXT_MUTED),
        ))]
    };

    let inspector = Paragraph::new(detail_lines).block(
        Block::default()
            .title(Span::styled(
                lang.pick(" Detalle ", " Details "),
                theme::title_style(false),
            ))
            .borders(Borders::ALL)
            .border_style(theme::border_style(false)),
    );
    frame.render_widget(inspector, right_split[1]);
}

fn render_library_tab(frame: &mut Frame, state: &mut AppState, area: Rect) {
    let lang = state.lang();
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(6)])
        .split(area);

    let search_display = if state.lib_searching {
        format!("{}▏", state.lib_search)
    } else if state.lib_search.is_empty() {
        lang.pick("(pulsa / para buscar)", "(press / to search)")
            .to_string()
    } else {
        state.lib_search.clone()
    };

    let profile_label = state
        .lib_profile_filter
        .map(|p| p.display_name())
        .unwrap_or(lang.pick("Todos", "All"));

    let filter_line = Line::from(vec![
        Span::styled(
            lang.pick(" Buscar (/): ", " Search (/): "),
            Style::default().fg(theme::TEXT_MUTED),
        ),
        Span::styled(
            search_display,
            if state.lib_searching {
                Style::default()
                    .fg(theme::ACCENT_SOFT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::ACCENT_LIGHT)
            },
        ),
        Span::styled(
            lang.pick("   Estado (f): ", "   Status (f): "),
            Style::default().fg(theme::TEXT_MUTED),
        ),
        Span::styled(
            format!("[{}]", state.lib_status_filter.display_name(lang)),
            Style::default()
                .fg(theme::ACCENT_SOFT)
                .bg(theme::SELECTION_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            lang.pick("   Perfil (t): ", "   Profile (t): "),
            Style::default().fg(theme::TEXT_MUTED),
        ),
        Span::styled(
            format!("[{profile_label}]"),
            Style::default()
                .fg(theme::ACCENT_SOFT)
                .bg(theme::SELECTION_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "   {}: {}",
                lang.pick("Mostrando", "Showing"),
                state.lib_songs.len()
            ),
            Style::default().fg(theme::TEXT_MUTED),
        ),
    ]);

    let bar = Paragraph::new(filter_line).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(theme::border_style(state.lib_searching)),
    );
    frame.render_widget(bar, vert[0]);

    let header = Row::new([
        Cell::from("St"),
        Cell::from(lang.pick("Tipo", "Type")),
        Cell::from(lang.pick("Artista", "Artist")),
        Cell::from(lang.pick("Título", "Title")),
        Cell::from(lang.pick("Álbum / Enlace", "Album / Link")),
        Cell::from("Dur."),
        Cell::from(lang.pick("Estado", "Status")),
    ])
    .style(
        Style::default()
            .fg(theme::ACCENT_LIGHT)
            .add_modifier(Modifier::BOLD),
    );

    let rows: Vec<Row> = state
        .lib_songs
        .iter()
        .map(|item| {
            let st = item.song.status();
            let st_color = status_color(st);
            let title_style = if st.is_excluded() {
                Style::default()
                    .fg(theme::TEXT_MUTED)
                    .add_modifier(Modifier::CROSSED_OUT)
            } else {
                Style::default().fg(theme::TEXT_PRIMARY)
            };
            let album_or_src = item
                .song
                .album
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&item.source_name);

            Row::new([
                Cell::from(st.symbol()).style(
                    Style::default()
                        .fg(st_color)
                        .add_modifier(Modifier::BOLD),
                ),
                Cell::from(item.profile.short_tag()).style(
                    Style::default()
                        .fg(profile_color(item.profile))
                        .add_modifier(Modifier::BOLD),
                ),
                Cell::from(truncate_str(item.song.display_artist(), 20))
                    .style(Style::default().fg(theme::TEXT_PRIMARY)),
                Cell::from(truncate_str(&item.song.title, 34)).style(title_style),
                Cell::from(truncate_str(album_or_src, 22))
                    .style(Style::default().fg(theme::TEXT_MUTED)),
                Cell::from(item.song.display_duration())
                    .style(Style::default().fg(theme::TEXT_MUTED)),
                Cell::from(st.label(lang)).style(Style::default().fg(st_color)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(3),
            Constraint::Length(5),
            Constraint::Percentage(19),
            Constraint::Percentage(32),
            Constraint::Percentage(20),
            Constraint::Length(7),
            Constraint::Length(24),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .title(Span::styled(
                lang.pick(
                    " BIBLIOTECA GLOBAL (excluidas siempre visibles) ",
                    " GLOBAL LIBRARY (excluded tracks always visible) ",
                ),
                theme::title_style(true),
            ))
            .borders(Borders::ALL)
            .border_style(theme::border_style(true)),
    )
    .row_highlight_style(theme::selected_row_style())
    .highlight_symbol("▸ ");

    frame.render_stateful_widget(table, vert[1], &mut state.lib_table_state);
}

fn render_activity_tab(frame: &mut Frame, state: &AppState, area: Rect) {
    let lang = state.lang();
    let worker_rows = (state.settings.concurrency as u16).max(1) + 2;
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(worker_rows),
            Constraint::Min(6),
        ])
        .split(area);

    // Overall progress gauge
    let ratio = if state.sync_total > 0 {
        (state.sync_completed as f64 / state.sync_total as f64).clamp(0.0, 1.0)
    } else if state.sync_running {
        0.0
    } else {
        1.0
    };
    let label = if state.sync_running {
        format!(
            "{} {} ({}/{})",
            state.spinner_char(),
            if state.sync_phase.is_empty() {
                lang.pick("Sincronizando...", "Syncing...")
            } else {
                &state.sync_phase
            },
            state.sync_completed,
            state.sync_total
        )
    } else {
        lang.pick(
            "Sin sincronización activa — pulsa 's' para sincronizar todos los enlaces",
            "No active sync — press 's' to sync all links",
        )
        .to_string()
    };

    let gauge = Gauge::default()
        .block(
            Block::default()
                .title(Span::styled(
                    lang.pick(" PROGRESO DE SINCRONIZACIÓN ", " SYNC PROGRESS "),
                    theme::title_style(state.sync_running),
                ))
                .borders(Borders::ALL)
                .border_style(theme::border_style(state.sync_running)),
        )
        .gauge_style(
            Style::default()
                .fg(theme::ACCENT)
                .bg(theme::SELECTION_BG)
                .add_modifier(Modifier::BOLD),
        )
        .ratio(ratio)
        .label(Span::styled(label, Style::default().fg(theme::ACCENT_SOFT)));
    frame.render_widget(gauge, vert[0]);

    // Concurrent worker slots
    let mut worker_lines = Vec::new();
    let slots = state.settings.concurrency as usize;
    for idx in 0..slots {
        let active_label = state.worker_slots.get(idx).and_then(|s| s.as_deref());
        let line = match active_label {
            Some(lbl) => Line::from(vec![
                Span::styled(
                    format!(" Worker {} {} ", idx + 1, state.spinner_char()),
                    Style::default()
                        .fg(theme::ACCENT_LIGHT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(lbl, Style::default().fg(theme::TEXT_PRIMARY)),
            ]),
            None => Line::from(vec![
                Span::styled(
                    format!(" Worker {}   ", idx + 1),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
                Span::styled(
                    lang.pick("Inactivo", "Idle"),
                    Style::default().fg(theme::BORDER_INACTIVE),
                ),
            ]),
        };
        worker_lines.push(line);
    }

    let workers_widget = Paragraph::new(worker_lines).block(
        Block::default()
            .title(Span::styled(
                format!(
                    " {} ({}/{MAX_CONCURRENCY}) ",
                    lang.pick("WORKERS CONCURRENTES", "CONCURRENT WORKERS"),
                    state.settings.concurrency
                ),
                theme::title_style(false),
            ))
            .borders(Borders::ALL)
            .border_style(theme::border_style(false)),
    );
    frame.render_widget(workers_widget, vert[1]);

    // Logs panel
    let filtered_logs: Vec<_> = state
        .logs
        .iter()
        .filter(|e| !state.logs_only_errors || e.level.is_error_or_warn())
        .collect();

    let inner_height = vert[2].height.saturating_sub(2) as usize;
    let total = filtered_logs.len();
    let end = if state.logs_auto_follow || total == 0 {
        total
    } else {
        (state.logs_scroll + 1).min(total)
    };
    let start = end.saturating_sub(inner_height.max(1));

    let log_lines: Vec<Line> = if filtered_logs.is_empty() {
        vec![Line::from(Span::styled(
            lang.pick(" Sin eventos registrados todavía.", " No events recorded yet."),
            Style::default().fg(theme::TEXT_MUTED),
        ))]
    } else {
        filtered_logs[start..end]
            .iter()
            .map(|entry| {
                let lvl_color = match entry.level {
                    LogLevel::Info => theme::STATUS_INFO,
                    LogLevel::Ok => theme::STATUS_OK,
                    LogLevel::Down => theme::ACCENT,
                    LogLevel::Del => theme::STATUS_PENDING,
                    LogLevel::Warn => theme::STATUS_PENDING,
                    LogLevel::Error => theme::STATUS_EXCLUDED,
                };
                let short_ts = entry
                    .timestamp
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or(&entry.timestamp);
                Line::from(vec![
                    Span::styled(format!(" {short_ts} "), Style::default().fg(theme::TEXT_MUTED)),
                    Span::styled(
                        format!("[{}] ", entry.level.tag()),
                        Style::default().fg(lvl_color).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(&entry.message, Style::default().fg(theme::TEXT_PRIMARY)),
                ])
            })
            .collect()
    };

    let logs_title = format!(
        " LOGS ({}{}) · {} ",
        filtered_logs.len(),
        if state.logs_only_errors {
            lang.pick(" · SOLO ERRORES", " · ERRORS ONLY")
        } else {
            ""
        },
        shorten_path(&state.log_path.to_string_lossy(), 36)
    );
    let logs_widget = Paragraph::new(log_lines)
        .block(
            Block::default()
                .title(Span::styled(logs_title, theme::title_style(true)))
                .borders(Borders::ALL)
                .border_style(theme::border_style(true)),
        )
        .wrap(Wrap { trim: false });
    frame.render_widget(logs_widget, vert[2]);
}

fn render_config_tab(frame: &mut Frame, state: &AppState, area: Rect) {
    let lang = state.lang();
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(11), Constraint::Min(10)])
        .split(area);

    // Editable settings stored in SQLite
    let dir_origin = if state.cli_dir_override.is_some() {
        lang.pick(" (override --dir)", " (--dir override)")
    } else if state.settings.music_dir.is_some() {
        lang.pick(" (en BD)", " (in DB)")
    } else {
        lang.pick(" (por defecto ./music)", " (default ./music)")
    };
    let ip_origin = if state.cli_ip_override.is_some() {
        lang.pick(" (override --ip-mode)", " (--ip-mode override)")
    } else {
        lang.pick(" (en BD)", " (in DB)")
    };

    let rows = [
        (
            lang.pick("Carpeta de descargas", "Download folder"),
            format!("{}{}", state.effective_music_dir().display(), dir_origin),
            lang.pick("[Enter: Editar]", "[Enter: Edit]"),
        ),
        (
            lang.pick("Descargas concurrentes", "Concurrent downloads"),
            format!(
                "{} worker(s)  ({} {MIN_CONCURRENCY}..={MAX_CONCURRENCY})",
                state.settings.concurrency,
                lang.pick("rango", "range")
            ),
            lang.pick("[←/→ o Enter: Cambiar]", "[←/→ or Enter: Change]"),
        ),
        (
            lang.pick("Modo de red (IP)", "Network mode (IP)"),
            format!(
                "{}{}",
                state.effective_ip_mode().display_name(lang),
                ip_origin
            ),
            lang.pick("[←/→ o Enter: Cambiar]", "[←/→ or Enter: Change]"),
        ),
        (
            lang.pick("Idioma", "Language"),
            state.settings.language.display_name(lang),
            lang.pick("[←/→ o Enter: Cambiar]", "[←/→ or Enter: Change]"),
        ),
        (
            lang.pick("Limpiar carpetas vacías", "Clean empty folders"),
            if state.settings.clean_empty_dirs {
                lang.pick("Sí", "Yes").to_string()
            } else {
                "No".to_string()
            },
            lang.pick("[Space/Enter: Alternar]", "[Space/Enter: Toggle]"),
        ),
        (
            lang.pick("Servicio programado (systemd)", "Scheduled service (systemd)"),
            match &state.service_status {
                Some(st) if st.active => {
                    let scope_tag = match (st.scope, st.run_as_user.as_deref()) {
                        (ServiceScope::System, Some(u)) => {
                            format!("{} · {u}", st.scope.display_name(lang))
                        }
                        _ => st.scope.display_name(lang).to_string(),
                    };
                    format!(
                        "{} ({scope_tag}) · {}",
                        lang.pick("ACTIVO", "ACTIVE"),
                        st.schedule
                            .as_deref()
                            .unwrap_or(lang.pick("programado", "scheduled"))
                    )
                }
                Some(st) if st.installed => format!(
                    "{} ({})",
                    lang.pick("Instalado pero inactivo", "Installed but inactive"),
                    st.scope.display_name(lang)
                ),
                _ => lang.pick("No instalado", "Not installed").to_string(),
            },
            lang.pick("[i: Instalar/Editar · u: Quitar]", "[i: Install/Edit · u: Remove]"),
        ),
        (
            lang.pick("Integración de escritorio", "Desktop integration"),
            if state.desktop_installed {
                lang.pick(
                    "Instalado (.desktop + iconos hicolor)",
                    "Installed (.desktop + hicolor icons)",
                )
                .to_string()
            } else {
                lang.pick("No instalado", "Not installed").to_string()
            },
            lang.pick("[D: Instalar · U: Quitar]", "[D: Install · U: Remove]"),
        ),
    ];

    let items: Vec<ListItem> = rows
        .iter()
        .enumerate()
        .map(|(idx, (k, v, hint))| {
            let selected = idx == state.config_selected;
            let style = if selected {
                theme::selected_row_style()
            } else {
                Style::default().fg(theme::TEXT_PRIMARY)
            };
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {:<30}: ", k),
                    if selected {
                        style
                    } else {
                        Style::default().fg(theme::ACCENT_LIGHT)
                    },
                ),
                Span::styled(format!("{:<42} ", v), style),
                Span::styled(*hint, Style::default().fg(theme::TEXT_MUTED)),
            ]))
        })
        .collect();

    let mut list_state = ListState::default();
    list_state.select(Some(state.config_selected));
    let settings_list = List::new(items)
        .block(
            Block::default()
                .title(Span::styled(
                    lang.pick(
                        " AJUSTES GUARDADOS EN BASE DE DATOS E INTEGRACIÓN ",
                        " DATABASE SETTINGS & SYSTEM INTEGRATION ",
                    ),
                    theme::title_style(true),
                ))
                .borders(Borders::ALL)
                .border_style(theme::border_style(true)),
        )
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(settings_list, vert[0], &mut list_state);

    // Environment & profiles overview
    let ytdlp_line = if state.ytdlp_dep.found {
        let ver = state.ytdlp_dep.version.as_deref().unwrap_or("OK");
        Span::styled(
            format!(
                "OK · {} ({ver})",
                state
                    .ytdlp_dep
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
            Style::default().fg(theme::STATUS_OK),
        )
    } else {
        Span::styled(
            lang.pick(
                "NO ENCONTRADO en PATH (instalar: pip install --user -U yt-dlp)",
                "NOT FOUND in PATH (install: pip install --user -U yt-dlp)",
            ),
            Style::default().fg(theme::STATUS_EXCLUDED),
        )
    };

    let ffmpeg_line = if state.ffmpeg_dep.found {
        Span::styled(
            format!(
                "OK · {}",
                state
                    .ffmpeg_dep
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            ),
            Style::default().fg(theme::STATUS_OK),
        )
    } else {
        Span::styled(
            lang.pick(
                "NO ENCONTRADO (necesario para opus + thumbnails)",
                "NOT FOUND (required for opus + thumbnails)",
            ),
            Style::default().fg(theme::STATUS_PENDING),
        )
    };

    let next_run_text = state
        .service_status
        .as_ref()
        .and_then(|s| s.next_run.as_deref())
        .unwrap_or("—");

    let info_lines = vec![
        Line::from(vec![
            Span::styled(
                lang.pick(" Base de datos : ", " Database      : "),
                Style::default().fg(theme::TEXT_MUTED),
            ),
            Span::styled(
                state.db_path.display().to_string(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                lang.pick(" Archivo logs  : ", " Log file      : "),
                Style::default().fg(theme::TEXT_MUTED),
            ),
            Span::styled(
                state.log_path.display().to_string(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled(" yt-dlp        : ", Style::default().fg(theme::TEXT_MUTED)),
            ytdlp_line,
        ]),
        Line::from(vec![
            Span::styled(" ffmpeg        : ", Style::default().fg(theme::TEXT_MUTED)),
            ffmpeg_line,
        ]),
        Line::from(vec![
            Span::styled(
                lang.pick(" Próxima sync  : ", " Next sync     : "),
                Style::default().fg(theme::TEXT_MUTED),
            ),
            Span::styled(next_run_text, Style::default().fg(theme::ACCENT_LIGHT)),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            lang.pick(
                " PERFILES DE DESCARGA (opus + metadata + cover jpg)",
                " DOWNLOAD PROFILES (opus + metadata + cover jpg)",
            ),
            Style::default()
                .fg(theme::ACCENT_LIGHT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("   [ALB] Album       → ", Style::default().fg(theme::PROFILE_ALBUM)),
            Span::styled(
                ProfileKind::Album.audio_template(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled("   [SGL] Single      → ", Style::default().fg(theme::PROFILE_SINGLE)),
            Span::styled(
                ProfileKind::Single.audio_template(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled("   [MIX] Mix         → ", Style::default().fg(theme::PROFILE_MIX)),
            Span::styled(
                ProfileKind::Mix.audio_template(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                "   [DSC] Discography → ",
                Style::default().fg(theme::PROFILE_DISCOGRAPHY),
            ),
            Span::styled(
                ProfileKind::Discography.audio_template(),
                Style::default().fg(theme::TEXT_PRIMARY),
            ),
        ]),
    ];

    let info_panel = Paragraph::new(info_lines).block(
        Block::default()
            .title(Span::styled(
                lang.pick(
                    " ENTORNO, DEPENDENCIAS Y PERFILES (r: Re-verificar) ",
                    " ENVIRONMENT, DEPENDENCIES & PROFILES (r: Re-check) ",
                ),
                theme::title_style(false),
            ))
            .borders(Borders::ALL)
            .border_style(theme::border_style(false)),
    );
    frame.render_widget(info_panel, vert[1]);
}

fn render_footer(frame: &mut Frame, state: &AppState, area: Rect) {
    let lang = state.lang();
    let status_span = if state.sync_running {
        Span::styled(
            format!(
                " {} {} ({}/{}) · {} ",
                state.spinner_char(),
                lang.pick("Sync en curso", "Sync running"),
                state.sync_completed,
                state.sync_total,
                state.sync_phase
            ),
            Style::default()
                .fg(theme::ACCENT_LIGHT)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!(" ● {} ", state.status_message),
            Style::default().fg(if state.status_is_error {
                theme::STATUS_EXCLUDED
            } else {
                theme::TEXT_MUTED
            }),
        )
    };

    let hints = match state.tab {
        ActiveTab::Sources => match state.sources_focus {
            SourcesPaneFocus::SourceList => lang.pick(
                "Tab:Canciones  a:Agregar  s:Sync todo  S:Sync enlace  d:Borrar  t:Tipo  /:Buscar  ?:Ayuda  q:Salir",
                "Tab:Songs  a:Add  s:Sync all  S:Sync link  d:Delete  t:Type  /:Search  ?:Help  q:Quit",
            ),
            SourcesPaneFocus::SongList => lang.pick(
                "Tab:Enlaces  Space:Excluir/Incluir  x:Borrar ya  s:Sync todo  S:Sync enlace  ?:Ayuda  q:Salir",
                "Tab:Links  Space:Exclude/Include  x:Delete now  s:Sync all  S:Sync link  ?:Help  q:Quit",
            ),
        },
        ActiveTab::Library => lang.pick(
            "/:Buscar  f:Estado  t:Perfil  Space:Excluir/Incluir  x:Borrar ya  Enter:Ir al enlace  s:Sync  ?:Ayuda  q:Salir",
            "/:Search  f:Status  t:Profile  Space:Exclude/Include  x:Delete now  Enter:Jump to link  s:Sync  ?:Help  q:Quit",
        ),
        ActiveTab::Activity => lang.pick(
            "s:Sync todo  c:Cancelar  e:Solo errores  ↑/↓:Desplazar  g/G:Inicio/Fin  l:Limpiar vista  ?:Ayuda  q:Salir",
            "s:Sync all  c:Cancel  e:Errors only  ↑/↓:Scroll  g/G:Top/Bottom  l:Clear view  ?:Help  q:Quit",
        ),
        ActiveTab::Config => lang.pick(
            "↑/↓:Mover  Enter/←/→:Editar  i:Timer systemd  u:Quitar timer  D/U:Desktop  r:Re-verificar  ?:Ayuda  q:Salir",
            "↑/↓:Move  Enter/←/→:Edit  i:systemd timer  u:Remove timer  D/U:Desktop  r:Re-check  ?:Help  q:Quit",
        ),
    };

    let footer = Paragraph::new(vec![
        Line::from(status_span),
        Line::from(Span::styled(
            format!(" {hints}"),
            Style::default().fg(theme::ACCENT_LIGHT),
        )),
    ])
    .block(
        Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(theme::ACCENT_DIM)),
    );
    frame.render_widget(footer, area);
}

fn render_modal(frame: &mut Frame, state: &AppState, modal: &Modal) {
    let lang = state.lang();
    match modal {
        Modal::AddSourceForm {
            profile,
            url,
            name,
            focused,
            error,
        } => {
            let area = centered_rect(76, 17, frame.area());
            frame.render_widget(Clear, area);

            let outer = Block::default()
                .title(Span::styled(
                    lang.pick(
                        " Agregar nuevo enlace (Paso 1/2) ",
                        " Add new link (Step 1/2) ",
                    ),
                    theme::title_style(true),
                ))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme::ACCENT))
                .style(Style::default().bg(theme::MODAL_BG));
            let inner_area = outer.inner(area);
            frame.render_widget(outer, area);

            let sections = Layout::default()
                .direction(Direction::Vertical)
                .margin(1)
                .constraints([
                    Constraint::Length(3), // 1. Profile selector
                    Constraint::Length(3), // 2. URL input
                    Constraint::Length(3), // 3. Name input
                    Constraint::Length(2), // Info / Error line
                    Constraint::Length(2), // Key hints
                ])
                .split(inner_area);

            // 1. Profile box
            let prof_active = *focused == AddFormField::Profile;
            let mut profile_spans = vec![Span::raw(" ")];
            for p in ProfileKind::ALL {
                let sel = *profile == p;
                let marker = if sel { "●" } else { "○" };
                let style = if sel && prof_active {
                    Style::default()
                        .fg(theme::ACCENT_SOFT)
                        .bg(theme::SELECTION_BG)
                        .add_modifier(Modifier::BOLD)
                } else if sel {
                    Style::default()
                        .fg(theme::TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme::TEXT_MUTED)
                };
                profile_spans.push(Span::styled(
                    format!(" ({marker}) {} ", p.display_name()),
                    style,
                ));
                profile_spans.push(Span::raw(" "));
            }
            let prof_title = if prof_active {
                lang.pick(" ▸ 1. Tipo (usa ←/→ o Espacio) ", " ▸ 1. Type (use ←/→ or Space) ")
            } else {
                lang.pick("   1. Tipo ", "   1. Type ")
            };
            let prof_widget = Paragraph::new(Line::from(profile_spans))
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(prof_title, theme::title_style(prof_active)))
                        .borders(Borders::ALL)
                        .border_style(theme::border_style(prof_active)),
                );
            frame.render_widget(prof_widget, sections[0]);

            // 2. URL box
            let url_active = *focused == AddFormField::Url;
            let url_title = if url_active {
                lang.pick(
                    " ▸ 2. Enlace / URL (pega o escribe aquí) ",
                    " ▸ 2. Link / URL (paste or type here) ",
                )
            } else {
                lang.pick("   2. Enlace / URL ", "   2. Link / URL ")
            };
            let url_line = if url.is_empty() && !url_active {
                Line::from(Span::styled(
                    lang.pick(
                        " https://music.youtube.com/playlist?list=... o /@artista",
                        " https://music.youtube.com/playlist?list=... or /@artist",
                    ),
                    Style::default().fg(theme::BORDER_INACTIVE),
                ))
            } else if url_active {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(url, Style::default().fg(theme::ACCENT_SOFT)),
                    Span::styled("▏", Style::default().fg(theme::ACCENT)),
                ])
            } else {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(url, Style::default().fg(theme::TEXT_PRIMARY)),
                ])
            };
            let url_widget = Paragraph::new(url_line)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(url_title, theme::title_style(url_active)))
                        .borders(Borders::ALL)
                        .border_style(theme::border_style(url_active)),
                );
            frame.render_widget(url_widget, sections[1]);

            // 3. Name box
            let name_active = *focused == AddFormField::Name;
            let name_title = if name_active {
                lang.pick(
                    " ▸ 3. Nombre personalizado (opcional) ",
                    " ▸ 3. Custom name (optional) ",
                )
            } else {
                lang.pick("   3. Nombre (opcional) ", "   3. Name (optional) ")
            };
            let name_line = if name.is_empty() && !name_active {
                Line::from(Span::styled(
                    lang.pick(
                        " (opcional — se autodetecta desde yt-dlp)",
                        " (optional — auto-detected from yt-dlp)",
                    ),
                    Style::default().fg(theme::BORDER_INACTIVE),
                ))
            } else if name_active {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(name, Style::default().fg(theme::ACCENT_SOFT)),
                    Span::styled("▏", Style::default().fg(theme::ACCENT)),
                ])
            } else {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(name, Style::default().fg(theme::TEXT_PRIMARY)),
                ])
            };
            let name_widget = Paragraph::new(name_line)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(name_title, theme::title_style(name_active)))
                        .borders(Borders::ALL)
                        .border_style(theme::border_style(name_active)),
                );
            frame.render_widget(name_widget, sections[2]);

            // Status / error line
            let info_line = if let Some(err) = error {
                Line::from(Span::styled(
                    format!(" ⚠ {err}"),
                    Style::default().fg(theme::STATUS_EXCLUDED),
                ))
            } else {
                Line::from(Span::styled(
                    lang.pick(
                        " Se validará con yt-dlp antes de guardar y podrás desmarcar elementos.",
                        " Validated with yt-dlp before saving; you can uncheck items next.",
                    ),
                    Style::default().fg(theme::TEXT_MUTED),
                ))
            };
            frame.render_widget(
                Paragraph::new(info_line)
                    .style(Style::default().bg(theme::MODAL_BG))
                    .wrap(Wrap { trim: false }),
                sections[3],
            );

            // Key hints
            let enter_hint = if prof_active && url.trim().is_empty() {
                lang.pick(":Ir a URL   ", ":Go to URL   ")
            } else {
                lang.pick(":Validar   ", ":Validate   ")
            };
            let hints = Paragraph::new(Line::from(vec![
                Span::styled(" ↑/↓/Tab", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Cambiar campo   ", ":Switch field   ")),
                Span::styled("←/→", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Elegir tipo   ", ":Pick type   ")),
                Span::styled("Enter", Style::default().fg(theme::STATUS_OK)),
                Span::raw(enter_hint),
                Span::styled("Esc", Style::default().fg(theme::STATUS_EXCLUDED)),
                Span::raw(lang.pick(":Cancelar", ":Cancel")),
            ]))
            .style(Style::default().bg(theme::MODAL_BG));
            frame.render_widget(hints, sections[4]);
        }

        Modal::AddSourceValidating { profile, url } => {
            let area = centered_rect(64, 7, frame.area());
            frame.render_widget(Clear, area);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        format!(
                            "  {} {} ",
                            state.spinner_char(),
                            lang.pick("Validando enlace con yt-dlp", "Validating link with yt-dlp")
                        ),
                        Style::default()
                            .fg(theme::ACCENT_LIGHT)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("[{}]", profile.display_name()),
                        Style::default().fg(profile_color(*profile)),
                    ),
                ]),
                Line::from(Span::styled(
                    format!("  {}", truncate_str(url, 56)),
                    Style::default().fg(theme::TEXT_MUTED),
                )),
            ];
            let widget = Paragraph::new(lines)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(
                            lang.pick(" Validando enlace ", " Validating link "),
                            theme::title_style(true),
                        ))
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme::ACCENT)),
                );
            frame.render_widget(widget, area);
        }

        Modal::AddSourceChecklist {
            profile,
            name,
            tracks,
            releases,
            excluded,
            selected,
            ..
        } => {
            let area = centered_rect(76, 22, frame.area());
            frame.render_widget(Clear, area);

            let inner = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(8), Constraint::Length(3)])
                .split(area);

            let is_releases = !releases.is_empty();
            let total_items = if is_releases {
                releases.len()
            } else {
                tracks.len()
            };

            let items: Vec<ListItem> = if is_releases {
                releases
                    .iter()
                    .map(|r| {
                        let is_excl = excluded.contains(&r.release_id);
                        let prof_tag = r
                            .release_profile
                            .map(|p| format!("[{}] ", p.short_tag()))
                            .unwrap_or_default();
                        let tag_col = r
                            .release_profile
                            .map(profile_color)
                            .unwrap_or(theme::TEXT_MUTED);
                        if is_excl {
                            ListItem::new(Line::from(vec![
                                Span::styled(
                                    "[✗] ",
                                    Style::default()
                                        .fg(theme::STATUS_EXCLUDED)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(prof_tag, Style::default().fg(tag_col)),
                                Span::styled(
                                    &r.title,
                                    Style::default()
                                        .fg(theme::TEXT_MUTED)
                                        .add_modifier(Modifier::CROSSED_OUT),
                                ),
                                Span::styled(
                                    format!("  ({})", lang.pick("excluido", "excluded")),
                                    Style::default().fg(theme::STATUS_EXCLUDED),
                                ),
                            ]))
                        } else {
                            ListItem::new(Line::from(vec![
                                Span::styled(
                                    "[✓] ",
                                    Style::default()
                                        .fg(theme::STATUS_OK)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    prof_tag,
                                    Style::default().fg(tag_col).add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(&r.title, Style::default().fg(theme::TEXT_PRIMARY)),
                            ]))
                        }
                    })
                    .collect()
            } else {
                tracks
                    .iter()
                    .map(|t| {
                        let is_excl = excluded.contains(&t.video_id);
                        if is_excl {
                            ListItem::new(Line::from(vec![
                                Span::styled(
                                    "[✗] ",
                                    Style::default()
                                        .fg(theme::STATUS_EXCLUDED)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    format!("{} - {}", t.display_artist(), t.title),
                                    Style::default()
                                        .fg(theme::TEXT_MUTED)
                                        .add_modifier(Modifier::CROSSED_OUT),
                                ),
                                Span::styled(
                                    format!(
                                        "  ({})  ({})",
                                        t.display_duration(),
                                        lang.pick("excluida", "excluded")
                                    ),
                                    Style::default().fg(theme::STATUS_EXCLUDED),
                                ),
                            ]))
                        } else {
                            ListItem::new(Line::from(vec![
                                Span::styled(
                                    "[✓] ",
                                    Style::default()
                                        .fg(theme::STATUS_OK)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    format!("{} - {}", t.display_artist(), t.title),
                                    Style::default().fg(theme::TEXT_PRIMARY),
                                ),
                                Span::styled(
                                    format!("  ({})", t.display_duration()),
                                    Style::default().fg(theme::TEXT_MUTED),
                                ),
                            ]))
                        }
                    })
                    .collect()
            };

            let mut list_state = ListState::default();
            list_state.select(Some(*selected));

            let item_kind = if is_releases {
                lang.pick("lanzamientos", "releases")
            } else {
                lang.pick("pistas", "tracks")
            };
            let title = format!(
                " {} 2/2 · {} [{}] ({} {} · {} excl.) ",
                lang.pick("Paso", "Step"),
                truncate_str(name, 28),
                profile.display_name(),
                total_items,
                item_kind,
                excluded.len()
            );
            let list = List::new(items)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(title, theme::title_style(true)))
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme::ACCENT)),
                )
                .highlight_style(theme::selected_row_style())
                .highlight_symbol("▸ ");
            frame.render_stateful_widget(list, inner[0], &mut list_state);

            let footer = Paragraph::new(Line::from(vec![
                Span::styled(" Space", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Excluir  ", ":Exclude  ")),
                Span::styled("a/n", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Todos/Ninguno  ", ":All/None  ")),
                Span::styled("Enter", Style::default().fg(theme::STATUS_OK)),
                Span::raw(lang.pick(":Guardar  ", ":Save  ")),
                Span::styled("s", Style::default().fg(theme::ACCENT)),
                Span::raw(lang.pick(":Guardar y descargar  ", ":Save & download  ")),
                Span::styled("Esc", Style::default().fg(theme::STATUS_EXCLUDED)),
                Span::raw(lang.pick(":Cancelar", ":Cancel")),
            ]))
            .style(Style::default().bg(theme::MODAL_BG))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(theme::ACCENT_DIM)),
            );
            frame.render_widget(footer, inner[1]);
        }

        Modal::ConfirmDeleteSource { preview } => {
            let area = centered_rect(64, 12, frame.area());
            frame.render_widget(Clear, area);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        lang.pick(" Enlace: ", " Link:   "),
                        Style::default().fg(theme::TEXT_MUTED),
                    ),
                    Span::styled(
                        format!(
                            "#{} [{}] {}",
                            preview.source.id,
                            preview.source.profile.display_name(),
                            preview.source.name
                        ),
                        Style::default()
                            .fg(theme::ACCENT_SOFT)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        lang.pick(
                            " • Pistas exclusivas a eliminar: ",
                            " • Orphan tracks to delete: ",
                        ),
                        Style::default().fg(theme::TEXT_PRIMARY),
                    ),
                    Span::styled(
                        format!(
                            "{} ({} {})",
                            preview.orphan_songs,
                            preview.orphan_files_on_disk,
                            lang.pick("con archivos en disco", "with files on disk")
                        ),
                        Style::default().fg(theme::STATUS_EXCLUDED),
                    ),
                ]),
                Line::from(vec![
                    Span::styled(
                        lang.pick(
                            " • Pistas compartidas conservadas: ",
                            " • Shared tracks kept: ",
                        ),
                        Style::default().fg(theme::TEXT_PRIMARY),
                    ),
                    Span::styled(
                        preview.shared_songs_kept.to_string(),
                        Style::default().fg(theme::STATUS_OK),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    lang.pick(
                        " Se borrarán el enlace y los archivos de audio + carátulas del disco.",
                        " Both the link and its local audio + cover files will be deleted.",
                    ),
                    Style::default().fg(theme::STATUS_PENDING),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        lang.pick(" [Enter / y] Confirmar borrado", " [Enter / y] Confirm delete"),
                        Style::default()
                            .fg(theme::STATUS_EXCLUDED)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw("     "),
                    Span::styled(
                        lang.pick("[Esc / n] Cancelar", "[Esc / n] Cancel"),
                        Style::default().fg(theme::TEXT_MUTED),
                    ),
                ]),
            ];
            let widget = Paragraph::new(lines)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(
                            lang.pick(
                                " Confirmar eliminación de enlace ",
                                " Confirm link deletion ",
                            ),
                            Style::default()
                                .fg(theme::STATUS_EXCLUDED)
                                .add_modifier(Modifier::BOLD),
                        ))
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme::STATUS_EXCLUDED)),
                );
            frame.render_widget(widget, area);
        }

        Modal::EditMusicDir { input, error } => {
            render_input_modal(
                frame,
                lang,
                lang.pick(
                    " Carpeta de descargas (se guarda en BD) ",
                    " Download folder (saved in DB) ",
                ),
                lang.pick(
                    "Ruta destino (relativa o absoluta):",
                    "Target path (relative or absolute):",
                ),
                input,
                error.as_deref(),
            );
        }

        Modal::InstallTimer { input, error } => {
            render_input_modal(
                frame,
                lang,
                lang.pick(
                    " Programar timer de systemd (tetusic --sync) ",
                    " Schedule systemd timer (tetusic --sync) ",
                ),
                lang.pick(
                    "Hora diaria (HH:MM, ej. 03:00) o expresión OnCalendar:",
                    "Daily time (HH:MM, e.g. 03:00) or systemd OnCalendar expression:",
                ),
                input,
                error.as_deref(),
            );
        }

        Modal::Help => {
            let area = centered_rect(72, 21, frame.area());
            frame.render_widget(Clear, area);
            let lines = match lang {
                Lang::Es => vec![
                    Line::from(Span::styled(
                        " NAVEGACIÓN GLOBAL",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  1 / 2 / 3 / 4    Cambiar entre Enlaces, Biblioteca, Actividad y Config"),
                    Line::from("  s                Sincronizar todos los enlaces (hilo en segundo plano)"),
                    Line::from("  ? / q            Mostrar esta ayuda / Salir de Tetusic"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " PESTAÑA [1] ENLACES",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  Tab / ← / →      Alternar foco entre lista de Enlaces y Canciones"),
                    Line::from("  a                Agregar enlace (valida con yt-dlp + checklist)"),
                    Line::from("  S                Sincronizar solo el enlace seleccionado"),
                    Line::from("  d                Eliminar enlace seleccionado (y sus archivos)"),
                    Line::from("  Space            Excluir o volver a incluir la canción seleccionada"),
                    Line::from("  x                Excluir y borrar del disco inmediatamente"),
                    Line::from("  t / /            Filtrar por tipo / Buscar"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " PESTAÑA [2] BIBLIOTECA Y [3] ACTIVIDAD",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  f / t / /        Filtrar por estado / perfil / búsqueda global"),
                    Line::from("  Enter            Saltar al enlace de la canción en la pestaña [1]"),
                    Line::from("  c / e / l        Cancelar sync / Solo errores / Limpiar vista log"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " Pulsa Esc, Enter o ? para cerrar",
                        Style::default().fg(theme::TEXT_MUTED),
                    )),
                ],
                Lang::En => vec![
                    Line::from(Span::styled(
                        " GLOBAL NAVIGATION",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  1 / 2 / 3 / 4    Switch between Links, Library, Activity, and Config"),
                    Line::from("  s                Sync all links (background worker thread)"),
                    Line::from("  ? / q            Show this help / Quit Tetusic"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " TAB [1] LINKS",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  Tab / ← / →      Switch focus between Links and Songs panes"),
                    Line::from("  a                Add link (validates with yt-dlp + checklist)"),
                    Line::from("  S                Sync selected link only"),
                    Line::from("  d                Delete selected link (and its files)"),
                    Line::from("  Space            Exclude or re-include selected song"),
                    Line::from("  x                Exclude and delete files immediately"),
                    Line::from("  t / /            Filter by type / Search"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " TAB [2] LIBRARY & [3] ACTIVITY",
                        Style::default().fg(theme::ACCENT_LIGHT).add_modifier(Modifier::BOLD),
                    )),
                    Line::from("  f / t / /        Filter by status / profile / global search"),
                    Line::from("  Enter            Jump to song's link in tab [1]"),
                    Line::from("  c / e / l        Cancel sync / Errors only / Clear log view"),
                    Line::from(""),
                    Line::from(Span::styled(
                        " Press Esc, Enter, or ? to close",
                        Style::default().fg(theme::TEXT_MUTED),
                    )),
                ],
            };
            let widget = Paragraph::new(lines)
                .style(Style::default().bg(theme::MODAL_BG))
                .block(
                    Block::default()
                        .title(Span::styled(
                            lang.pick(" Ayuda · Atajos de teclado ", " Help · Keybindings "),
                            theme::title_style(true),
                        ))
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme::ACCENT)),
                );
            frame.render_widget(widget, area);
        }
    }
}

fn render_input_modal(
    frame: &mut Frame,
    lang: Lang,
    title: &str,
    prompt: &str,
    input: &str,
    error: Option<&str>,
) {
    let area = centered_rect(64, 10, frame.area());
    frame.render_widget(Clear, area);
    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!(" {prompt}"),
            Style::default().fg(theme::TEXT_MUTED),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!(" {input}▏"),
            Style::default()
                .fg(theme::ACCENT_SOFT)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    if let Some(err) = error {
        lines.push(Line::from(Span::styled(
            format!(" ⚠ {err}"),
            Style::default().fg(theme::STATUS_EXCLUDED),
        )));
    }
    lines.push(Line::from(vec![
        Span::styled(" Enter", Style::default().fg(theme::STATUS_OK)),
        Span::raw(lang.pick(":Guardar   ", ":Save   ")),
        Span::styled("Esc", Style::default().fg(theme::STATUS_EXCLUDED)),
        Span::raw(lang.pick(":Cancelar", ":Cancel")),
    ]));

    let widget = Paragraph::new(lines)
        .style(Style::default().bg(theme::MODAL_BG))
        .alignment(Alignment::Left)
        .block(
            Block::default()
                .title(Span::styled(title, theme::title_style(true)))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme::ACCENT)),
        );
    frame.render_widget(widget, area);
}

fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let clamped_h = height.min(area.height.saturating_sub(2)).max(3);
    let top_pad = area.height.saturating_sub(clamped_h) / 2;
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(top_pad),
            Constraint::Length(clamped_h),
            Constraint::Min(0),
        ])
        .split(area);

    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);

    horizontal[1]
}

fn profile_color(p: ProfileKind) -> ratatui::style::Color {
    match p {
        ProfileKind::Album => theme::PROFILE_ALBUM,
        ProfileKind::Single => theme::PROFILE_SINGLE,
        ProfileKind::Mix => theme::PROFILE_MIX,
        ProfileKind::Discography => theme::PROFILE_DISCOGRAPHY,
    }
}

fn status_color(st: SongStatus) -> ratatui::style::Color {
    match st {
        SongStatus::Downloaded => theme::STATUS_OK,
        SongStatus::Pending => theme::STATUS_PENDING,
        SongStatus::Excluded | SongStatus::ExcludedPendingDelete => theme::STATUS_EXCLUDED,
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn shorten_path(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let tail: String = s
        .chars()
        .rev()
        .take(max_chars.saturating_sub(1))
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("…{tail}")
}
