use std::collections::HashSet;
use std::path::PathBuf;

use ratatui::widgets::{ListState, TableState};

use crate::desktop;
use crate::i18n::Lang;
use crate::models::{
    AppSettings, DiscoveredRelease, DiscoveredTrack, GlobalCounts, IpMode, LogEntry, ProfileKind,
    Song, SongStatusFilter, SongView, SourceDeletePreview, SourceWithStats,
};
use crate::service::{self, ServiceStatus};
use crate::ytdlp::{self, DependencyStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Sources,
    Library,
    Activity,
    Config,
}

impl ActiveTab {
    pub fn from_digit(c: char) -> Option<Self> {
        match c {
            '1' => Some(ActiveTab::Sources),
            '2' => Some(ActiveTab::Library),
            '3' => Some(ActiveTab::Activity),
            '4' => Some(ActiveTab::Config),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourcesPaneFocus {
    SourceList,
    SongList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddFormField {
    Profile,
    Url,
    Name,
}

#[derive(Debug, Clone)]
pub enum Modal {
    AddSourceForm {
        profile: ProfileKind,
        url: String,
        name: String,
        focused: AddFormField,
        error: Option<String>,
    },
    AddSourceValidating {
        profile: ProfileKind,
        url: String,
    },
    AddSourceChecklist {
        profile: ProfileKind,
        url: String,
        name: String,
        tracks: Vec<DiscoveredTrack>,
        releases: Vec<DiscoveredRelease>,
        excluded: HashSet<String>,
        selected: usize,
    },
    ConfirmDeleteSource {
        preview: SourceDeletePreview,
    },
    EditMusicDir {
        input: String,
        error: Option<String>,
    },
    InstallTimer {
        input: String,
        error: Option<String>,
    },
    Help,
}

pub struct AppState {
    pub tab: ActiveTab,
    pub should_quit: bool,

    // Core data loaded from SQLite
    pub settings: AppSettings,
    pub cli_dir_override: Option<PathBuf>,
    pub cli_ip_override: Option<IpMode>,
    pub db_path: PathBuf,
    pub log_path: PathBuf,
    pub counts: GlobalCounts,

    // Tab 1: Sources (Master-Detail)
    pub sources_focus: SourcesPaneFocus,
    pub sources_profile_filter: Option<ProfileKind>,
    pub sources_search: String,
    pub sources_searching: bool,
    pub sources: Vec<SourceWithStats>,
    pub sources_state: ListState,
    pub current_source_songs: Vec<Song>,
    pub source_songs_state: ListState,

    // Tab 2: Global Library
    pub lib_profile_filter: Option<ProfileKind>,
    pub lib_status_filter: SongStatusFilter,
    pub lib_search: String,
    pub lib_searching: bool,
    pub lib_songs: Vec<SongView>,
    pub lib_table_state: TableState,

    // Tab 3: Activity & Sync status
    pub sync_running: bool,
    pub sync_phase: String,
    pub sync_completed: usize,
    pub sync_total: usize,
    pub worker_slots: Vec<Option<String>>,
    pub logs: Vec<LogEntry>,
    pub logs_only_errors: bool,
    pub logs_scroll: usize,
    pub logs_auto_follow: bool,

    // Tab 4: Config & Environment
    pub config_selected: usize,
    pub ytdlp_dep: DependencyStatus,
    pub ffmpeg_dep: DependencyStatus,
    pub service_status: Option<ServiceStatus>,
    pub desktop_installed: bool,

    // Modals & UI feedback
    pub modal: Option<Modal>,
    pub status_message: String,
    pub status_is_error: bool,
    pub tick_counter: u64,
}

impl AppState {
    pub fn new(
        db_path: PathBuf,
        log_path: PathBuf,
        cli_dir_override: Option<PathBuf>,
        cli_ip_override: Option<IpMode>,
        settings: AppSettings,
        initial_logs: Vec<LogEntry>,
    ) -> Self {
        let lang = settings.language.resolve();
        let mut s = Self {
            tab: ActiveTab::Sources,
            should_quit: false,
            worker_slots: vec![None; settings.concurrency as usize],
            settings,
            cli_dir_override,
            cli_ip_override,
            db_path,
            log_path,
            counts: GlobalCounts::default(),
            sources_focus: SourcesPaneFocus::SourceList,
            sources_profile_filter: None,
            sources_search: String::new(),
            sources_searching: false,
            sources: Vec::new(),
            sources_state: ListState::default(),
            current_source_songs: Vec::new(),
            source_songs_state: ListState::default(),
            lib_profile_filter: None,
            lib_status_filter: SongStatusFilter::All,
            lib_search: String::new(),
            lib_searching: false,
            lib_songs: Vec::new(),
            lib_table_state: TableState::default(),
            sync_running: false,
            sync_phase: String::new(),
            sync_completed: 0,
            sync_total: 0,
            logs: initial_logs,
            logs_only_errors: false,
            logs_scroll: 0,
            logs_auto_follow: true,
            config_selected: 0,
            ytdlp_dep: ytdlp::check_ytdlp(),
            ffmpeg_dep: ytdlp::check_ffmpeg(),
            service_status: service::status_effective().ok(),
            desktop_installed: desktop::is_installed(),
            modal: None,
            status_message: lang
                .pick(
                    "Listo. Pulsa '?' para ver todos los atajos.",
                    "Ready. Press '?' for all keybindings.",
                )
                .to_string(),
            status_is_error: false,
            tick_counter: 0,
        };
        s.logs_scroll = s.logs.len().saturating_sub(1);
        s
    }

    pub fn effective_music_dir(&self) -> PathBuf {
        self.settings
            .effective_music_dir(self.cli_dir_override.as_deref())
    }

    pub fn effective_ip_mode(&self) -> IpMode {
        self.settings.effective_ip_mode(self.cli_ip_override)
    }

    pub fn lang(&self) -> Lang {
        self.settings.language.resolve()
    }

    pub fn refresh_env_status(&mut self) {
        self.ytdlp_dep = ytdlp::check_ytdlp();
        self.ffmpeg_dep = ytdlp::check_ffmpeg();
        self.service_status = service::status_effective().ok();
        self.desktop_installed = desktop::is_installed();
    }

    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_message = msg.into();
        self.status_is_error = is_error;
    }

    pub fn selected_source(&self) -> Option<&SourceWithStats> {
        let idx = self.sources_state.selected()?;
        self.filtered_sources().get(idx).copied()
    }

    pub fn filtered_sources(&self) -> Vec<&SourceWithStats> {
        let q = self.sources_search.trim().to_ascii_lowercase();
        self.sources
            .iter()
            .filter(|s| {
                if let Some(p) = self.sources_profile_filter
                    && s.source.profile != p
                {
                    return false;
                }
                if !q.is_empty() {
                    let hay = format!(
                        "{} {} {}",
                        s.source.name,
                        s.source.url,
                        s.source.profile.display_name()
                    )
                    .to_ascii_lowercase();
                    if !hay.contains(&q) {
                        return false;
                    }
                }
                true
            })
            .collect()
    }

    pub fn selected_source_song(&self) -> Option<&Song> {
        let idx = self.source_songs_state.selected()?;
        self.current_source_songs.get(idx)
    }

    pub fn selected_lib_song(&self) -> Option<&SongView> {
        let idx = self.lib_table_state.selected()?;
        self.lib_songs.get(idx)
    }

    pub fn clamp_selections(&mut self) {
        let src_len = self.filtered_sources().len();
        if src_len == 0 {
            self.sources_state.select(None);
        } else {
            let cur = self.sources_state.selected().unwrap_or(0);
            self.sources_state.select(Some(cur.min(src_len - 1)));
        }

        let ss_len = self.current_source_songs.len();
        if ss_len == 0 {
            self.source_songs_state.select(None);
        } else {
            let cur = self.source_songs_state.selected().unwrap_or(0);
            self.source_songs_state.select(Some(cur.min(ss_len - 1)));
        }

        let lib_len = self.lib_songs.len();
        if lib_len == 0 {
            self.lib_table_state.select(None);
        } else {
            let cur = self.lib_table_state.selected().unwrap_or(0);
            self.lib_table_state.select(Some(cur.min(lib_len - 1)));
        }
    }

    pub fn push_log(&mut self, entry: LogEntry) {
        self.logs.push(entry);
        if self.logs.len() > 2000 {
            let overflow = self.logs.len() - 2000;
            self.logs.drain(0..overflow);
        }
        if self.logs_auto_follow {
            self.logs_scroll = self.visible_logs_len().saturating_sub(1);
        }
    }

    pub fn visible_logs_len(&self) -> usize {
        if self.logs_only_errors {
            self.logs
                .iter()
                .filter(|l| l.level.is_error_or_warn())
                .count()
        } else {
            self.logs.len()
        }
    }

    pub fn spinner_char(&self) -> &'static str {
        const FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
        FRAMES[(self.tick_counter as usize) % FRAMES.len()]
    }
}

pub fn cycle_profile_filter(cur: Option<ProfileKind>) -> Option<ProfileKind> {
    match cur {
        None => Some(ProfileKind::Album),
        Some(ProfileKind::Album) => Some(ProfileKind::Single),
        Some(ProfileKind::Single) => Some(ProfileKind::Mix),
        Some(ProfileKind::Mix) => Some(ProfileKind::Discography),
        Some(ProfileKind::Discography) => None,
    }
}
