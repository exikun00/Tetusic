use std::collections::HashSet;
use std::io::{self, IsTerminal};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};

use crate::i18n::Lang;
use crate::models::{DiscoveredRelease, DiscoveredTrack, ProfileKind};
use crate::theme;

struct SelectableEntry {
    id: String,
    primary_label: String,
    meta_label: String,
}

/// Interactive terminal checklist for individual tracks (`--select`).
/// Returns `Ok(Some(excluded_ids))` if confirmed, or `Ok(None)` if cancelled.
pub fn run_track_selector(
    source_name: &str,
    profile: ProfileKind,
    tracks: &[DiscoveredTrack],
    lang: Lang,
) -> Result<Option<HashSet<String>>> {
    let entries: Vec<SelectableEntry> = tracks
        .iter()
        .map(|t| SelectableEntry {
            id: t.video_id.clone(),
            primary_label: format!("{} - {}", t.display_artist(), t.title),
            meta_label: format!("({})", t.display_duration()),
        })
        .collect();
    run_selector(
        source_name,
        profile,
        lang.pick(
            " Desmarca con Espacio las canciones que NO deseas descargar ",
            " Uncheck with Space the songs you do NOT want to download ",
        ),
        &entries,
        lang,
    )
}

/// Interactive terminal checklist for discography releases (`--select`).
/// Returns `Ok(Some(excluded_release_ids))` if confirmed, or `Ok(None)` if cancelled.
pub fn run_release_selector(
    artist_name: &str,
    releases: &[DiscoveredRelease],
    lang: Lang,
) -> Result<Option<HashSet<String>>> {
    let entries: Vec<SelectableEntry> = releases
        .iter()
        .map(|r| {
            let tag = r
                .release_profile
                .map(|p| format!("[{}] ", p.short_tag()))
                .unwrap_or_default();
            SelectableEntry {
                id: r.release_id.clone(),
                primary_label: format!("{tag}{}", r.title),
                meta_label: r.release_id.clone(),
            }
        })
        .collect();
    run_selector(
        artist_name,
        ProfileKind::Discography,
        lang.pick(
            " Desmarca con Espacio los lanzamientos (álbumes/singles) que NO deseas incluir ",
            " Uncheck with Space the releases (albums/singles) you do NOT want to include ",
        ),
        &entries,
        lang,
    )
}

fn run_selector(
    source_name: &str,
    profile: ProfileKind,
    box_title: &str,
    entries: &[SelectableEntry],
    lang: Lang,
) -> Result<Option<HashSet<String>>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        anyhow::bail!(
            "{}",
            lang.pick(
                "--select requiere una terminal interactiva (TTY).",
                "--select requires an interactive terminal (TTY)."
            )
        );
    }
    if entries.is_empty() {
        return Ok(Some(HashSet::new()));
    }

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = selector_loop(&mut terminal, source_name, profile, box_title, entries, lang);

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    res
}

fn selector_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    source_name: &str,
    profile: ProfileKind,
    box_title: &str,
    entries: &[SelectableEntry],
    lang: Lang,
) -> Result<Option<HashSet<String>>> {
    let mut excluded: HashSet<String> = HashSet::new();
    let mut list_state = ListState::default();
    list_state.select(Some(0));

    loop {
        terminal.draw(|frame| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(5),
                    Constraint::Length(3),
                ])
                .split(frame.area());

            let kept = entries.len().saturating_sub(excluded.len());
            let header = Paragraph::new(Line::from(vec![
                Span::styled(
                    " TETUSIC ",
                    Style::default()
                        .bg(theme::ACCENT)
                        .fg(theme::HEADER_BG)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(lang.pick(" Seleccionar elementos · ", " Select items · ")),
                Span::styled(
                    source_name,
                    Style::default()
                        .fg(theme::ACCENT_LIGHT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" [{}] ", profile.display_name()),
                    Style::default().fg(theme::ACCENT),
                ),
                Span::styled(
                    format!(
                        "· {kept} {} / {} {}",
                        lang.pick("incluidos", "included"),
                        excluded.len(),
                        lang.pick("excluidos", "excluded")
                    ),
                    Style::default().fg(theme::TEXT_MUTED),
                ),
            ]))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(theme::border_style(true)),
            );
            frame.render_widget(header, chunks[0]);

            let items: Vec<ListItem> = entries
                .iter()
                .map(|entry| {
                    let is_excl = excluded.contains(&entry.id);
                    if is_excl {
                        ListItem::new(Line::from(vec![
                            Span::styled(
                                "[✗] ",
                                Style::default()
                                    .fg(theme::STATUS_EXCLUDED)
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                &entry.primary_label,
                                Style::default()
                                    .fg(theme::TEXT_MUTED)
                                    .add_modifier(Modifier::CROSSED_OUT),
                            ),
                            Span::styled(
                                format!(
                                    "  {}  ({})",
                                    entry.meta_label,
                                    lang.pick("excluido", "excluded")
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
                                &entry.primary_label,
                                Style::default().fg(theme::TEXT_PRIMARY),
                            ),
                            Span::styled(
                                format!("  {}", entry.meta_label),
                                Style::default().fg(theme::TEXT_MUTED),
                            ),
                        ]))
                    }
                })
                .collect();

            let list = List::new(items)
                .block(
                    Block::default()
                        .title(Span::styled(box_title, theme::title_style(true)))
                        .borders(Borders::ALL)
                        .border_style(theme::border_style(true)),
                )
                .highlight_style(theme::selected_row_style())
                .highlight_symbol("▸ ");

            frame.render_stateful_widget(list, chunks[1], &mut list_state);

            let footer = Paragraph::new(Line::from(vec![
                Span::styled("↑/↓/j/k", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Mover  ", ":Move  ")),
                Span::styled("Space", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Incluir/Excluir  ", ":Include/Exclude  ")),
                Span::styled("a", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Todos  ", ":All  ")),
                Span::styled("n", Style::default().fg(theme::ACCENT_LIGHT)),
                Span::raw(lang.pick(":Ninguno  ", ":None  ")),
                Span::styled("Enter", Style::default().fg(theme::STATUS_OK)),
                Span::raw(lang.pick(":Confirmar  ", ":Confirm  ")),
                Span::styled("Esc/q", Style::default().fg(theme::STATUS_EXCLUDED)),
                Span::raw(lang.pick(":Cancelar", ":Cancel")),
            ]))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(theme::border_style(false)),
            );
            frame.render_widget(footer, chunks[2]);
        })?;

        if let Event::Key(key) = event::read()? {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            let current = list_state.selected().unwrap_or(0);
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return Ok(None),
                KeyCode::Enter => return Ok(Some(excluded)),
                KeyCode::Up | KeyCode::Char('k') => {
                    let prev = if current == 0 {
                        entries.len().saturating_sub(1)
                    } else {
                        current - 1
                    };
                    list_state.select(Some(prev));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let next = if current + 1 >= entries.len() {
                        0
                    } else {
                        current + 1
                    };
                    list_state.select(Some(next));
                }
                KeyCode::Char(' ') => {
                    if let Some(entry) = entries.get(current)
                        && !excluded.remove(&entry.id)
                    {
                        excluded.insert(entry.id.clone());
                    }
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    excluded.clear();
                }
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    excluded = entries.iter().map(|e| e.id.clone()).collect();
                }
                _ => {}
            }
        }
    }
}
