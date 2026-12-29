use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use chrono::Local;
use directories::BaseDirs;
use rusqlite::{Connection, OptionalExtension, params};

use crate::i18n::LanguagePref;
use crate::models::{
    AppSettings, DiscoveredRelease, DiscoveredTrack, DownloadJob, GlobalCounts, IpMode,
    ProfileKind, Song, SongStatusFilter, SongView, Source, SourceDeletePreview, SourceRelease,
    SourceWithStats, validate_concurrency,
};

pub struct Database {
    conn: Connection,
    path: PathBuf,
}

impl Database {
    pub fn resolve_default_path(cli_override: Option<&Path>) -> Result<PathBuf> {
        if let Some(path) = cli_override {
            return Ok(path.to_path_buf());
        }
        if let Ok(env_db) = std::env::var("TETUSIC_DB") {
            let trimmed = env_db.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed));
            }
        }
        if let Ok(env_data_dir) = std::env::var("TETUSIC_DATA_DIR") {
            let trimmed = env_data_dir.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join("tetusic.db"));
            }
        }
        if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg_data.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join("tetusic").join("tetusic.db"));
            }
        }
        if let Some(base) = BaseDirs::new() {
            return Ok(base.data_local_dir().join("tetusic").join("tetusic.db"));
        }
        Ok(PathBuf::from(".tetusic").join("tetusic.db"))
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).with_context(|| {
                format!(
                    "No se pudo crear el directorio de la base de datos: {}",
                    parent.display()
                )
            })?;
        }
        let conn = Connection::open(path).with_context(|| {
            format!(
                "No se pudo abrir la base de datos SQLite en {}",
                path.display()
            )
        })?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;",
        )?;

        let mut db = Self {
            conn,
            path: path.to_path_buf(),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn migrate(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sources (
                id             INTEGER PRIMARY KEY AUTOINCREMENT,
                url            TEXT NOT NULL UNIQUE,
                name           TEXT NOT NULL,
                profile        TEXT NOT NULL CHECK (profile IN ('album', 'single', 'mix', 'discography')),
                enabled        INTEGER NOT NULL DEFAULT 1,
                created_at     TEXT NOT NULL,
                last_synced_at TEXT
            );

            CREATE TABLE IF NOT EXISTS songs (
                video_id      TEXT PRIMARY KEY,
                title         TEXT NOT NULL,
                artist        TEXT,
                uploader      TEXT,
                album         TEXT,
                duration_secs INTEGER,
                webpage_url   TEXT NOT NULL,
                excluded      INTEGER NOT NULL DEFAULT 0,
                downloaded    INTEGER NOT NULL DEFAULT 0,
                audio_path    TEXT,
                cover_path    TEXT,
                last_error    TEXT,
                created_at    TEXT NOT NULL,
                updated_at    TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS source_songs (
                source_id      INTEGER NOT NULL,
                video_id       TEXT NOT NULL,
                position       INTEGER NOT NULL DEFAULT 0,
                target_profile TEXT,
                release_title  TEXT,
                PRIMARY KEY (source_id, video_id),
                FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE,
                FOREIGN KEY (video_id) REFERENCES songs(video_id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS source_releases (
                source_id       INTEGER NOT NULL,
                release_id      TEXT NOT NULL,
                release_url     TEXT NOT NULL,
                release_title   TEXT NOT NULL,
                release_profile TEXT,
                track_count     INTEGER NOT NULL DEFAULT 0,
                excluded        INTEGER NOT NULL DEFAULT 0,
                inspected       INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (source_id, release_id),
                FOREIGN KEY (source_id) REFERENCES sources(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_source_songs_video ON source_songs(video_id);
            CREATE INDEX IF NOT EXISTS idx_songs_excluded ON songs(excluded);
            CREATE INDEX IF NOT EXISTS idx_songs_downloaded ON songs(downloaded);",
        )?;

        // Upgrade legacy `sources` CHECK constraint to include 'discography'
        let sources_ddl: Option<String> = self
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='sources'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(ddl) = sources_ddl
            && !ddl.contains("discography")
        {
            self.conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
            let tx = self.conn.transaction()?;
            tx.execute_batch(
                "CREATE TABLE sources_new (
                    id             INTEGER PRIMARY KEY AUTOINCREMENT,
                    url            TEXT NOT NULL UNIQUE,
                    name           TEXT NOT NULL,
                    profile        TEXT NOT NULL CHECK (profile IN ('album', 'single', 'mix', 'discography')),
                    enabled        INTEGER NOT NULL DEFAULT 1,
                    created_at     TEXT NOT NULL,
                    last_synced_at TEXT
                );
                INSERT INTO sources_new (id, url, name, profile, enabled, created_at, last_synced_at)
                SELECT id, url, name, profile, enabled, created_at, last_synced_at FROM sources;
                DROP TABLE sources;
                ALTER TABLE sources_new RENAME TO sources;",
            )?;
            tx.commit()?;
            self.conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        }

        // Add per-track profile columns to legacy `source_songs` tables if missing
        let mut has_target_profile = false;
        let mut has_release_title = false;
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(source_songs)")?;
            let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for col in cols {
                match col?.as_str() {
                    "target_profile" => has_target_profile = true,
                    "release_title" => has_release_title = true,
                    _ => {}
                }
            }
        }
        if !has_target_profile {
            self.conn
                .execute("ALTER TABLE source_songs ADD COLUMN target_profile TEXT", [])?;
        }
        if !has_release_title {
            self.conn
                .execute("ALTER TABLE source_songs ADD COLUMN release_title TEXT", [])?;
        }

        Ok(())
    }

    // Settings persistence

    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();
        let mut stmt = self.conn.prepare("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (k, v) = row?;
            match k.as_str() {
                "music_dir" if !v.trim().is_empty() => {
                    settings.music_dir = Some(PathBuf::from(v));
                }
                "concurrency" => {
                    if let Ok(n) = v.parse::<u8>()
                        && validate_concurrency(n).is_ok()
                    {
                        settings.concurrency = n;
                    }
                }
                "clean_empty_dirs" => {
                    settings.clean_empty_dirs = v != "0" && !v.eq_ignore_ascii_case("false");
                }
                "ip_mode" => {
                    if let Ok(mode) = IpMode::from_str(&v) {
                        settings.ip_mode = mode;
                    }
                }
                "language" => {
                    if let Ok(lang) = LanguagePref::from_str(&v) {
                        settings.language = lang;
                    }
                }
                _ => {}
            }
        }
        Ok(settings)
    }

    fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn set_music_dir(&self, path: &Path) -> Result<PathBuf> {
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        };
        let normalized = normalize_path(&resolved);
        self.set_setting("music_dir", &normalized.to_string_lossy())?;
        Ok(normalized)
    }

    pub fn set_concurrency(&self, concurrency: u8) -> Result<u8> {
        let validated = validate_concurrency(concurrency)?;
        self.set_setting("concurrency", &validated.to_string())?;
        Ok(validated)
    }

    pub fn set_clean_empty_dirs(&self, clean: bool) -> Result<()> {
        self.set_setting("clean_empty_dirs", if clean { "1" } else { "0" })
    }

    pub fn set_ip_mode(&self, mode: IpMode) -> Result<IpMode> {
        self.set_setting("ip_mode", mode.as_str())?;
        Ok(mode)
    }

    pub fn set_language(&self, pref: LanguagePref) -> Result<LanguagePref> {
        self.set_setting("language", pref.as_str())?;
        Ok(pref)
    }

    // Source management

    pub fn source_exists_by_url(&self, url: &str) -> Result<Option<Source>> {
        self.conn
            .query_row(
                "SELECT id, url, name, profile, enabled, created_at, last_synced_at
                 FROM sources WHERE url = ?1",
                params![url],
                row_to_source,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn get_source(&self, id: i64) -> Result<Option<Source>> {
        self.conn
            .query_row(
                "SELECT id, url, name, profile, enabled, created_at, last_synced_at
                 FROM sources WHERE id = ?1",
                params![id],
                row_to_source,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn add_source_with_tracks(
        &mut self,
        url: &str,
        name: &str,
        profile: ProfileKind,
        tracks: &[DiscoveredTrack],
        excluded_ids: &HashSet<String>,
    ) -> Result<Source> {
        let now = now_ts();
        let tx = self.conn.transaction()?;

        tx.execute(
            "INSERT INTO sources (url, name, profile, enabled, created_at)
             VALUES (?1, ?2, ?3, 1, ?4)",
            params![url, name, profile.as_str(), now],
        )
        .with_context(|| format!("El enlace ya existe o no pudo guardarse: {url}"))?;
        let source_id = tx.last_insert_rowid();

        for (idx, track) in tracks.iter().enumerate() {
            let is_excluded = excluded_ids.contains(&track.video_id);
            tx.execute(
                "INSERT INTO songs (
                    video_id, title, artist, uploader, album, duration_secs,
                    webpage_url, excluded, downloaded, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)
                 ON CONFLICT(video_id) DO UPDATE SET
                    title = CASE WHEN excluded.title != '' THEN excluded.title ELSE songs.title END,
                    artist = COALESCE(excluded.artist, songs.artist),
                    uploader = COALESCE(excluded.uploader, songs.uploader),
                    album = COALESCE(excluded.album, songs.album),
                    duration_secs = COALESCE(excluded.duration_secs, songs.duration_secs),
                    webpage_url = excluded.webpage_url,
                    excluded = CASE WHEN ?8 = 1 THEN 1 ELSE songs.excluded END,
                    updated_at = excluded.updated_at",
                params![
                    track.video_id,
                    track.title,
                    track.artist,
                    track.uploader,
                    track.album,
                    track.duration_secs,
                    track.webpage_url,
                    i32::from(is_excluded),
                    now,
                ],
            )?;

            tx.execute(
                "INSERT INTO source_songs (source_id, video_id, position)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(source_id, video_id) DO UPDATE SET position = excluded.position",
                params![source_id, track.video_id, idx as i64],
            )?;
        }

        tx.commit()?;

        self.get_source(source_id)?
            .ok_or_else(|| anyhow::anyhow!("No se pudo leer el enlace recién creado"))
    }

    pub fn add_discography_source(
        &mut self,
        url: &str,
        name: &str,
        releases: &[DiscoveredRelease],
        excluded_release_ids: &HashSet<String>,
    ) -> Result<Source> {
        let now = now_ts();
        let tx = self.conn.transaction()?;

        tx.execute(
            "INSERT INTO sources (url, name, profile, enabled, created_at)
             VALUES (?1, ?2, 'discography', 1, ?3)",
            params![url, name, now],
        )
        .with_context(|| format!("El enlace ya existe o no pudo guardarse: {url}"))?;
        let source_id = tx.last_insert_rowid();

        for rel in releases {
            let is_excl = excluded_release_ids.contains(&rel.release_id);
            let prof_str = rel.release_profile.map(|p| p.as_str().to_string());
            tx.execute(
                "INSERT INTO source_releases (
                    source_id, release_id, release_url, release_title,
                    release_profile, track_count, excluded, inspected
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, 0)
                 ON CONFLICT(source_id, release_id) DO UPDATE SET
                    release_url = excluded.release_url,
                    release_title = excluded.release_title,
                    release_profile = COALESCE(excluded.release_profile, source_releases.release_profile)",
                params![
                    source_id,
                    rel.release_id,
                    rel.release_url,
                    rel.title,
                    prof_str,
                    i32::from(is_excl),
                ],
            )?;
        }

        tx.commit()?;

        self.get_source(source_id)?
            .ok_or_else(|| anyhow::anyhow!("No se pudo leer la discografía recién creada"))
    }

    pub fn upsert_discography_releases(
        &mut self,
        source_id: i64,
        releases: &[DiscoveredRelease],
    ) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut newly_added = 0usize;

        for rel in releases {
            let existed: bool = tx
                .query_row(
                    "SELECT EXISTS(
                        SELECT 1 FROM source_releases
                        WHERE source_id = ?1 AND release_id = ?2
                    )",
                    params![source_id, rel.release_id],
                    |r| r.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;

            if !existed {
                newly_added += 1;
            }

            let prof_str = rel.release_profile.map(|p| p.as_str().to_string());
            tx.execute(
                "INSERT INTO source_releases (
                    source_id, release_id, release_url, release_title,
                    release_profile, track_count, excluded, inspected
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, 0)
                 ON CONFLICT(source_id, release_id) DO UPDATE SET
                    release_url = excluded.release_url,
                    release_title = excluded.release_title,
                    release_profile = COALESCE(excluded.release_profile, source_releases.release_profile)",
                params![source_id, rel.release_id, rel.release_url, rel.title, prof_str],
            )?;
        }

        tx.commit()?;
        Ok(newly_added)
    }

    pub fn list_uninspected_releases(&self, source_id: i64) -> Result<Vec<SourceRelease>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_id, release_id, release_url, release_title,
                    release_profile, track_count, excluded, inspected
             FROM source_releases
             WHERE source_id = ?1 AND excluded = 0 AND inspected = 0
             ORDER BY rowid ASC",
        )?;
        let rows = stmt.query_map(params![source_id], |r| {
            let prof_raw: Option<String> = r.get(4)?;
            let release_profile = prof_raw.and_then(|s| ProfileKind::from_str(&s).ok());
            Ok(SourceRelease {
                source_id: r.get(0)?,
                release_id: r.get(1)?,
                release_url: r.get(2)?,
                release_title: r.get(3)?,
                release_profile,
                track_count: r.get::<_, i64>(5)? as usize,
                excluded: r.get::<_, i64>(6)? != 0,
                inspected: r.get::<_, i64>(7)? != 0,
            })
        })?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn mark_release_inspected(
        &mut self,
        source_id: i64,
        release_id: &str,
        resolved_profile: ProfileKind,
        release_title: &str,
        tracks: &[DiscoveredTrack],
    ) -> Result<usize> {
        let now = now_ts();
        let tx = self.conn.transaction()?;
        let mut newly_added = 0usize;

        let base_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM source_songs WHERE source_id = ?1",
            params![source_id],
            |r| r.get(0),
        )?;

        for (idx, track) in tracks.iter().enumerate() {
            let existed: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM songs WHERE video_id = ?1)",
                    params![track.video_id],
                    |row| row.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;

            if !existed {
                newly_added += 1;
            }

            let eff_album = track
                .album
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(release_title);

            tx.execute(
                "INSERT INTO songs (
                    video_id, title, artist, uploader, album, duration_secs,
                    webpage_url, excluded, downloaded, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, ?8)
                 ON CONFLICT(video_id) DO UPDATE SET
                    title = CASE WHEN excluded.title != '' THEN excluded.title ELSE songs.title END,
                    artist = COALESCE(excluded.artist, songs.artist),
                    uploader = COALESCE(excluded.uploader, songs.uploader),
                    album = COALESCE(songs.album, excluded.album),
                    duration_secs = COALESCE(excluded.duration_secs, songs.duration_secs),
                    webpage_url = excluded.webpage_url,
                    updated_at = excluded.updated_at",
                params![
                    track.video_id,
                    track.title,
                    track.artist,
                    track.uploader,
                    eff_album,
                    track.duration_secs,
                    track.webpage_url,
                    now,
                ],
            )?;

            tx.execute(
                "INSERT INTO source_songs (source_id, video_id, position, target_profile, release_title)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(source_id, video_id) DO UPDATE SET
                    target_profile = COALESCE(source_songs.target_profile, excluded.target_profile),
                    release_title = COALESCE(source_songs.release_title, excluded.release_title)",
                params![
                    source_id,
                    track.video_id,
                    base_pos + idx as i64,
                    resolved_profile.as_str(),
                    release_title,
                ],
            )?;
        }

        tx.execute(
            "UPDATE source_releases
             SET release_profile = ?1,
                 track_count = ?2,
                 inspected = 1
             WHERE source_id = ?3 AND release_id = ?4",
            params![
                resolved_profile.as_str(),
                tracks.len() as i64,
                source_id,
                release_id
            ],
        )?;

        tx.commit()?;
        Ok(newly_added)
    }

    pub fn upsert_source_tracks(
        &mut self,
        source_id: i64,
        tracks: &[DiscoveredTrack],
    ) -> Result<usize> {
        let now = now_ts();
        let tx = self.conn.transaction()?;
        let mut newly_added = 0usize;

        for (idx, track) in tracks.iter().enumerate() {
            let existed: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM songs WHERE video_id = ?1)",
                    params![track.video_id],
                    |row| row.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;

            if !existed {
                newly_added += 1;
            }

            tx.execute(
                "INSERT INTO songs (
                    video_id, title, artist, uploader, album, duration_secs,
                    webpage_url, excluded, downloaded, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0, ?8, ?8)
                 ON CONFLICT(video_id) DO UPDATE SET
                    title = CASE WHEN excluded.title != '' THEN excluded.title ELSE songs.title END,
                    artist = COALESCE(excluded.artist, songs.artist),
                    uploader = COALESCE(excluded.uploader, songs.uploader),
                    album = COALESCE(excluded.album, songs.album),
                    duration_secs = COALESCE(excluded.duration_secs, songs.duration_secs),
                    webpage_url = excluded.webpage_url,
                    updated_at = excluded.updated_at",
                params![
                    track.video_id,
                    track.title,
                    track.artist,
                    track.uploader,
                    track.album,
                    track.duration_secs,
                    track.webpage_url,
                    now,
                ],
            )?;

            tx.execute(
                "INSERT INTO source_songs (source_id, video_id, position)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(source_id, video_id) DO UPDATE SET position = excluded.position",
                params![source_id, track.video_id, idx as i64],
            )?;
        }

        tx.commit()?;
        Ok(newly_added)
    }

    pub fn update_source_last_synced(&self, source_id: i64) -> Result<()> {
        let now = now_ts();
        self.conn.execute(
            "UPDATE sources SET last_synced_at = ?1 WHERE id = ?2",
            params![now, source_id],
        )?;
        Ok(())
    }

    pub fn list_sources(&self, profile_filter: Option<ProfileKind>) -> Result<Vec<SourceWithStats>> {
        let sql = "
            SELECT
                s.id, s.url, s.name, s.profile, s.enabled, s.created_at, s.last_synced_at,
                COUNT(ss.video_id) AS total_songs,
                COALESCE(SUM(CASE WHEN so.excluded = 0 AND so.downloaded = 1 THEN 1 ELSE 0 END), 0) AS downloaded_songs,
                COALESCE(SUM(CASE WHEN so.excluded = 0 AND so.downloaded = 0 THEN 1 ELSE 0 END), 0) AS pending_songs,
                COALESCE(SUM(CASE WHEN so.excluded = 1 THEN 1 ELSE 0 END), 0) AS excluded_songs
            FROM sources s
            LEFT JOIN source_songs ss ON ss.source_id = s.id
            LEFT JOIN songs so ON so.video_id = ss.video_id
            WHERE (?1 IS NULL OR s.profile = ?1)
            GROUP BY s.id
            ORDER BY s.id ASC";

        let profile_str = profile_filter.map(|p| p.as_str().to_string());
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![profile_str], |row| {
            let source = row_to_source(row)?;
            Ok(SourceWithStats {
                source,
                total_songs: row.get::<_, i64>(7)? as usize,
                downloaded_songs: row.get::<_, i64>(8)? as usize,
                pending_songs: row.get::<_, i64>(9)? as usize,
                excluded_songs: row.get::<_, i64>(10)? as usize,
            })
        })?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn list_enabled_sources(&self, source_id: Option<i64>) -> Result<Vec<Source>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, url, name, profile, enabled, created_at, last_synced_at
             FROM sources
             WHERE enabled = 1 AND (?1 IS NULL OR id = ?1)
             ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(params![source_id], row_to_source)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn preview_source_deletion(&self, source_id: i64) -> Result<SourceDeletePreview> {
        let source = self
            .get_source(source_id)?
            .ok_or_else(|| anyhow::anyhow!("No existe ningún enlace con ID {source_id}"))?;

        let linked = self.list_songs_for_source(source_id)?;
        let orphans = self.find_orphan_songs_if_source_deleted(source_id)?;
        let orphan_files_on_disk = orphans.iter().filter(|s| s.has_tracked_files()).count();
        let total_linked_songs = linked.len();
        let orphan_songs = orphans.len();
        let shared_songs_kept = total_linked_songs.saturating_sub(orphan_songs);

        Ok(SourceDeletePreview {
            source,
            total_linked_songs,
            orphan_songs,
            orphan_files_on_disk,
            shared_songs_kept,
        })
    }

    fn find_orphan_songs_if_source_deleted(&self, source_id: i64) -> Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT so.video_id, so.title, so.artist, so.uploader, so.album, so.duration_secs,
                    so.webpage_url, so.excluded, so.downloaded, so.audio_path, so.cover_path,
                    so.last_error, so.created_at, so.updated_at
             FROM songs so
             INNER JOIN source_songs ss ON ss.video_id = so.video_id
             WHERE ss.source_id = ?1
               AND NOT EXISTS (
                   SELECT 1 FROM source_songs ss2
                   WHERE ss2.video_id = so.video_id AND ss2.source_id != ?1
               )",
        )?;
        let rows = stmt.query_map(params![source_id], row_to_song)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    /// Removes the source and any songs not referenced by another source.
    /// Returns the removed orphan songs so the caller can delete their files from disk.
    pub fn delete_source(&mut self, source_id: i64) -> Result<(Source, Vec<Song>)> {
        let source = self
            .get_source(source_id)?
            .ok_or_else(|| anyhow::anyhow!("No existe ningún enlace con ID {source_id}"))?;
        let orphans = self.find_orphan_songs_if_source_deleted(source_id)?;

        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM sources WHERE id = ?1", params![source_id])?;
        for song in &orphans {
            tx.execute(
                "DELETE FROM songs WHERE video_id = ?1",
                params![song.video_id],
            )?;
        }
        tx.commit()?;

        Ok((source, orphans))
    }

    // Song management

    pub fn get_song(&self, video_id: &str) -> Result<Option<Song>> {
        self.conn
            .query_row(
                "SELECT video_id, title, artist, uploader, album, duration_secs,
                        webpage_url, excluded, downloaded, audio_path, cover_path,
                        last_error, created_at, updated_at
                 FROM songs WHERE video_id = ?1",
                params![video_id],
                row_to_song,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_songs_for_source(&self, source_id: i64) -> Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT so.video_id, so.title, so.artist, so.uploader, so.album, so.duration_secs,
                    so.webpage_url, so.excluded, so.downloaded, so.audio_path, so.cover_path,
                    so.last_error, so.created_at, so.updated_at
             FROM songs so
             INNER JOIN source_songs ss ON ss.video_id = so.video_id
             WHERE ss.source_id = ?1
             ORDER BY ss.position ASC, so.title ASC",
        )?;
        let rows = stmt.query_map(params![source_id], row_to_song)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn list_all_songs(
        &self,
        source_id: Option<i64>,
        profile_filter: Option<ProfileKind>,
        status_filter: SongStatusFilter,
        search: Option<&str>,
    ) -> Result<Vec<SongView>> {
        let mut stmt = self.conn.prepare(
            "SELECT so.video_id, so.title, so.artist, so.uploader, so.album, so.duration_secs,
                    so.webpage_url, so.excluded, so.downloaded, so.audio_path, so.cover_path,
                    so.last_error, so.created_at, so.updated_at,
                    s.id, s.name, COALESCE(ss.target_profile, s.profile) AS effective_profile
             FROM songs so
             INNER JOIN source_songs ss ON ss.video_id = so.video_id
             INNER JOIN sources s ON s.id = ss.source_id
             WHERE (?1 IS NULL OR s.id = ?1)
               AND (?2 IS NULL OR s.profile = ?2 OR ss.target_profile = ?2)
             GROUP BY so.video_id
             ORDER BY s.id ASC, ss.position ASC, so.title ASC",
        )?;
        let profile_str = profile_filter.map(|p| p.as_str().to_string());
        let search_lower = search
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let rows = stmt.query_map(params![source_id, profile_str], |row| {
            let song = row_to_song(row)?;
            let src_id: i64 = row.get(14)?;
            let src_name: String = row.get(15)?;
            let profile_raw: String = row.get(16)?;
            let profile = ProfileKind::from_str(&profile_raw).unwrap_or(ProfileKind::Album);
            Ok(SongView {
                song,
                source_id: src_id,
                source_name: src_name,
                profile,
            })
        })?;

        let mut list = Vec::new();
        for row in rows {
            let view = row?;
            let status_match = match status_filter {
                SongStatusFilter::All => true,
                SongStatusFilter::Downloaded => !view.song.excluded && view.song.downloaded,
                SongStatusFilter::Pending => !view.song.excluded && !view.song.downloaded,
                SongStatusFilter::Excluded => view.song.excluded,
            };
            if !status_match {
                continue;
            }
            if let Some(ref q) = search_lower {
                let hay = format!(
                    "{} {} {} {} {}",
                    view.song.title,
                    view.song.display_artist(),
                    view.song.display_album(),
                    view.source_name,
                    view.song.video_id
                )
                .to_ascii_lowercase();
                if !hay.contains(q) {
                    continue;
                }
            }
            list.push(view);
        }
        Ok(list)
    }

    pub fn set_song_excluded(&self, video_id: &str, excluded: bool) -> Result<Song> {
        let now = now_ts();
        let changed = self.conn.execute(
            "UPDATE songs SET excluded = ?1, updated_at = ?2 WHERE video_id = ?3",
            params![i32::from(excluded), now, video_id],
        )?;
        if changed == 0 {
            bail!("No se encontró ninguna canción con ID '{video_id}'");
        }
        self.get_song(video_id)?
            .ok_or_else(|| anyhow::anyhow!("No se pudo leer la canción actualizada"))
    }

    pub fn toggle_song_excluded(&self, video_id: &str) -> Result<Song> {
        let song = self
            .get_song(video_id)?
            .ok_or_else(|| anyhow::anyhow!("No se encontró ninguna canción con ID '{video_id}'"))?;
        self.set_song_excluded(video_id, !song.excluded)
    }

    pub fn mark_song_downloaded(
        &self,
        video_id: &str,
        audio_path: &Path,
        cover_path: Option<&Path>,
        title: Option<&str>,
        artist: Option<&str>,
        album: Option<&str>,
    ) -> Result<()> {
        let now = now_ts();
        let audio_str = audio_path.to_string_lossy().to_string();
        let cover_str = cover_path.map(|p| p.to_string_lossy().to_string());
        self.conn.execute(
            "UPDATE songs
             SET downloaded = 1,
                 audio_path = ?1,
                 cover_path = ?2,
                 title = COALESCE(NULLIF(?3, ''), title),
                 artist = COALESCE(NULLIF(?4, ''), artist),
                 album = COALESCE(NULLIF(?5, ''), album),
                 last_error = NULL,
                 updated_at = ?6
             WHERE video_id = ?7",
            params![audio_str, cover_str, title, artist, album, now, video_id],
        )?;
        Ok(())
    }

    pub fn clear_song_local_files(&self, video_id: &str) -> Result<()> {
        let now = now_ts();
        self.conn.execute(
            "UPDATE songs
             SET downloaded = 0,
                 audio_path = NULL,
                 cover_path = NULL,
                 updated_at = ?1
             WHERE video_id = ?2",
            params![now, video_id],
        )?;
        Ok(())
    }

    pub fn set_song_error(&self, video_id: &str, err: &str) -> Result<()> {
        let now = now_ts();
        self.conn.execute(
            "UPDATE songs SET last_error = ?1, updated_at = ?2 WHERE video_id = ?3",
            params![err, now, video_id],
        )?;
        Ok(())
    }

    pub fn get_excluded_songs_with_files(&self) -> Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT video_id, title, artist, uploader, album, duration_secs,
                    webpage_url, excluded, downloaded, audio_path, cover_path,
                    last_error, created_at, updated_at
             FROM songs
             WHERE excluded = 1
               AND (downloaded = 1 OR audio_path IS NOT NULL OR cover_path IS NOT NULL)",
        )?;
        let rows = stmt.query_map([], row_to_song)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_downloaded_non_excluded_songs(&self, source_id: Option<i64>) -> Result<Vec<Song>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT so.video_id, so.title, so.artist, so.uploader, so.album,
                    so.duration_secs, so.webpage_url, so.excluded, so.downloaded,
                    so.audio_path, so.cover_path, so.last_error, so.created_at, so.updated_at
             FROM songs so
             INNER JOIN source_songs ss ON ss.video_id = so.video_id
             INNER JOIN sources s ON s.id = ss.source_id
             WHERE so.excluded = 0
               AND so.downloaded = 1
               AND s.enabled = 1
               AND (?1 IS NULL OR s.id = ?1)",
        )?;
        let rows = stmt.query_map(params![source_id], row_to_song)?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn get_pending_download_jobs(&self, source_id: Option<i64>) -> Result<Vec<DownloadJob>> {
        let mut stmt = self.conn.prepare(
            "SELECT so.video_id, so.title, so.artist, so.uploader, so.album, so.duration_secs,
                    so.webpage_url, so.excluded, so.downloaded, so.audio_path, so.cover_path,
                    so.last_error, so.created_at, so.updated_at,
                    s.id, s.name, COALESCE(ss.target_profile, s.profile) AS effective_profile,
                    ss.release_title
             FROM songs so
             INNER JOIN source_songs ss ON ss.video_id = so.video_id
             INNER JOIN sources s ON s.id = ss.source_id
             WHERE so.excluded = 0
               AND so.downloaded = 0
               AND s.enabled = 1
               AND (?1 IS NULL OR s.id = ?1)
             GROUP BY so.video_id
             ORDER BY s.id ASC, ss.position ASC",
        )?;
        let rows = stmt.query_map(params![source_id], |row| {
            let song = row_to_song(row)?;
            let src_id: i64 = row.get(14)?;
            let src_name: String = row.get(15)?;
            let profile_raw: String = row.get(16)?;
            let release_title: Option<String> = row.get(17)?;
            let profile = ProfileKind::from_str(&profile_raw).unwrap_or(ProfileKind::Album);
            Ok(DownloadJob {
                song,
                source_id: src_id,
                source_name: src_name,
                profile,
                album_fallback: release_title,
            })
        })?;
        let mut jobs = Vec::new();
        for row in rows {
            jobs.push(row?);
        }
        Ok(jobs)
    }

    pub fn global_counts(&self) -> Result<GlobalCounts> {
        let sources: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))?;
        let (total_songs, downloaded, pending, excluded): (i64, i64, i64, i64) =
            self.conn.query_row(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN excluded = 0 AND downloaded = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN excluded = 0 AND downloaded = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN excluded = 1 THEN 1 ELSE 0 END), 0)
                 FROM songs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        Ok(GlobalCounts {
            sources: sources as usize,
            total_songs: total_songs as usize,
            downloaded: downloaded as usize,
            pending: pending as usize,
            excluded: excluded as usize,
        })
    }
}

fn row_to_source(row: &rusqlite::Row<'_>) -> rusqlite::Result<Source> {
    let profile_raw: String = row.get(3)?;
    let profile = ProfileKind::from_str(&profile_raw).unwrap_or(ProfileKind::Album);
    Ok(Source {
        id: row.get(0)?,
        url: row.get(1)?,
        name: row.get(2)?,
        profile,
        enabled: row.get::<_, i64>(4)? != 0,
        created_at: row.get(5)?,
        last_synced_at: row.get(6)?,
    })
}

fn row_to_song(row: &rusqlite::Row<'_>) -> rusqlite::Result<Song> {
    Ok(Song {
        video_id: row.get(0)?,
        title: row.get(1)?,
        artist: row.get(2)?,
        uploader: row.get(3)?,
        album: row.get(4)?,
        duration_secs: row.get(5)?,
        webpage_url: row.get(6)?,
        excluded: row.get::<_, i64>(7)? != 0,
        downloaded: row.get::<_, i64>(8)? != 0,
        audio_path: row.get(9)?,
        cover_path: row.get(10)?,
        last_error: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

fn now_ts() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_track(id: &str, title: &str) -> DiscoveredTrack {
        DiscoveredTrack {
            video_id: id.to_string(),
            title: title.to_string(),
            artist: Some("Daft Punk".to_string()),
            uploader: Some("Daft Punk".to_string()),
            album: Some("Discovery".to_string()),
            duration_secs: Some(240),
            webpage_url: format!("https://music.youtube.com/watch?v={id}"),
        }
    }

    #[test]
    fn settings_persist_music_dir_concurrency_and_ip_mode() {
        let dir = tempdir().unwrap();
        let db = Database::open(&dir.path().join("tetusic.db")).unwrap();

        let defaults = db.get_settings().unwrap();
        assert_eq!(defaults.concurrency, 1);
        assert_eq!(defaults.ip_mode, IpMode::Ipv4);
        assert_eq!(defaults.language, LanguagePref::System);
        assert!(defaults.music_dir.is_none());
        assert!(defaults.clean_empty_dirs);

        let saved = db.set_music_dir(Path::new("/tmp/my-music")).unwrap();
        assert_eq!(saved, PathBuf::from("/tmp/my-music"));
        assert_eq!(db.set_concurrency(3).unwrap(), 3);
        assert!(db.set_concurrency(4).is_err());
        assert!(db.set_concurrency(0).is_err());
        assert_eq!(db.set_ip_mode(IpMode::Auto).unwrap(), IpMode::Auto);
        assert_eq!(db.set_language(LanguagePref::En).unwrap(), LanguagePref::En);

        let loaded = db.get_settings().unwrap();
        assert_eq!(loaded.music_dir, Some(PathBuf::from("/tmp/my-music")));
        assert_eq!(loaded.concurrency, 3);
        assert_eq!(loaded.ip_mode, IpMode::Auto);
        assert_eq!(loaded.language, LanguagePref::En);
    }

    #[test]
    fn migrates_legacy_sources_schema_for_discography() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("legacy.db");

        // Create a legacy v0.1 schema without 'discography' or target_profile
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE sources (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     url TEXT NOT NULL UNIQUE,
                     name TEXT NOT NULL,
                     profile TEXT NOT NULL CHECK (profile IN ('album', 'single', 'mix')),
                     enabled INTEGER NOT NULL DEFAULT 1,
                     created_at TEXT NOT NULL,
                     last_synced_at TEXT
                 );
                 CREATE TABLE songs (
                     video_id TEXT PRIMARY KEY,
                     title TEXT NOT NULL,
                     artist TEXT,
                     uploader TEXT,
                     album TEXT,
                     duration_secs INTEGER,
                     webpage_url TEXT NOT NULL,
                     excluded INTEGER NOT NULL DEFAULT 0,
                     downloaded INTEGER NOT NULL DEFAULT 0,
                     audio_path TEXT,
                     cover_path TEXT,
                     last_error TEXT,
                     created_at TEXT NOT NULL,
                     updated_at TEXT NOT NULL
                 );
                 CREATE TABLE source_songs (
                     source_id INTEGER NOT NULL,
                     video_id TEXT NOT NULL,
                     position INTEGER NOT NULL DEFAULT 0,
                     PRIMARY KEY (source_id, video_id)
                 );
                 INSERT INTO sources (url, name, profile, enabled, created_at)
                 VALUES ('https://music.youtube.com/playlist?list=OLD', 'Old Album', 'album', 1, '2026-01-01 00:00:00');",
            )
            .unwrap();
        }

        let mut db = Database::open(&db_path).unwrap();
        let sources = db.list_sources(None).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].source.name, "Old Album");

        // Adding a discography source succeeds after migration
        let rel = DiscoveredRelease {
            release_id: "OLAK_1".to_string(),
            release_url: "https://www.youtube.com/playlist?list=OLAK_1".to_string(),
            title: "Angels".to_string(),
            release_profile: Some(ProfileKind::Album),
        };
        let dsc = db
            .add_discography_source(
                "https://www.youtube.com/@kanromusic/releases",
                "Kanro",
                &[rel],
                &HashSet::new(),
            )
            .unwrap();
        assert_eq!(dsc.profile, ProfileKind::Discography);
    }

    #[test]
    fn shared_song_survives_deleting_one_source() {
        let dir = tempdir().unwrap();
        let mut db = Database::open(&dir.path().join("tetusic.db")).unwrap();

        let t1 = sample_track("vid1", "One More Time");
        let t2 = sample_track("vid2", "Aerodynamic");
        let t3 = sample_track("vid3", "Digital Love");

        let mut excluded = HashSet::new();
        excluded.insert("vid2".to_string());

        let s1 = db
            .add_source_with_tracks(
                "https://music.youtube.com/playlist?list=A",
                "Discovery",
                ProfileKind::Album,
                &[t1.clone(), t2.clone()],
                &excluded,
            )
            .unwrap();
        let _s2 = db
            .add_source_with_tracks(
                "https://music.youtube.com/playlist?list=B",
                "Mix Favs",
                ProfileKind::Mix,
                &[t1.clone(), t3.clone()],
                &HashSet::new(),
            )
            .unwrap();

        let preview = db.preview_source_deletion(s1.id).unwrap();
        assert_eq!(preview.total_linked_songs, 2);
        assert_eq!(preview.orphan_songs, 1);
        assert_eq!(preview.shared_songs_kept, 1);

        let (_, orphans) = db.delete_source(s1.id).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].video_id, "vid2");
        assert!(db.get_song("vid1").unwrap().is_some());
        assert!(db.get_song("vid2").unwrap().is_none());
        assert!(db.get_song("vid3").unwrap().is_some());
    }
}
