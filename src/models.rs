use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, LanguagePref};

pub const MIN_CONCURRENCY: u8 = 1;
pub const MAX_CONCURRENCY: u8 = 3;
pub const DEFAULT_CONCURRENCY: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum IpMode {
    /// Force IPv4 (-4). Default to avoid IPv6 stalls on YouTube.
    #[default]
    Ipv4,
    /// Force IPv6 (-6).
    Ipv6,
    /// Let yt-dlp choose automatically (IPv4 and IPv6).
    Auto,
}

impl IpMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            IpMode::Ipv4 => "ipv4",
            IpMode::Ipv6 => "ipv6",
            IpMode::Auto => "auto",
        }
    }

    pub fn display_name(&self, lang: Lang) -> &'static str {
        match self {
            IpMode::Ipv4 => "IPv4 (-4)",
            IpMode::Ipv6 => "IPv6 (-6)",
            IpMode::Auto => lang.pick("Auto (IPv4 + IPv6)", "Auto (IPv4 + IPv6)"),
        }
    }

    pub fn ytdlp_flag(&self) -> Option<&'static str> {
        match self {
            IpMode::Ipv4 => Some("-4"),
            IpMode::Ipv6 => Some("-6"),
            IpMode::Auto => None,
        }
    }

    pub fn next(&self) -> Self {
        match self {
            IpMode::Ipv4 => IpMode::Ipv6,
            IpMode::Ipv6 => IpMode::Auto,
            IpMode::Auto => IpMode::Ipv4,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            IpMode::Ipv4 => IpMode::Auto,
            IpMode::Ipv6 => IpMode::Ipv4,
            IpMode::Auto => IpMode::Ipv6,
        }
    }
}

impl fmt::Display for IpMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for IpMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ipv4" | "4" | "v4" => Ok(IpMode::Ipv4),
            "ipv6" | "6" | "v6" => Ok(IpMode::Ipv6),
            "auto" | "both" | "ambos" | "any" => Ok(IpMode::Auto),
            other => anyhow::bail!(
                "Modo IP inválido '{other}'. Valores válidos: ipv4, ipv6, auto"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ProfileKind {
    Album,
    Single,
    Mix,
    Discography,
}

impl ProfileKind {
    pub const ALL: [ProfileKind; 4] = [
        ProfileKind::Album,
        ProfileKind::Single,
        ProfileKind::Mix,
        ProfileKind::Discography,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ProfileKind::Album => "album",
            ProfileKind::Single => "single",
            ProfileKind::Mix => "mix",
            ProfileKind::Discography => "discography",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            ProfileKind::Album => "Album",
            ProfileKind::Single => "Single",
            ProfileKind::Mix => "Mix",
            ProfileKind::Discography => "Discography",
        }
    }

    pub fn short_tag(&self) -> &'static str {
        match self {
            ProfileKind::Album => "ALB",
            ProfileKind::Single => "SGL",
            ProfileKind::Mix => "MIX",
            ProfileKind::Discography => "DSC",
        }
    }

    pub fn audio_template(&self) -> &'static str {
        match self {
            ProfileKind::Album => {
                "%(artist,uploader)s/Albums/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s"
            }
            ProfileKind::Single => {
                "%(artist,uploader)s/Singles/%(album)s/%(artist,uploader)s - %(title)s.%(ext)s"
            }
            ProfileKind::Mix => {
                "%(uploader,artist)s/Mixes/%(title)s/%(uploader,artist)s - %(title)s.%(ext)s"
            }
            ProfileKind::Discography => {
                "Auto: %(artist)s/{Albums,Singles}/%(album)s/%(artist)s - %(title)s.%(ext)s"
            }
        }
    }

    pub fn audio_template_for_download(&self, album_fallback: Option<&str>) -> String {
        let safe_fb = album_fallback
            .map(sanitize_template_fallback)
            .filter(|s| !s.is_empty());
        match self {
            ProfileKind::Album | ProfileKind::Discography => match safe_fb {
                Some(fb) => format!(
                    "%(artist,uploader)s/Albums/%(album|{fb})s/%(artist,uploader)s - %(title)s.%(ext)s"
                ),
                None => self.audio_template().to_string(),
            },
            ProfileKind::Single => match safe_fb {
                Some(fb) => format!(
                    "%(artist,uploader)s/Singles/%(album|{fb})s/%(artist,uploader)s - %(title)s.%(ext)s"
                ),
                None => self.audio_template().to_string(),
            },
            ProfileKind::Mix => self.audio_template().to_string(),
        }
    }

    pub fn cover_template_for_download(&self, album_fallback: Option<&str>) -> String {
        let safe_fb = album_fallback
            .map(sanitize_template_fallback)
            .filter(|s| !s.is_empty());
        match self {
            ProfileKind::Album | ProfileKind::Discography => match safe_fb {
                Some(fb) => format!(
                    "thumbnail:%(artist,uploader)s/Albums/%(album|{fb})s/cover.%(artist,uploader)s - %(title)s.%(ext)s"
                ),
                None => "thumbnail:%(artist,uploader)s/Albums/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s".to_string(),
            },
            ProfileKind::Single => match safe_fb {
                Some(fb) => format!(
                    "thumbnail:%(artist,uploader)s/Singles/%(album|{fb})s/cover.%(artist,uploader)s - %(title)s.%(ext)s"
                ),
                None => "thumbnail:%(artist,uploader)s/Singles/%(album)s/cover.%(artist,uploader)s - %(title)s.%(ext)s".to_string(),
            },
            ProfileKind::Mix => {
                "thumbnail:%(uploader,artist)s/Mixes/%(title)s/cover.%(uploader,artist)s - %(title)s.%(ext)s".to_string()
            }
        }
    }

    pub fn next(&self) -> Self {
        match self {
            ProfileKind::Album => ProfileKind::Single,
            ProfileKind::Single => ProfileKind::Mix,
            ProfileKind::Mix => ProfileKind::Discography,
            ProfileKind::Discography => ProfileKind::Album,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            ProfileKind::Album => ProfileKind::Discography,
            ProfileKind::Single => ProfileKind::Album,
            ProfileKind::Mix => ProfileKind::Single,
            ProfileKind::Discography => ProfileKind::Mix,
        }
    }
}

fn sanitize_template_fallback(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '/' | '\\' | '%' | ':' | '|' => '-',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

impl fmt::Display for ProfileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

impl FromStr for ProfileKind {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "album" | "albums" | "normal" => Ok(ProfileKind::Album),
            "single" | "singles" => Ok(ProfileKind::Single),
            "mix" | "mixes" | "video" | "videos" => Ok(ProfileKind::Mix),
            "discography" | "discografia" | "artist" | "artista" | "channel" => {
                Ok(ProfileKind::Discography)
            }
            other => anyhow::bail!(
                "Perfil inválido '{other}'. Valores válidos: album, single, mix, discography"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SongStatusFilter {
    All,
    Downloaded,
    Pending,
    Excluded,
}

impl SongStatusFilter {
    pub fn display_name(&self, lang: Lang) -> &'static str {
        match self {
            SongStatusFilter::All => lang.pick("Todas", "All"),
            SongStatusFilter::Downloaded => lang.pick("Descargadas", "Downloaded"),
            SongStatusFilter::Pending => lang.pick("Pendientes", "Pending"),
            SongStatusFilter::Excluded => lang.pick("Excluidas", "Excluded"),
        }
    }

    pub fn next(&self) -> Self {
        match self {
            SongStatusFilter::All => SongStatusFilter::Downloaded,
            SongStatusFilter::Downloaded => SongStatusFilter::Pending,
            SongStatusFilter::Pending => SongStatusFilter::Excluded,
            SongStatusFilter::Excluded => SongStatusFilter::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongStatus {
    Downloaded,
    Pending,
    Excluded,
    ExcludedPendingDelete,
}

impl SongStatus {
    pub fn symbol(&self) -> &'static str {
        match self {
            SongStatus::Downloaded => "✓",
            SongStatus::Pending => "○",
            SongStatus::Excluded | SongStatus::ExcludedPendingDelete => "✗",
        }
    }

    pub fn label(&self, lang: Lang) -> &'static str {
        match self {
            SongStatus::Downloaded => lang.pick("descargada", "downloaded"),
            SongStatus::Pending => lang.pick("pendiente", "pending"),
            SongStatus::Excluded => lang.pick("excluida", "excluded"),
            SongStatus::ExcludedPendingDelete => {
                lang.pick("excluida · por borrar", "excluded · pending delete")
            }
        }
    }

    pub fn is_excluded(&self) -> bool {
        matches!(
            self,
            SongStatus::Excluded | SongStatus::ExcludedPendingDelete
        )
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Source {
    pub id: i64,
    pub url: String,
    pub name: String,
    pub profile: ProfileKind,
    pub enabled: bool,
    pub created_at: String,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SourceWithStats {
    pub source: Source,
    pub total_songs: usize,
    pub downloaded_songs: usize,
    pub pending_songs: usize,
    pub excluded_songs: usize,
}

impl SourceWithStats {
    pub fn active_songs(&self) -> usize {
        self.total_songs.saturating_sub(self.excluded_songs)
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct Song {
    pub video_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub uploader: Option<String>,
    pub album: Option<String>,
    pub duration_secs: Option<i64>,
    pub webpage_url: String,
    pub excluded: bool,
    pub downloaded: bool,
    pub audio_path: Option<String>,
    pub cover_path: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Song {
    pub fn display_artist(&self) -> &str {
        self.artist
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.uploader.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Desconocido")
    }

    pub fn display_album(&self) -> &str {
        self.album
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("—")
    }

    pub fn display_duration(&self) -> String {
        format_duration(self.duration_secs)
    }

    pub fn has_tracked_files(&self) -> bool {
        self.audio_path
            .as_deref()
            .map(|p| !p.is_empty() && Path::new(p).exists())
            .unwrap_or(false)
            || self
                .cover_path
                .as_deref()
                .map(|p| !p.is_empty() && Path::new(p).exists())
                .unwrap_or(false)
    }

    pub fn status(&self) -> SongStatus {
        if self.excluded {
            if self.downloaded || self.audio_path.is_some() || self.cover_path.is_some() {
                SongStatus::ExcludedPendingDelete
            } else {
                SongStatus::Excluded
            }
        } else if self.downloaded {
            SongStatus::Downloaded
        } else {
            SongStatus::Pending
        }
    }
}

#[derive(Debug, Clone)]
pub struct SongView {
    pub song: Song,
    pub source_id: i64,
    pub source_name: String,
    pub profile: ProfileKind,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct DownloadJob {
    pub song: Song,
    pub source_id: i64,
    pub source_name: String,
    pub profile: ProfileKind,
    pub album_fallback: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredTrack {
    pub video_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub uploader: Option<String>,
    pub album: Option<String>,
    pub duration_secs: Option<i64>,
    pub webpage_url: String,
}

impl DiscoveredTrack {
    pub fn display_artist(&self) -> &str {
        self.artist
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.uploader.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or("Desconocido")
    }

    pub fn display_duration(&self) -> String {
        format_duration(self.duration_secs)
    }
}

#[derive(Debug, Clone)]
pub struct DiscoveredRelease {
    pub release_id: String,
    pub release_url: String,
    pub title: String,
    pub release_profile: Option<ProfileKind>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SourceRelease {
    pub source_id: i64,
    pub release_id: String,
    pub release_url: String,
    pub release_title: String,
    pub release_profile: Option<ProfileKind>,
    pub track_count: usize,
    pub excluded: bool,
    pub inspected: bool,
}

#[derive(Debug, Clone)]
pub struct ValidatedSource {
    pub url: String,
    pub title: String,
    pub tracks: Vec<DiscoveredTrack>,
    pub releases: Vec<DiscoveredRelease>,
}

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub music_dir: Option<PathBuf>,
    pub concurrency: u8,
    pub clean_empty_dirs: bool,
    pub ip_mode: IpMode,
    pub language: LanguagePref,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            music_dir: None,
            concurrency: DEFAULT_CONCURRENCY,
            clean_empty_dirs: true,
            ip_mode: IpMode::Ipv4,
            language: LanguagePref::System,
        }
    }
}

impl AppSettings {
    pub fn effective_music_dir(&self, cli_override: Option<&Path>) -> PathBuf {
        if let Some(dir) = cli_override {
            return dir.to_path_buf();
        }
        if let Some(ref dir) = self.music_dir {
            return dir.clone();
        }
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("music")
    }

    pub fn effective_ip_mode(&self, cli_override: Option<IpMode>) -> IpMode {
        cli_override.unwrap_or(self.ip_mode)
    }
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct GlobalCounts {
    pub sources: usize,
    pub total_songs: usize,
    pub downloaded: usize,
    pub pending: usize,
    pub excluded: usize,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct SourceDeletePreview {
    pub source: Source,
    pub total_linked_songs: usize,
    pub orphan_songs: usize,
    pub orphan_files_on_disk: usize,
    pub shared_songs_kept: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Ok,
    Down,
    Del,
    Warn,
    Error,
}

impl LogLevel {
    pub fn tag(&self) -> &'static str {
        match self {
            LogLevel::Info => "INFO",
            LogLevel::Ok => "OK  ",
            LogLevel::Down => "DOWN",
            LogLevel::Del => "DEL ",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERR ",
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_uppercase().as_str() {
            "OK" => LogLevel::Ok,
            "DOWN" => LogLevel::Down,
            "DEL" => LogLevel::Del,
            "WARN" => LogLevel::Warn,
            "ERR" | "ERROR" => LogLevel::Error,
            _ => LogLevel::Info,
        }
    }

    pub fn is_error_or_warn(&self) -> bool {
        matches!(self, LogLevel::Warn | LogLevel::Error)
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct SyncSummary {
    pub sources_checked: usize,
    pub tracks_discovered: usize,
    pub downloaded: usize,
    pub already_present: usize,
    pub deleted_excluded: usize,
    pub errors: usize,
    pub cancelled: bool,
}

#[derive(Debug, Clone)]
pub enum SyncEvent {
    Log(LogEntry),
    Phase(String),
    Progress { completed: usize, total: usize },
    WorkerUpdate { slot: usize, label: Option<String> },
    DataChanged,
    Finished(SyncSummary),
    Failed(String),
}

pub fn format_duration(secs: Option<i64>) -> String {
    let Some(total) = secs.filter(|&s| s >= 0) else {
        return "--:--".to_string();
    };
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{rem:02}")
    } else {
        format!("{mins:02}:{rem:02}")
    }
}

pub fn validate_concurrency(val: u8) -> anyhow::Result<u8> {
    if !(MIN_CONCURRENCY..=MAX_CONCURRENCY).contains(&val) {
        anyhow::bail!(
            "La concurrencia debe estar entre {MIN_CONCURRENCY} y {MAX_CONCURRENCY} (recibido: {val})"
        );
    }
    Ok(val)
}
