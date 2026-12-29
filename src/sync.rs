use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::Result;

use crate::db::Database;
use crate::i18n::Lang;
use crate::logger::Logger;
use crate::models::{
    DownloadJob, IpMode, LogLevel, ProfileKind, Song, Source, SyncEvent, SyncSummary,
    validate_concurrency,
};
use crate::ytdlp;

#[derive(Clone)]
pub struct SyncOptions {
    pub db_path: PathBuf,
    pub music_dir: PathBuf,
    pub source_id: Option<i64>,
    pub concurrency: u8,
    pub ip_mode: IpMode,
    pub lang: Lang,
    pub clean_empty_dirs: bool,
    pub dry_run: bool,
    pub verbose: bool,
    pub logger: Logger,
    pub cancel: Arc<AtomicBool>,
}

pub fn run_sync<F>(opts: SyncOptions, emit: F) -> Result<SyncSummary>
where
    F: Fn(SyncEvent) + Send + Sync,
{
    let concurrency = validate_concurrency(opts.concurrency)? as usize;
    ytdlp::ensure_ytdlp()?;

    let mut db = Database::open(&opts.db_path)?;
    let mut summary = SyncSummary::default();

    let log_emit = |level: LogLevel, msg: String| {
        let entry = opts.logger.log(level, msg);
        emit(SyncEvent::Log(entry));
    };

    let sources = db.list_enabled_sources(opts.source_id)?;
    let lang = opts.lang;
    if sources.is_empty() {
        if let Some(id) = opts.source_id {
            anyhow::bail!(
                "{} {id}",
                lang.pick(
                    "No existe ningún enlace activo con ID",
                    "No active link found with ID"
                )
            );
        }
        log_emit(
            LogLevel::Info,
            lang.pick(
                "No hay enlaces registrados para sincronizar.",
                "No links registered to sync.",
            )
            .to_string(),
        );
        emit(SyncEvent::Finished(summary.clone()));
        return Ok(summary);
    }

    let mode_tag = if opts.dry_run {
        lang.pick(" [SIMULACIÓN]", " [DRY-RUN]")
    } else {
        ""
    };
    log_emit(
        LogLevel::Info,
        match lang {
            Lang::Es => format!(
                "Iniciando sincronización{mode_tag}: {} enlace(s), concurrencia {concurrency}, IP {}, destino '{}'",
                sources.len(),
                opts.ip_mode.display_name(lang),
                opts.music_dir.display()
            ),
            Lang::En => format!(
                "Starting sync{mode_tag}: {} link(s), concurrency {concurrency}, IP {}, target '{}'",
                sources.len(),
                opts.ip_mode.display_name(lang),
                opts.music_dir.display()
            ),
        },
    );

    // Phase 1: Inspect enabled sources with yt-dlp
    emit(SyncEvent::Phase(match lang {
        Lang::Es => format!("Verificando {} enlace(s) con yt-dlp...", sources.len()),
        Lang::En => format!("Checking {} link(s) with yt-dlp...", sources.len()),
    }));
    for (idx, source) in sources.iter().enumerate() {
        if opts.cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            log_emit(LogLevel::Warn, "Sincronización cancelada.".to_string());
            emit(SyncEvent::Finished(summary.clone()));
            return Ok(summary);
        }

        emit(SyncEvent::Progress {
            completed: idx,
            total: sources.len(),
        });
        log_emit(
            LogLevel::Info,
            format!(
                "Verificando enlace #{} [{}]: {}",
                source.id,
                source.profile.display_name(),
                source.name
            ),
        );

        if source.profile == ProfileKind::Discography {
            match ytdlp::inspect_discography(&source.url, opts.ip_mode) {
                Ok(validated) => {
                    summary.sources_checked += 1;
                    if !validated.releases.is_empty() {
                        if opts.dry_run {
                            log_emit(
                                LogLevel::Info,
                                format!(
                                    "  {} lanzamiento(s) detectados en discografía '{}'",
                                    validated.releases.len(),
                                    source.name
                                ),
                            );
                        } else {
                            let new_releases =
                                db.upsert_discography_releases(source.id, &validated.releases)?;
                            if new_releases > 0 {
                                log_emit(
                                    LogLevel::Info,
                                    format!(
                                        "  {} nuevo(s) lanzamiento(s) encontrados en '{}'",
                                        new_releases, source.name
                                    ),
                                );
                            }
                            let pending_releases = db.list_uninspected_releases(source.id)?;
                            let total_rel = pending_releases.len();
                            for (r_idx, rel) in pending_releases.iter().enumerate() {
                                if opts.cancel.load(Ordering::Relaxed) {
                                    summary.cancelled = true;
                                    log_emit(
                                        LogLevel::Warn,
                                        "Sincronización cancelada durante inspección de discografía.".to_string(),
                                    );
                                    emit(SyncEvent::Finished(summary.clone()));
                                    return Ok(summary);
                                }
                                emit(SyncEvent::Phase(format!(
                                    "Discografía '{}': analizando lanzamiento {}/{} ({})",
                                    source.name,
                                    r_idx + 1,
                                    total_rel,
                                    rel.release_title
                                )));
                                emit(SyncEvent::Progress {
                                    completed: r_idx,
                                    total: total_rel,
                                });
                                match ytdlp::inspect_source(&rel.release_url, opts.ip_mode) {
                                    Ok(rel_validated) => {
                                        let classified = rel.release_profile.unwrap_or_else(|| {
                                            ytdlp::classify_release(
                                                &rel.release_title,
                                                &rel_validated.title,
                                                &rel_validated.tracks,
                                            )
                                        });
                                        let added = db.mark_release_inspected(
                                            source.id,
                                            &rel.release_id,
                                            classified,
                                            &rel.release_title,
                                            &rel_validated.tracks,
                                        )?;
                                        summary.tracks_discovered += added;
                                        log_emit(
                                            LogLevel::Info,
                                            format!(
                                                "  [{}] '{}' → {} pista(s)",
                                                classified.short_tag(),
                                                rel.release_title,
                                                rel_validated.tracks.len()
                                            ),
                                        );
                                        emit(SyncEvent::DataChanged);
                                    }
                                    Err(err) => {
                                        summary.errors += 1;
                                        log_emit(
                                            LogLevel::Error,
                                            format!(
                                                "  Error inspeccionando lanzamiento '{}': {err}",
                                                rel.release_title
                                            ),
                                        );
                                    }
                                }
                            }
                            db.update_source_last_synced(source.id)?;
                            emit(SyncEvent::DataChanged);
                        }
                    } else if !validated.tracks.is_empty() && !opts.dry_run {
                        let newly_added = db.upsert_source_tracks(source.id, &validated.tracks)?;
                        db.update_source_last_synced(source.id)?;
                        summary.tracks_discovered += newly_added;
                        emit(SyncEvent::DataChanged);
                    }
                }
                Err(err) => {
                    summary.errors += 1;
                    log_emit(
                        LogLevel::Error,
                        format!(
                            "Error verificando discografía '{}' (#{}): {err}",
                            source.name, source.id
                        ),
                    );
                }
            }
        } else {
            match ytdlp::inspect_source(&source.url, opts.ip_mode) {
                Ok(validated) => {
                    summary.sources_checked += 1;
                    if opts.dry_run {
                        log_emit(
                            LogLevel::Info,
                            format!(
                                "  {} pista(s) detectadas en '{}'",
                                validated.tracks.len(),
                                source.name
                            ),
                        );
                    } else {
                        let newly_added = db.upsert_source_tracks(source.id, &validated.tracks)?;
                        db.update_source_last_synced(source.id)?;
                        summary.tracks_discovered += newly_added;
                        if newly_added > 0 {
                            log_emit(
                                LogLevel::Info,
                                format!(
                                    "  {} nueva(s) pista(s) descubiertas en '{}' (total: {})",
                                    newly_added,
                                    source.name,
                                    validated.tracks.len()
                                ),
                            );
                        }
                        emit(SyncEvent::DataChanged);
                    }
                }
                Err(err) => {
                    summary.errors += 1;
                    log_emit(
                        LogLevel::Error,
                        format!("Error verificando '{}' (#{}): {err}", source.name, source.id),
                    );
                }
            }
        }
    }

    // Phase 2: Delete local files of excluded songs
    emit(SyncEvent::Phase(
        lang.pick(
            "Limpiando canciones excluidas...",
            "Cleaning up excluded songs...",
        )
        .to_string(),
    ));
    let excluded_with_files = db.get_excluded_songs_with_files()?;
    for song in excluded_with_files {
        if opts.dry_run {
            log_emit(
                LogLevel::Del,
                format!(
                    "[SIMULACIÓN] Se eliminaría canción excluida: {} - {}",
                    song.display_artist(),
                    song.title
                ),
            );
            summary.deleted_excluded += 1;
        } else {
            let deleted = delete_song_files(&song, &opts.music_dir, opts.clean_empty_dirs)?;
            db.clear_song_local_files(&song.video_id)?;
            summary.deleted_excluded += 1;
            log_emit(
                LogLevel::Del,
                format!(
                    "Eliminada excluida: {} - {} ({deleted} archivo(s))",
                    song.display_artist(),
                    song.title
                ),
            );
            emit(SyncEvent::DataChanged);
        }
    }

    // Phase 3: Reconcile downloaded tracks on disk
    emit(SyncEvent::Phase(
        lang.pick(
            "Comprobando integridad de archivos en disco...",
            "Verifying local files on disk...",
        )
        .to_string(),
    ));
    let downloaded_songs = db.get_downloaded_non_excluded_songs(opts.source_id)?;
    for song in downloaded_songs {
        let audio_exists = song
            .audio_path
            .as_deref()
            .map(|p| Path::new(p).exists())
            .unwrap_or(false);
        if audio_exists {
            summary.already_present += 1;
        } else {
            log_emit(
                LogLevel::Warn,
                format!(
                    "Archivo faltante en disco para '{} - {}', se volverá a descargar.",
                    song.display_artist(),
                    song.title
                ),
            );
            if !opts.dry_run {
                db.clear_song_local_files(&song.video_id)?;
                emit(SyncEvent::DataChanged);
            }
        }
    }

    // Phase 4: Download pending tracks concurrently (1..=3 workers)
    let pending_jobs = db.get_pending_download_jobs(opts.source_id)?;
    let total_jobs = pending_jobs.len();

    if total_jobs == 0 {
        log_emit(
            LogLevel::Ok,
            format!(
                "Todo al día. Existentes: {}, excluidas borradas: {}, errores: {}.",
                summary.already_present, summary.deleted_excluded, summary.errors
            ),
        );
        emit(SyncEvent::Progress {
            completed: 1,
            total: 1,
        });
        emit(SyncEvent::Finished(summary.clone()));
        return Ok(summary);
    }

    if opts.dry_run {
        for job in &pending_jobs {
            log_emit(
                LogLevel::Down,
                format!(
                    "[SIMULACIÓN] Se descargaría [{}]: {} - {}",
                    job.profile.display_name(),
                    job.song.display_artist(),
                    job.song.title
                ),
            );
        }
        emit(SyncEvent::Finished(summary.clone()));
        return Ok(summary);
    }

    emit(SyncEvent::Phase(match lang {
        Lang::Es => format!("Descargando {total_jobs} canción(es) con {concurrency} worker(s)..."),
        Lang::En => format!("Downloading {total_jobs} track(s) with {concurrency} worker(s)..."),
    }));
    emit(SyncEvent::Progress {
        completed: 0,
        total: total_jobs,
    });

    let queue = Arc::new(Mutex::new(VecDeque::from(pending_jobs)));
    let completed_count = Arc::new(AtomicUsize::new(0));
    let downloaded_count = Arc::new(AtomicUsize::new(0));
    let error_count = Arc::new(AtomicUsize::new(0));
    let worker_count = concurrency.min(total_jobs);

    thread::scope(|scope| {
        for slot in 0..worker_count {
            let queue = Arc::clone(&queue);
            let completed_count = Arc::clone(&completed_count);
            let downloaded_count = Arc::clone(&downloaded_count);
            let error_count = Arc::clone(&error_count);
            let opts = &opts;
            let emit = &emit;

            scope.spawn(move || {
                let worker_db = match Database::open(&opts.db_path) {
                    Ok(db) => db,
                    Err(err) => {
                        let entry = opts
                            .logger
                            .log(LogLevel::Error, format!("Worker {}: error BD: {err}", slot + 1));
                        emit(SyncEvent::Log(entry));
                        error_count.fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                };

                loop {
                    if opts.cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let next_job: Option<DownloadJob> = {
                        let mut guard = queue.lock().unwrap();
                        guard.pop_front()
                    };
                    let Some(job) = next_job else {
                        break;
                    };

                    let display_label = format!(
                        "[{}] {} - {}",
                        job.profile.short_tag(),
                        job.song.display_artist(),
                        job.song.title
                    );
                    emit(SyncEvent::WorkerUpdate {
                        slot,
                        label: Some(display_label.clone()),
                    });
                    let down_entry = opts.logger.log(
                        LogLevel::Down,
                        format!("W{} descargando {display_label}", slot + 1),
                    );
                    emit(SyncEvent::Log(down_entry));

                    match ytdlp::download_track(&job, &opts.music_dir, opts.ip_mode, &opts.cancel) {
                        Ok(outcome) => {
                            if opts.verbose {
                                for line in &outcome.raw_output {
                                    if !line.starts_with("TETUSIC_") && !line.trim().is_empty() {
                                        let entry = opts.logger.log(
                                            LogLevel::Info,
                                            format!("  [yt-dlp W{}] {line}", slot + 1),
                                        );
                                        emit(SyncEvent::Log(entry));
                                    }
                                }
                            }
                            if let Err(err) = worker_db.mark_song_downloaded(
                                &job.song.video_id,
                                &outcome.audio_path,
                                outcome.cover_path.as_deref(),
                                outcome.title.as_deref(),
                                outcome.artist.as_deref(),
                                outcome.album.as_deref(),
                            ) {
                                error_count.fetch_add(1, Ordering::Relaxed);
                                let entry = opts.logger.log(
                                    LogLevel::Error,
                                    format!(
                                        "Error guardando estado en BD para {}: {err}",
                                        job.song.title
                                    ),
                                );
                                emit(SyncEvent::Log(entry));
                            } else {
                                downloaded_count.fetch_add(1, Ordering::Relaxed);
                                let rel = outcome
                                    .audio_path
                                    .strip_prefix(&opts.music_dir)
                                    .unwrap_or(&outcome.audio_path);
                                let cover_note = if outcome.cover_path.is_some() {
                                    " (+ cover)"
                                } else {
                                    ""
                                };
                                let entry = opts.logger.log(
                                    LogLevel::Ok,
                                    format!("Guardado{cover_note}: {}", rel.display()),
                                );
                                emit(SyncEvent::Log(entry));
                                emit(SyncEvent::DataChanged);
                            }
                        }
                        Err(err) => {
                            if opts.cancel.load(Ordering::Relaxed) {
                                let entry = opts.logger.log(
                                    LogLevel::Warn,
                                    format!("W{} cancelado durante '{}'", slot + 1, job.song.title),
                                );
                                emit(SyncEvent::Log(entry));
                                break;
                            }
                            error_count.fetch_add(1, Ordering::Relaxed);
                            let _ = worker_db.set_song_error(&job.song.video_id, &err.to_string());
                            let entry = opts.logger.log(
                                LogLevel::Error,
                                format!("Fallo descargando '{display_label}': {err}"),
                            );
                            emit(SyncEvent::Log(entry));
                            emit(SyncEvent::DataChanged);
                        }
                    }

                    let done = completed_count.fetch_add(1, Ordering::Relaxed) + 1;
                    emit(SyncEvent::Progress {
                        completed: done,
                        total: total_jobs,
                    });
                    emit(SyncEvent::WorkerUpdate { slot, label: None });
                }

                emit(SyncEvent::WorkerUpdate { slot, label: None });
            });
        }
    });

    summary.downloaded = downloaded_count.load(Ordering::Relaxed);
    summary.errors += error_count.load(Ordering::Relaxed);
    summary.cancelled = opts.cancel.load(Ordering::Relaxed);

    let final_level = if summary.cancelled || summary.errors > 0 {
        LogLevel::Warn
    } else {
        LogLevel::Ok
    };
    log_emit(
        final_level,
        match lang {
            Lang::Es => format!(
                "Sincronización finalizada{}: {} descargada(s), {} ya existentes, {} excluida(s) borradas, {} error(es).",
                if summary.cancelled { " (cancelada)" } else { "" },
                summary.downloaded,
                summary.already_present,
                summary.deleted_excluded,
                summary.errors
            ),
            Lang::En => format!(
                "Sync finished{}: {} downloaded, {} already present, {} excluded deleted, {} error(s).",
                if summary.cancelled { " (cancelled)" } else { "" },
                summary.downloaded,
                summary.already_present,
                summary.deleted_excluded,
                summary.errors
            ),
        },
    );
    emit(SyncEvent::Finished(summary.clone()));
    Ok(summary)
}

pub fn delete_source_with_files(
    db: &mut Database,
    source_id: i64,
    music_dir: &Path,
    clean_empty_dirs: bool,
    logger: &Logger,
) -> Result<(Source, usize, usize)> {
    let (source, orphans) = db.delete_source(source_id)?;
    let mut files_removed = 0usize;
    for song in &orphans {
        files_removed += delete_song_files(song, music_dir, clean_empty_dirs)?;
    }
    logger.log(
        LogLevel::Del,
        format!(
            "Enlace eliminado #{} [{}] '{}' ({} pista(s) huérfanas, {} archivo(s) eliminados del disco)",
            source.id,
            source.profile.display_name(),
            source.name,
            orphans.len(),
            files_removed
        ),
    );
    Ok((source, orphans.len(), files_removed))
}

pub fn exclude_and_delete_song_now(
    db: &Database,
    video_id: &str,
    music_dir: &Path,
    clean_empty_dirs: bool,
    logger: &Logger,
) -> Result<(Song, usize)> {
    let song = db.set_song_excluded(video_id, true)?;
    let files_removed = delete_song_files(&song, music_dir, clean_empty_dirs)?;
    db.clear_song_local_files(video_id)?;
    logger.log(
        LogLevel::Del,
        format!(
            "Excluida y borrada al instante: {} - {} ({files_removed} archivo(s))",
            song.display_artist(),
            song.title
        ),
    );
    let updated = db.get_song(video_id)?.unwrap_or(song);
    Ok((updated, files_removed))
}

pub fn delete_song_files(
    song: &Song,
    music_dir: &Path,
    clean_empty_dirs: bool,
) -> Result<usize> {
    let mut removed = 0usize;
    let mut parent_dirs: Vec<PathBuf> = Vec::new();

    if let Some(ref audio_str) = song.audio_path {
        let audio = PathBuf::from(audio_str);
        if audio.exists() {
            fs::remove_file(&audio)?;
            removed += 1;
            if let Some(p) = audio.parent() {
                parent_dirs.push(p.to_path_buf());
            }
        }
        // Fallback sibling cover cleanup even if cover_path was not stored
        if song.cover_path.is_none()
            && let Some(cover) = ytdlp::derive_sibling_cover_path(&audio)
            && cover.exists()
        {
            fs::remove_file(&cover)?;
            removed += 1;
            if let Some(p) = cover.parent() {
                parent_dirs.push(p.to_path_buf());
            }
        }
    }

    if let Some(ref cover_str) = song.cover_path {
        let cover = PathBuf::from(cover_str);
        if cover.exists() {
            fs::remove_file(&cover)?;
            removed += 1;
            if let Some(p) = cover.parent() {
                parent_dirs.push(p.to_path_buf());
            }
        }
    }

    if clean_empty_dirs {
        for dir in parent_dirs {
            prune_empty_parents(&dir, music_dir);
        }
    }

    Ok(removed)
}

pub fn prune_empty_parents(start_dir: &Path, stop_root: &Path) {
    let stop_canon = fs::canonicalize(stop_root).unwrap_or_else(|_| stop_root.to_path_buf());
    let mut current = start_dir.to_path_buf();

    while current.exists() {
        let cur_canon = fs::canonicalize(&current).unwrap_or_else(|_| current.clone());
        if cur_canon == stop_canon || !cur_canon.starts_with(&stop_canon) {
            break;
        }
        match fs::read_dir(&current) {
            Ok(mut entries) => {
                if entries.next().is_none() {
                    if fs::remove_dir(&current).is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
            Err(_) => break,
        }
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent.to_path_buf();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DiscoveredTrack, ProfileKind};
    use std::collections::HashSet;
    use tempfile::tempdir;

    #[test]
    fn deletes_audio_cover_and_empty_parents_without_removing_root() {
        let tmp = tempdir().unwrap();
        let music_dir = tmp.path().join("music");
        let album_dir = music_dir.join("Daft Punk").join("Albums").join("Discovery");
        fs::create_dir_all(&album_dir).unwrap();

        let audio = album_dir.join("Daft Punk - One More Time.opus");
        let cover = album_dir.join("cover.Daft Punk - One More Time.jpg");
        fs::write(&audio, b"fake opus").unwrap();
        fs::write(&cover, b"fake jpg").unwrap();

        let db_path = tmp.path().join("tetusic.db");
        let logger = Logger::from_db_path(&db_path).unwrap();
        let mut db = Database::open(&db_path).unwrap();

        let track = DiscoveredTrack {
            video_id: "vid1".to_string(),
            title: "One More Time".to_string(),
            artist: Some("Daft Punk".to_string()),
            uploader: None,
            album: Some("Discovery".to_string()),
            duration_secs: Some(320),
            webpage_url: "https://music.youtube.com/watch?v=vid1".to_string(),
        };
        let src = db
            .add_source_with_tracks(
                "https://music.youtube.com/playlist?list=DISC",
                "Discovery",
                ProfileKind::Album,
                &[track],
                &HashSet::new(),
            )
            .unwrap();
        db.mark_song_downloaded("vid1", &audio, Some(&cover), None, None, None)
            .unwrap();

        let (_, orphans, removed) =
            delete_source_with_files(&mut db, src.id, &music_dir, true, &logger).unwrap();
        assert_eq!(orphans, 1);
        assert_eq!(removed, 2);
        assert!(!audio.exists());
        assert!(!cover.exists());
        assert!(!album_dir.exists());
        assert!(!music_dir.join("Daft Punk").exists());
        assert!(music_dir.exists());
    }
}
