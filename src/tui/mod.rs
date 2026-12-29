pub mod select_cli;
mod state;
mod ui;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::db::Database;
use crate::desktop;
use crate::logger::Logger;
use crate::models::{
    IpMode, LogLevel, MAX_CONCURRENCY, MIN_CONCURRENCY, ProfileKind, SyncEvent, ValidatedSource,
};
use crate::service::{self, InstallServiceOptions, ServiceScope};
use crate::sync::{self, SyncOptions};
use crate::tui::state::{
    ActiveTab, AddFormField, AppState, Modal, SourcesPaneFocus, cycle_profile_filter,
};
use crate::ytdlp;

enum BgMessage {
    Sync(SyncEvent),
    ValidationFinished {
        profile: ProfileKind,
        name_override: String,
        result: Result<ValidatedSource, String>,
    },
}

pub fn run_tui(
    db_path: &Path,
    cli_dir_override: Option<PathBuf>,
    cli_ip_override: Option<IpMode>,
) -> Result<()> {
    let mut db = Database::open(db_path)?;
    let logger = Logger::from_db_path(db_path)?;
    let settings = db.get_settings()?;
    let initial_logs = logger.read_recent(200, false);

    let mut state = AppState::new(
        db_path.to_path_buf(),
        logger.log_path().to_path_buf(),
        cli_dir_override,
        cli_ip_override,
        settings,
        initial_logs,
    );
    reload_all_data(&db, &mut state)?;

    // Ensure terminal is cleanly restored on panic
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        prev_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (bg_tx, bg_rx) = mpsc::channel::<BgMessage>();
    let mut active_cancel: Option<Arc<AtomicBool>> = None;

    let loop_res = run_event_loop(
        &mut terminal,
        &mut db,
        &logger,
        &mut state,
        &bg_tx,
        &bg_rx,
        &mut active_cancel,
    );

    if let Some(cancel) = active_cancel {
        cancel.store(true, Ordering::Relaxed);
    }

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    loop_res
}

fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    db: &mut Database,
    logger: &Logger,
    state: &mut AppState,
    bg_tx: &Sender<BgMessage>,
    bg_rx: &Receiver<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) -> Result<()> {
    loop {
        drain_bg_messages(db, state, bg_rx, active_cancel)?;
        terminal.draw(|frame| ui::draw(frame, state))?;

        if state.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(60))? {
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                handle_key(key, db, logger, state, bg_tx, active_cancel)?;
            }
        } else {
            state.tick_counter = state.tick_counter.wrapping_add(1);
        }
    }
    Ok(())
}

fn drain_bg_messages(
    db: &Database,
    state: &mut AppState,
    bg_rx: &Receiver<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) -> Result<()> {
    let mut needs_reload = false;
    while let Ok(msg) = bg_rx.try_recv() {
        match msg {
            BgMessage::Sync(ev) => match ev {
                SyncEvent::Log(entry) => state.push_log(entry),
                SyncEvent::Phase(phase) => state.sync_phase = phase,
                SyncEvent::Progress { completed, total } => {
                    state.sync_completed = completed;
                    state.sync_total = total;
                }
                SyncEvent::WorkerUpdate { slot, label } => {
                    if slot >= state.worker_slots.len() {
                        state.worker_slots.resize(slot + 1, None);
                    }
                    state.worker_slots[slot] = label;
                }
                SyncEvent::DataChanged => {
                    needs_reload = true;
                }
                SyncEvent::Finished(summary) => {
                    state.sync_running = false;
                    *active_cancel = None;
                    state.worker_slots.fill(None);
                    let msg = format!(
                        "Sync terminado{}: {} descargadas, {} existentes, {} borradas, {} errores.",
                        if summary.cancelled { " (cancelado)" } else { "" },
                        summary.downloaded,
                        summary.already_present,
                        summary.deleted_excluded,
                        summary.errors
                    );
                    state.set_status(msg, summary.errors > 0);
                    needs_reload = true;
                }
                SyncEvent::Failed(err) => {
                    state.sync_running = false;
                    *active_cancel = None;
                    state.worker_slots.fill(None);
                    state.set_status(format!("Error en sync: {err}"), true);
                }
            },
            BgMessage::ValidationFinished {
                profile,
                name_override,
                result,
            } => {
                if matches!(state.modal, Some(Modal::AddSourceValidating { .. })) {
                    match result {
                        Ok(validated) => {
                            let final_name = if name_override.trim().is_empty() {
                                validated.title
                            } else {
                                name_override.trim().to_string()
                            };
                            state.modal = Some(Modal::AddSourceChecklist {
                                profile,
                                url: validated.url,
                                name: final_name,
                                tracks: validated.tracks,
                                releases: validated.releases,
                                excluded: HashSet::new(),
                                selected: 0,
                            });
                        }
                        Err(err) => {
                            let prev_url = match &state.modal {
                                Some(Modal::AddSourceValidating { url, .. }) => url.clone(),
                                _ => String::new(),
                            };
                            state.modal = Some(Modal::AddSourceForm {
                                profile,
                                url: prev_url,
                                name: name_override,
                                focused: AddFormField::Url,
                                error: Some(err),
                            });
                        }
                    }
                }
            }
        }
    }

    if needs_reload {
        reload_all_data(db, state)?;
    }
    Ok(())
}

fn reload_all_data(db: &Database, state: &mut AppState) -> Result<()> {
    state.settings = db.get_settings()?;
    if state.worker_slots.len() != state.settings.concurrency as usize && !state.sync_running {
        state.worker_slots = vec![None; state.settings.concurrency as usize];
    }
    state.counts = db.global_counts()?;
    state.sources = db.list_sources(None)?;
    state.clamp_selections();
    reload_selected_source_songs(db, state)?;
    reload_library_songs(db, state)?;
    Ok(())
}

fn reload_selected_source_songs(db: &Database, state: &mut AppState) -> Result<()> {
    if let Some(src_id) = state.selected_source().map(|s| s.source.id) {
        state.current_source_songs = db.list_songs_for_source(src_id)?;
    } else {
        state.current_source_songs.clear();
    }
    state.clamp_selections();
    Ok(())
}

fn reload_library_songs(db: &Database, state: &mut AppState) -> Result<()> {
    state.lib_songs = db.list_all_songs(
        None,
        state.lib_profile_filter,
        state.lib_status_filter,
        Some(&state.lib_search),
    )?;
    state.clamp_selections();
    Ok(())
}

fn handle_key(
    key: KeyEvent,
    db: &mut Database,
    logger: &Logger,
    state: &mut AppState,
    bg_tx: &Sender<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) -> Result<()> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        state.should_quit = true;
        return Ok(());
    }

    if state.modal.is_some() {
        return handle_modal_key(key, db, logger, state, bg_tx, active_cancel);
    }

    // Active search bars consume typing first
    if state.tab == ActiveTab::Sources && state.sources_searching {
        return handle_sources_search_key(key, db, state);
    }
    if state.tab == ActiveTab::Library && state.lib_searching {
        return handle_library_search_key(key, db, state);
    }

    // Global keys
    match key.code {
        KeyCode::Char('q') => {
            state.should_quit = true;
            return Ok(());
        }
        KeyCode::Char('?') => {
            state.modal = Some(Modal::Help);
            return Ok(());
        }
        KeyCode::Char(c @ '1'..='4') => {
            if let Some(tab) = ActiveTab::from_digit(c) {
                state.tab = tab;
                if tab == ActiveTab::Config {
                    state.refresh_env_status();
                }
            }
            return Ok(());
        }
        KeyCode::Char('s') => {
            start_background_sync(None, logger, state, bg_tx, active_cancel);
            return Ok(());
        }
        _ => {}
    }

    match state.tab {
        ActiveTab::Sources => {
            handle_sources_tab_key(key, db, logger, state, bg_tx, active_cancel)?;
        }
        ActiveTab::Library => {
            handle_library_tab_key(key, db, logger, state)?;
        }
        ActiveTab::Activity => {
            handle_activity_tab_key(key, state, active_cancel);
        }
        ActiveTab::Config => {
            handle_config_tab_key(key, db, logger, state)?;
        }
    }
    Ok(())
}

fn handle_sources_search_key(key: KeyEvent, db: &Database, state: &mut AppState) -> Result<()> {
    match key.code {
        KeyCode::Esc => {
            state.sources_search.clear();
            state.sources_searching = false;
            state.clamp_selections();
            reload_selected_source_songs(db, state)?;
        }
        KeyCode::Enter => {
            state.sources_searching = false;
        }
        KeyCode::Backspace => {
            state.sources_search.pop();
            state.clamp_selections();
            reload_selected_source_songs(db, state)?;
        }
        KeyCode::Char(c) => {
            state.sources_search.push(c);
            state.clamp_selections();
            reload_selected_source_songs(db, state)?;
        }
        _ => {}
    }
    Ok(())
}

fn handle_library_search_key(key: KeyEvent, db: &Database, state: &mut AppState) -> Result<()> {
    match key.code {
        KeyCode::Esc => {
            state.lib_search.clear();
            state.lib_searching = false;
            reload_library_songs(db, state)?;
        }
        KeyCode::Enter => {
            state.lib_searching = false;
        }
        KeyCode::Backspace => {
            state.lib_search.pop();
            reload_library_songs(db, state)?;
        }
        KeyCode::Char(c) => {
            state.lib_search.push(c);
            reload_library_songs(db, state)?;
        }
        _ => {}
    }
    Ok(())
}

fn handle_sources_tab_key(
    key: KeyEvent,
    db: &mut Database,
    logger: &Logger,
    state: &mut AppState,
    bg_tx: &Sender<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) -> Result<()> {
    match key.code {
        KeyCode::Tab => {
            state.sources_focus = match state.sources_focus {
                SourcesPaneFocus::SourceList => SourcesPaneFocus::SongList,
                SourcesPaneFocus::SongList => SourcesPaneFocus::SourceList,
            };
        }
        KeyCode::Left | KeyCode::Char('h') => {
            state.sources_focus = SourcesPaneFocus::SourceList;
        }
        KeyCode::Right | KeyCode::Char('l') | KeyCode::Enter => {
            if state.sources_focus == SourcesPaneFocus::SourceList
                && !state.current_source_songs.is_empty()
            {
                state.sources_focus = SourcesPaneFocus::SongList;
            }
        }
        KeyCode::Char('/') => {
            state.sources_searching = true;
        }
        KeyCode::Char('t') => {
            state.sources_profile_filter = cycle_profile_filter(state.sources_profile_filter);
            state.clamp_selections();
            reload_selected_source_songs(db, state)?;
        }
        KeyCode::Char('a') => {
            state.modal = Some(Modal::AddSourceForm {
                profile: state.sources_profile_filter.unwrap_or(ProfileKind::Album),
                url: String::new(),
                name: String::new(),
                focused: AddFormField::Profile,
                error: None,
            });
        }
        KeyCode::Char('S') => {
            if let Some(src_id) = state.selected_source().map(|s| s.source.id) {
                start_background_sync(Some(src_id), logger, state, bg_tx, active_cancel);
            } else {
                state.set_status("No hay ningún enlace seleccionado para sincronizar.", true);
            }
        }
        KeyCode::Up | KeyCode::Char('k') => match state.sources_focus {
            SourcesPaneFocus::SourceList => {
                let len = state.filtered_sources().len();
                if len > 0 {
                    let cur = state.sources_state.selected().unwrap_or(0);
                    let next = if cur == 0 { len - 1 } else { cur - 1 };
                    state.sources_state.select(Some(next));
                    reload_selected_source_songs(db, state)?;
                }
            }
            SourcesPaneFocus::SongList => {
                let len = state.current_source_songs.len();
                if len > 0 {
                    let cur = state.source_songs_state.selected().unwrap_or(0);
                    let next = if cur == 0 { len - 1 } else { cur - 1 };
                    state.source_songs_state.select(Some(next));
                }
            }
        },
        KeyCode::Down | KeyCode::Char('j') => match state.sources_focus {
            SourcesPaneFocus::SourceList => {
                let len = state.filtered_sources().len();
                if len > 0 {
                    let cur = state.sources_state.selected().unwrap_or(0);
                    let next = (cur + 1) % len;
                    state.sources_state.select(Some(next));
                    reload_selected_source_songs(db, state)?;
                }
            }
            SourcesPaneFocus::SongList => {
                let len = state.current_source_songs.len();
                if len > 0 {
                    let cur = state.source_songs_state.selected().unwrap_or(0);
                    let next = (cur + 1) % len;
                    state.source_songs_state.select(Some(next));
                }
            }
        },
        KeyCode::Char('d') if state.sources_focus == SourcesPaneFocus::SourceList => {
            if let Some(src_id) = state.selected_source().map(|s| s.source.id) {
                match db.preview_source_deletion(src_id) {
                    Ok(preview) => {
                        state.modal = Some(Modal::ConfirmDeleteSource { preview });
                    }
                    Err(err) => state.set_status(format!("Error: {err}"), true),
                }
            }
        }
        KeyCode::Char(' ') if state.sources_focus == SourcesPaneFocus::SongList => {
            if let Some(vid) = state.selected_source_song().map(|s| s.video_id.clone()) {
                let updated = db.toggle_song_excluded(&vid)?;
                let action = if updated.excluded {
                    "Marcada como excluida (se borrará del disco al sincronizar; 'x' borra ya)"
                } else {
                    "Exclusión removida"
                };
                logger.log(
                    LogLevel::Info,
                    format!("{action}: {} - {}", updated.display_artist(), updated.title),
                );
                state.set_status(format!("{action}: {}", updated.title), false);
                reload_all_data(db, state)?;
            }
        }
        KeyCode::Char('x') if state.sources_focus == SourcesPaneFocus::SongList => {
            if let Some(vid) = state.selected_source_song().map(|s| s.video_id.clone()) {
                let music_dir = state.effective_music_dir();
                let (song, removed) = sync::exclude_and_delete_song_now(
                    db,
                    &vid,
                    &music_dir,
                    state.settings.clean_empty_dirs,
                    logger,
                )?;
                state.set_status(
                    format!(
                        "Excluida y borrada al instante: {} ({removed} archivo(s))",
                        song.title
                    ),
                    false,
                );
                reload_all_data(db, state)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn handle_library_tab_key(
    key: KeyEvent,
    db: &Database,
    logger: &Logger,
    state: &mut AppState,
) -> Result<()> {
    match key.code {
        KeyCode::Char('/') => {
            state.lib_searching = true;
        }
        KeyCode::Char('f') => {
            state.lib_status_filter = state.lib_status_filter.next();
            reload_library_songs(db, state)?;
        }
        KeyCode::Char('t') => {
            state.lib_profile_filter = cycle_profile_filter(state.lib_profile_filter);
            reload_library_songs(db, state)?;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            let len = state.lib_songs.len();
            if len > 0 {
                let cur = state.lib_table_state.selected().unwrap_or(0);
                let next = if cur == 0 { len - 1 } else { cur - 1 };
                state.lib_table_state.select(Some(next));
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            let len = state.lib_songs.len();
            if len > 0 {
                let cur = state.lib_table_state.selected().unwrap_or(0);
                let next = (cur + 1) % len;
                state.lib_table_state.select(Some(next));
            }
        }
        KeyCode::Char(' ') => {
            if let Some(vid) = state.selected_lib_song().map(|s| s.song.video_id.clone()) {
                let updated = db.toggle_song_excluded(&vid)?;
                let msg = if updated.excluded {
                    format!("Marcada como excluida: {}", updated.title)
                } else {
                    format!("Exclusión removida: {}", updated.title)
                };
                logger.log(LogLevel::Info, msg.clone());
                state.set_status(msg, false);
                reload_all_data(db, state)?;
            }
        }
        KeyCode::Char('x') => {
            if let Some(vid) = state.selected_lib_song().map(|s| s.song.video_id.clone()) {
                let music_dir = state.effective_music_dir();
                let (song, removed) = sync::exclude_and_delete_song_now(
                    db,
                    &vid,
                    &music_dir,
                    state.settings.clean_empty_dirs,
                    logger,
                )?;
                state.set_status(
                    format!("Excluida y borrada: {} ({removed} archivo(s))", song.title),
                    false,
                );
                reload_all_data(db, state)?;
            }
        }
        KeyCode::Enter => {
            if let Some((src_id, vid)) = state
                .selected_lib_song()
                .map(|s| (s.source_id, s.song.video_id.clone()))
            {
                state.sources_profile_filter = None;
                state.sources_search.clear();
                if let Some(pos) = state
                    .filtered_sources()
                    .iter()
                    .position(|s| s.source.id == src_id)
                {
                    state.sources_state.select(Some(pos));
                    reload_selected_source_songs(db, state)?;
                    if let Some(spos) = state
                        .current_source_songs
                        .iter()
                        .position(|s| s.video_id == vid)
                    {
                        state.source_songs_state.select(Some(spos));
                    }
                    state.sources_focus = SourcesPaneFocus::SongList;
                    state.tab = ActiveTab::Sources;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn handle_activity_tab_key(
    key: KeyEvent,
    state: &mut AppState,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) {
    let total = state.visible_logs_len();
    match key.code {
        KeyCode::Char('c') => {
            if let Some(cancel) = active_cancel.as_ref() {
                cancel.store(true, Ordering::Relaxed);
                state.set_status("Cancelando sincronización...", false);
            }
        }
        KeyCode::Char('e') => {
            state.logs_only_errors = !state.logs_only_errors;
            state.logs_auto_follow = true;
            state.logs_scroll = state.visible_logs_len().saturating_sub(1);
        }
        KeyCode::Char('l') => {
            state.logs.clear();
            state.logs_scroll = 0;
            state.logs_auto_follow = true;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if total > 0 {
                state.logs_auto_follow = false;
                state.logs_scroll = state.logs_scroll.saturating_sub(1);
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if total > 0 {
                let next = (state.logs_scroll + 1).min(total - 1);
                state.logs_scroll = next;
                if next + 1 >= total {
                    state.logs_auto_follow = true;
                }
            }
        }
        KeyCode::Char('g') => {
            state.logs_auto_follow = false;
            state.logs_scroll = 0;
        }
        KeyCode::Char('G') => {
            state.logs_auto_follow = true;
            state.logs_scroll = total.saturating_sub(1);
        }
        _ => {}
    }
}

fn handle_config_tab_key(
    key: KeyEvent,
    db: &Database,
    logger: &Logger,
    state: &mut AppState,
) -> Result<()> {
    const CONFIG_ROWS: usize = 7;
    let lang = state.lang();
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            state.config_selected = if state.config_selected == 0 {
                CONFIG_ROWS - 1
            } else {
                state.config_selected - 1
            };
        }
        KeyCode::Down | KeyCode::Char('j') => {
            state.config_selected = (state.config_selected + 1) % CONFIG_ROWS;
        }
        KeyCode::Left | KeyCode::Char('h') if state.config_selected == 1 => {
            let next = state.settings.concurrency.saturating_sub(1).max(MIN_CONCURRENCY);
            db.set_concurrency(next)?;
            reload_all_data(db, state)?;
            state.set_status(
                format!("{}: {next}", lang.pick("Concurrencia guardada", "Concurrency saved")),
                false,
            );
        }
        KeyCode::Right | KeyCode::Char('l') if state.config_selected == 1 => {
            let next = (state.settings.concurrency + 1).min(MAX_CONCURRENCY);
            db.set_concurrency(next)?;
            reload_all_data(db, state)?;
            state.set_status(
                format!("{}: {next}", lang.pick("Concurrencia guardada", "Concurrency saved")),
                false,
            );
        }
        KeyCode::Left | KeyCode::Char('h') if state.config_selected == 2 => {
            let next = state.effective_ip_mode().prev();
            db.set_ip_mode(next)?;
            state.cli_ip_override = None;
            reload_all_data(db, state)?;
            state.set_status(
                format!(
                    "{}: {}",
                    lang.pick("Modo IP guardado", "IP mode saved"),
                    next.display_name(lang)
                ),
                false,
            );
        }
        KeyCode::Right | KeyCode::Char('l') if state.config_selected == 2 => {
            let next = state.effective_ip_mode().next();
            db.set_ip_mode(next)?;
            state.cli_ip_override = None;
            reload_all_data(db, state)?;
            state.set_status(
                format!(
                    "{}: {}",
                    lang.pick("Modo IP guardado", "IP mode saved"),
                    next.display_name(lang)
                ),
                false,
            );
        }
        KeyCode::Left | KeyCode::Char('h') if state.config_selected == 3 => {
            let next = state.settings.language.prev();
            db.set_language(next)?;
            reload_all_data(db, state)?;
            let new_lang = state.lang();
            state.set_status(
                format!(
                    "{}: {}",
                    new_lang.pick("Idioma guardado", "Language saved"),
                    next.display_name(new_lang)
                ),
                false,
            );
        }
        KeyCode::Right | KeyCode::Char('l') if state.config_selected == 3 => {
            let next = state.settings.language.next();
            db.set_language(next)?;
            reload_all_data(db, state)?;
            let new_lang = state.lang();
            state.set_status(
                format!(
                    "{}: {}",
                    new_lang.pick("Idioma guardado", "Language saved"),
                    next.display_name(new_lang)
                ),
                false,
            );
        }
        KeyCode::Enter | KeyCode::Char(' ') => match state.config_selected {
            0 => {
                state.modal = Some(Modal::EditMusicDir {
                    input: state.effective_music_dir().to_string_lossy().to_string(),
                    error: None,
                });
            }
            1 => {
                let next = if state.settings.concurrency >= MAX_CONCURRENCY {
                    MIN_CONCURRENCY
                } else {
                    state.settings.concurrency + 1
                };
                db.set_concurrency(next)?;
                reload_all_data(db, state)?;
                state.set_status(
                    format!("{}: {next}", lang.pick("Concurrencia guardada", "Concurrency saved")),
                    false,
                );
            }
            2 => {
                let next = state.effective_ip_mode().next();
                db.set_ip_mode(next)?;
                state.cli_ip_override = None;
                reload_all_data(db, state)?;
                state.set_status(
                    format!(
                        "{}: {}",
                        lang.pick("Modo IP guardado", "IP mode saved"),
                        next.display_name(lang)
                    ),
                    false,
                );
            }
            3 => {
                let next = state.settings.language.next();
                db.set_language(next)?;
                reload_all_data(db, state)?;
                let new_lang = state.lang();
                state.set_status(
                    format!(
                        "{}: {}",
                        new_lang.pick("Idioma guardado", "Language saved"),
                        next.display_name(new_lang)
                    ),
                    false,
                );
            }
            4 => {
                let next = !state.settings.clean_empty_dirs;
                db.set_clean_empty_dirs(next)?;
                reload_all_data(db, state)?;
                state.set_status(
                    format!(
                        "{}: {}",
                        lang.pick("Limpieza de carpetas vacías", "Clean empty folders"),
                        if next {
                            lang.pick("activada", "enabled")
                        } else {
                            lang.pick("desactivada", "disabled")
                        }
                    ),
                    false,
                );
            }
            5 => {
                open_timer_modal(state);
            }
            6 => match desktop::install(false, None) {
                Ok(rep) => {
                    state.refresh_env_status();
                    state.set_status(
                        format!(
                            "{} ({} + {})",
                            lang.pick("Escritorio instalado", "Desktop integration installed"),
                            rep.icons_written,
                            rep.desktop_file.display()
                        ),
                        false,
                    );
                }
                Err(err) => state.set_status(format!("Error: {err}"), true),
            },
            _ => {}
        },
        KeyCode::Char('i') => open_timer_modal(state),
        KeyCode::Char('u') => {
            let is_system_only = state
                .service_status
                .as_ref()
                .is_some_and(|s| s.installed && s.scope == ServiceScope::System);
            if is_system_only {
                state.set_status(
                    lang.pick(
                        "El timer está instalado a nivel de sistema. Quítalo con: sudo tetusic service uninstall --system",
                        "Timer is installed system-wide. Remove it with: sudo tetusic service uninstall --system",
                    ),
                    true,
                );
            } else {
                match service::uninstall_timer(ServiceScope::User) {
                    Ok(()) => {
                        state.refresh_env_status();
                        logger.log(LogLevel::Info, "systemd user timer uninstalled from TUI");
                        state.set_status(
                            lang.pick(
                                "Timer de systemd de usuario desactivado y eliminado.",
                                "systemd user timer disabled and removed.",
                            ),
                            false,
                        );
                    }
                    Err(err) => state.set_status(format!("Error: {err}"), true),
                }
            }
        }
        KeyCode::Char('D') => match desktop::install(false, None) {
            Ok(rep) => {
                state.refresh_env_status();
                state.set_status(
                    format!("Instalado .desktop e iconos ({} archivos).", rep.icons_written),
                    false,
                );
            }
            Err(err) => state.set_status(format!("Error instalando .desktop: {err}"), true),
        },
        KeyCode::Char('U') => match desktop::uninstall(false) {
            Ok(n) => {
                state.refresh_env_status();
                state.set_status(
                    format!("Integración de escritorio eliminada ({n} archivos)."),
                    false,
                );
            }
            Err(err) => state.set_status(format!("Error desinstalando .desktop: {err}"), true),
        },
        KeyCode::Char('r') => {
            state.refresh_env_status();
            state.set_status("Estado de dependencias y entorno actualizado.", false);
        }
        _ => {}
    }
    Ok(())
}

fn open_timer_modal(state: &mut AppState) {
    let default_val = state
        .service_status
        .as_ref()
        .and_then(|s| s.schedule.clone())
        .unwrap_or_else(|| "03:00".to_string());
    state.modal = Some(Modal::InstallTimer {
        input: default_val,
        error: None,
    });
}

fn handle_modal_key(
    key: KeyEvent,
    db: &mut Database,
    logger: &Logger,
    state: &mut AppState,
    bg_tx: &Sender<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) -> Result<()> {
    let Some(mut modal) = state.modal.take() else {
        return Ok(());
    };

    match &mut modal {
        Modal::Help => {
            if matches!(
                key.code,
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') | KeyCode::Char('q')
            ) {
                return Ok(());
            }
            state.modal = Some(modal);
        }

        Modal::AddSourceValidating { .. } => {
            if key.code == KeyCode::Esc {
                state.set_status("Validación cancelada.", false);
                return Ok(());
            }
            state.modal = Some(modal);
        }

        Modal::AddSourceForm {
            profile,
            url,
            name,
            focused,
            error,
        } => match key.code {
            KeyCode::Esc => return Ok(()),
            KeyCode::Tab | KeyCode::Down => {
                *focused = match focused {
                    AddFormField::Profile => AddFormField::Url,
                    AddFormField::Url => AddFormField::Name,
                    AddFormField::Name => AddFormField::Profile,
                };
                state.modal = Some(modal);
            }
            KeyCode::BackTab | KeyCode::Up => {
                *focused = match focused {
                    AddFormField::Profile => AddFormField::Name,
                    AddFormField::Url => AddFormField::Profile,
                    AddFormField::Name => AddFormField::Url,
                };
                state.modal = Some(modal);
            }
            KeyCode::Left if *focused == AddFormField::Profile => {
                *profile = profile.prev();
                state.modal = Some(modal);
            }
            KeyCode::Right | KeyCode::Char(' ') if *focused == AddFormField::Profile => {
                *profile = profile.next();
                state.modal = Some(modal);
            }
            KeyCode::Backspace => {
                match focused {
                    AddFormField::Url => {
                        url.pop();
                    }
                    AddFormField::Name => {
                        name.pop();
                    }
                    AddFormField::Profile => {}
                }
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Char(c) => {
                match focused {
                    AddFormField::Url => url.push(c),
                    AddFormField::Name => name.push(c),
                    AddFormField::Profile => {}
                }
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Enter => {
                // Pressing Enter on Profile advances straight to URL when URL is still empty
                if *focused == AddFormField::Profile && url.trim().is_empty() {
                    *focused = AddFormField::Url;
                    *error = None;
                    state.modal = Some(modal);
                    return Ok(());
                }
                let clean_url = if *profile == ProfileKind::Discography {
                    match ytdlp::normalize_discography_url(url) {
                        Ok(u) => u,
                        Err(e) => {
                            *focused = AddFormField::Url;
                            *error = Some(e.to_string());
                            state.modal = Some(modal);
                            return Ok(());
                        }
                    }
                } else {
                    match ytdlp::validate_url_syntax(url) {
                        Ok(u) => u,
                        Err(e) => {
                            *focused = AddFormField::Url;
                            *error = Some(e.to_string());
                            state.modal = Some(modal);
                            return Ok(());
                        }
                    }
                };
                if let Ok(Some(existing)) = db.source_exists_by_url(&clean_url) {
                    *error = Some(format!(
                        "Ese enlace ya existe como #{} '{}'.",
                        existing.id, existing.name
                    ));
                    state.modal = Some(modal);
                    return Ok(());
                }

                let prof = *profile;
                let ip_mode = state.effective_ip_mode();
                let name_ov = name.clone();
                let url_clone = clean_url.clone();
                let tx = bg_tx.clone();
                thread::spawn(move || {
                    let result = ytdlp::inspect_for_profile(prof, &url_clone, ip_mode)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(BgMessage::ValidationFinished {
                        profile: prof,
                        name_override: name_ov,
                        result,
                    });
                });

                state.modal = Some(Modal::AddSourceValidating {
                    profile: prof,
                    url: clean_url,
                });
            }
            _ => {
                state.modal = Some(modal);
            }
        },

        Modal::AddSourceChecklist {
            profile,
            url,
            name,
            tracks,
            releases,
            excluded,
            selected,
        } => {
            let is_releases = !releases.is_empty();
            let list_len = if is_releases {
                releases.len()
            } else {
                tracks.len()
            };
            match key.code {
                KeyCode::Esc => {
                    state.set_status("Enlace descartado.", false);
                    return Ok(());
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if list_len > 0 {
                        *selected = if *selected == 0 {
                            list_len - 1
                        } else {
                            *selected - 1
                        };
                    }
                    state.modal = Some(modal);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if list_len > 0 {
                        *selected = (*selected + 1) % list_len;
                    }
                    state.modal = Some(modal);
                }
                KeyCode::Char(' ') => {
                    let target_id = if is_releases {
                        releases.get(*selected).map(|r| r.release_id.clone())
                    } else {
                        tracks.get(*selected).map(|t| t.video_id.clone())
                    };
                    if let Some(id) = target_id
                        && !excluded.remove(&id)
                    {
                        excluded.insert(id);
                    }
                    state.modal = Some(modal);
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    excluded.clear();
                    state.modal = Some(modal);
                }
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    *excluded = if is_releases {
                        releases.iter().map(|r| r.release_id.clone()).collect()
                    } else {
                        tracks.iter().map(|t| t.video_id.clone()).collect()
                    };
                    state.modal = Some(modal);
                }
                KeyCode::Enter | KeyCode::Char('s') => {
                    let sync_after = matches!(key.code, KeyCode::Char('s'));
                    let save_res = if *profile == ProfileKind::Discography && is_releases {
                        db.add_discography_source(url, name, releases, excluded)
                    } else {
                        db.add_source_with_tracks(url, name, *profile, tracks, excluded)
                    };
                    match save_res {
                        Ok(source) => {
                            let kind_label = if is_releases { "lanzamientos" } else { "pistas" };
                            let entry = logger.log(
                                LogLevel::Ok,
                                format!(
                                    "Enlace agregado #{} [{}] '{}' ({} {}, {} excluidos)",
                                    source.id,
                                    profile.display_name(),
                                    source.name,
                                    list_len,
                                    kind_label,
                                    excluded.len()
                                ),
                            );
                            state.push_log(entry);
                            state.set_status(
                                format!("Enlace #{} '{}' guardado.", source.id, source.name),
                                false,
                            );
                            reload_all_data(db, state)?;
                            if sync_after {
                                start_background_sync(
                                    Some(source.id),
                                    logger,
                                    state,
                                    bg_tx,
                                    active_cancel,
                                );
                            }
                        }
                        Err(err) => {
                            state.set_status(format!("Error guardando enlace: {err}"), true);
                        }
                    }
                }
                _ => {
                    state.modal = Some(modal);
                }
            }
        }

        Modal::ConfirmDeleteSource { preview } => match key.code {
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                state.set_status("Eliminación cancelada.", false);
            }
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Char('s') => {
                let music_dir = state.effective_music_dir();
                match sync::delete_source_with_files(
                    db,
                    preview.source.id,
                    &music_dir,
                    state.settings.clean_empty_dirs,
                    logger,
                ) {
                    Ok((src, orphans, files_removed)) => {
                        state.set_status(
                            format!(
                                "Eliminado '{}' ({orphans} pista(s), {files_removed} archivo(s)).",
                                src.name
                            ),
                            false,
                        );
                        reload_all_data(db, state)?;
                    }
                    Err(err) => state.set_status(format!("Error al eliminar: {err}"), true),
                }
            }
            _ => {
                state.modal = Some(modal);
            }
        },

        Modal::EditMusicDir { input, error } => match key.code {
            KeyCode::Esc => return Ok(()),
            KeyCode::Backspace => {
                input.pop();
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Char(c) => {
                input.push(c);
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Enter => {
                let trimmed = input.trim();
                if trimmed.is_empty() {
                    *error = Some("La ruta no puede estar vacía.".to_string());
                    state.modal = Some(modal);
                    return Ok(());
                }
                match db.set_music_dir(Path::new(trimmed)) {
                    Ok(saved) => {
                        state.cli_dir_override = None;
                        logger.log(
                            LogLevel::Info,
                            format!("Carpeta de descargas guardada en BD: {}", saved.display()),
                        );
                        reload_all_data(db, state)?;
                        state.set_status(
                            format!("Carpeta de descargas guardada: {}", saved.display()),
                            false,
                        );
                    }
                    Err(err) => {
                        *error = Some(err.to_string());
                        state.modal = Some(modal);
                    }
                }
            }
            _ => {
                state.modal = Some(modal);
            }
        },

        Modal::InstallTimer { input, error } => match key.code {
            KeyCode::Esc => return Ok(()),
            KeyCode::Backspace => {
                input.pop();
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Char(c) => {
                input.push(c);
                *error = None;
                state.modal = Some(modal);
            }
            KeyCode::Enter => {
                let opts = InstallServiceOptions {
                    scope: ServiceScope::User,
                    schedule_input: input.clone(),
                    concurrency: Some(state.settings.concurrency),
                    run_as_user: None,
                    db_path_override: None,
                };
                match service::install_timer(&opts) {
                    Ok(st) => {
                        state.refresh_env_status();
                        logger.log(
                            LogLevel::Ok,
                            format!(
                                "systemd user timer installed: {}",
                                st.schedule.as_deref().unwrap_or(input)
                            ),
                        );
                        state.set_status(
                            format!(
                                "{} ({}).",
                                state.lang().pick(
                                    "Timer de systemd activado",
                                    "systemd user timer enabled"
                                ),
                                st.schedule.as_deref().unwrap_or(input)
                            ),
                            false,
                        );
                    }
                    Err(err) => {
                        *error = Some(err.to_string());
                        state.modal = Some(modal);
                    }
                }
            }
            _ => {
                state.modal = Some(modal);
            }
        },
    }

    Ok(())
}

fn start_background_sync(
    source_id: Option<i64>,
    logger: &Logger,
    state: &mut AppState,
    bg_tx: &Sender<BgMessage>,
    active_cancel: &mut Option<Arc<AtomicBool>>,
) {
    if state.sync_running {
        state.set_status("Ya hay una sincronización en curso.", true);
        return;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    *active_cancel = Some(Arc::clone(&cancel));
    state.sync_running = true;
    state.sync_completed = 0;
    state.sync_total = 0;
    state.sync_phase = "Preparando sincronización...".to_string();
    state.worker_slots = vec![None; state.settings.concurrency as usize];
    state.set_status("Sincronización iniciada en segundo plano.", false);

    let lang = state.lang();
    let opts = SyncOptions {
        db_path: state.db_path.clone(),
        music_dir: state.effective_music_dir(),
        source_id,
        concurrency: state.settings.concurrency,
        ip_mode: state.effective_ip_mode(),
        lang,
        clean_empty_dirs: state.settings.clean_empty_dirs,
        dry_run: false,
        verbose: false,
        logger: logger.clone(),
        cancel,
    };

    let tx = bg_tx.clone();
    thread::spawn(move || {
        let tx_ev = tx.clone();
        if let Err(err) = sync::run_sync(opts, move |ev| {
            let _ = tx_ev.send(BgMessage::Sync(ev));
        }) {
            let _ = tx.send(BgMessage::Sync(SyncEvent::Failed(err.to_string())));
        }
    });
}
