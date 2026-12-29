use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};
use clap::{Args, Command as ClapCommand, Parser, Subcommand};

use crate::db::Database;
use crate::desktop;
use crate::i18n::{Lang, LanguagePref};
use crate::logger::{Logger, print_log_entry};
use crate::models::{
    IpMode, LogLevel, MAX_CONCURRENCY, MIN_CONCURRENCY, ProfileKind, SongStatus, SongStatusFilter,
    SyncEvent, validate_concurrency,
};
use crate::service::{self, InstallServiceOptions, ServiceScope};
use crate::sync::{self, SyncOptions};
use crate::theme;
use crate::tui::select_cli;
use crate::ytdlp;

#[derive(Debug, Parser)]
#[command(
    name = "tetusic",
    version,
    about = "Tetusic — Terminal music downloader and manager powered by yt-dlp and SQLite"
)]
pub struct Cli {
    /// Sync all enabled links in headless mode (no TUI)
    #[arg(long)]
    pub sync: bool,

    /// Concurrent downloads (1 to 3) for --sync
    #[arg(short = 'j', long = "concurrency", value_parser = parse_concurrency)]
    pub concurrency: Option<u8>,

    /// Simulate sync without downloading or deleting files (with --sync)
    #[arg(long)]
    pub dry_run: bool,

    /// Print detailed yt-dlp output into logs (with --sync)
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// IP mode for yt-dlp: ipv4 (-4, default), ipv6 (-6), or auto (both)
    #[arg(long = "ip-mode", global = true, env = "TETUSIC_IP_MODE", value_enum)]
    pub ip_mode: Option<IpMode>,

    /// Temporarily override the download folder for this run
    #[arg(long, global = true, env = "TETUSIC_DIR")]
    pub dir: Option<PathBuf>,

    /// Custom path to the SQLite database file
    #[arg(long, global = true, env = "TETUSIC_DB")]
    pub db: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Sync all links or a specific link by ID (headless mode)
    Sync {
        id: Option<i64>,
        #[arg(short = 'j', long = "concurrency", value_parser = parse_concurrency)]
        concurrency: Option<u8>,
        #[arg(long)]
        dry_run: bool,
        #[arg(short = 'v', long)]
        verbose: bool,
    },

    /// Add a new link with an explicit profile (album, single, mix, or discography)
    Add {
        #[arg(value_enum)]
        profile: ProfileKind,
        #[command(flatten)]
        args: AddLinkArgs,
    },

    /// Shortcut to add an Album link
    Album(AddLinkArgs),

    /// Shortcut to add a Single link
    Single(AddLinkArgs),

    /// Shortcut to add a Mix link
    Mix(AddLinkArgs),

    /// Shortcut to add a full artist Discography (auto Albums & Singles)
    Discography(AddLinkArgs),

    /// List saved links
    List {
        #[arg(value_enum)]
        profile: Option<ProfileKind>,
    },

    /// Remove a link and delete its downloaded files from disk
    Remove {
        id: i64,
        #[arg(short = 'y', long)]
        yes: bool,
    },

    /// List registered songs (excluded songs are always shown)
    Songs {
        source_id: Option<i64>,
        #[arg(long, value_enum)]
        profile: Option<ProfileKind>,
        #[arg(long, value_enum, default_value_t = SongStatusFilter::All)]
        status: SongStatusFilter,
        #[arg(short = 's', long)]
        search: Option<String>,
    },

    /// Exclude a song by its video_id
    Exclude {
        video_id: String,
        #[arg(long)]
        now: bool,
    },

    /// Re-include a previously excluded song
    Include { video_id: String },

    /// Inspect or modify settings stored in SQLite
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// View recent persistent logs
    Logs {
        #[arg(short = 'n', long, default_value_t = 50)]
        tail: usize,
        #[arg(long)]
        errors: bool,
    },

    /// Manage scheduled sync via systemd timer (user or system-wide)
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },

    /// Install or uninstall desktop integration (.desktop and icons)
    Desktop {
        #[command(subcommand)]
        action: DesktopAction,
    },

    /// Check dependencies (yt-dlp, ffmpeg), database, and settings
    Check,
}

#[derive(Debug, Args)]
pub struct AddLinkArgs {
    /// Playlist, album, video, or artist channel URL (validated with yt-dlp before saving)
    pub url: String,
    /// Optional custom alias for this link
    #[arg(short = 'n', long)]
    pub name: Option<String>,
    /// Open interactive checklist to uncheck unwanted tracks or releases
    #[arg(long)]
    pub select: bool,
    /// Download/sync this link immediately after saving
    #[arg(long)]
    pub sync: bool,
    /// Concurrent downloads (1 to 3) when used with --sync
    #[arg(short = 'j', long = "concurrency", value_parser = parse_concurrency)]
    pub concurrency: Option<u8>,
    /// Detailed yt-dlp output when used with --sync
    #[arg(short = 'v', long)]
    pub verbose: bool,
}

#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Show all current settings
    Show,
    /// Set and persist the download directory in SQLite
    Dir { path: PathBuf },
    /// Set default download concurrency (1 to 3)
    Concurrency {
        #[arg(value_parser = parse_concurrency)]
        value: u8,
    },
    /// Set default IP mode for yt-dlp (ipv4, ipv6, or auto)
    IpMode {
        #[arg(value_enum)]
        mode: IpMode,
    },
    /// Set application language (system, es, or en)
    Language {
        #[arg(value_enum)]
        language: LanguagePref,
    },
    /// Enable or disable empty directory cleanup when deleting files
    CleanEmptyDirs { enabled: bool },
}

#[derive(Debug, Subcommand)]
pub enum ServiceAction {
    /// Install and enable the systemd timer (user-level by default, or --system)
    Install {
        #[arg(long)]
        at: String,
        #[arg(short = 'j', long = "concurrency", value_parser = parse_concurrency)]
        concurrency: Option<u8>,
        /// Install system-wide in /etc/systemd/system/ (requires root/sudo)
        #[arg(long)]
        system: bool,
        /// Linux user that runs the sync job (only with --system; defaults to $SUDO_USER or root)
        #[arg(long, requires = "system")]
        user: Option<String>,
    },
    /// Show systemd timer status
    Status {
        /// Check the system-wide timer in /etc/systemd/system/
        #[arg(long)]
        system: bool,
    },
    /// Disable and remove systemd timer units
    Uninstall {
        /// Remove the system-wide timer from /etc/systemd/system/ (requires root/sudo)
        #[arg(long)]
        system: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DesktopAction {
    /// Install hicolor icons and tetusic.desktop
    Install {
        #[arg(long)]
        system: bool,
        #[arg(long)]
        exec: Option<PathBuf>,
    },
    /// Remove tetusic.desktop and installed icons
    Uninstall {
        #[arg(long)]
        system: bool,
    },
}

/// Applies localized Spanish or English help and version metadata to the Clap command tree.
pub fn localize_command(mut cmd: ClapCommand, lang: Lang) -> ClapCommand {
    let version_str: &'static str = Box::leak(crate::formatted_version(lang).into_boxed_str());
    cmd = cmd.version(version_str).long_version(version_str);

    if lang == Lang::En {
        return cmd.long_about(
            "Run 'tetusic' with no arguments to open the interactive TUI, or use '--sync' / subcommands for headless operation.",
        );
    }

    cmd = cmd
        .about("Tetusic — Descargador y gestor de música en terminal con yt-dlp y SQLite")
        .long_about(
            "Ejecuta 'tetusic' sin argumentos para abrir la TUI interactiva, o usa '--sync' / subcomandos para operar sin interfaz.",
        );

    let sub_abouts: &[(&str, &str)] = &[
        ("sync", "Sincroniza todos los enlaces o un enlace específico por ID (modo headless)"),
        ("add", "Agrega un nuevo enlace especificando el perfil (album, single, mix o discography)"),
        ("album", "Atajo rápido para agregar un enlace con perfil Album"),
        ("single", "Atajo rápido para agregar un enlace con perfil Single"),
        ("mix", "Atajo rápido para agregar un enlace con perfil Mix"),
        ("discography", "Atajo rápido para agregar la discografía completa de un artista (auto Albums/Singles)"),
        ("list", "Lista todos los enlaces guardados"),
        ("remove", "Elimina un enlace y borra sus archivos descargados del disco"),
        ("songs", "Lista canciones registradas (las excluidas siempre aparecen marcadas)"),
        ("exclude", "Marca una canción como excluida por su video_id"),
        ("include", "Quita la exclusión a una canción para que vuelva a descargarse"),
        ("config", "Consulta o modifica la configuración guardada en la base de datos"),
        ("logs", "Muestra los logs persistentes recientes"),
        ("service", "Administra la sincronización automática mediante systemd timer (usuario o sistema)"),
        ("desktop", "Instala o desinstala la integración de escritorio (.desktop e iconos)"),
        ("check", "Comprueba dependencias (yt-dlp, ffmpeg), base de datos y configuración"),
    ];

    for (name, desc) in sub_abouts {
        cmd = cmd.mut_subcommand(name, |sub| sub.about(*desc));
    }

    cmd
}

fn parse_concurrency(s: &str) -> Result<u8, String> {
    let val: u8 = s
        .parse()
        .map_err(|_| format!("'{s}' is not a valid number ({MIN_CONCURRENCY}-{MAX_CONCURRENCY})"))?;
    validate_concurrency(val).map_err(|e| e.to_string())
}

pub fn run_cli(cli: Cli, db_path: &Path) -> Result<()> {
    let mut db = Database::open(db_path)?;
    let logger = Logger::from_db_path(db_path)?;
    let settings = db.get_settings()?;
    let music_dir = settings.effective_music_dir(cli.dir.as_deref());
    let ip_mode = settings.effective_ip_mode(cli.ip_mode);
    let lang = settings.language.resolve();

    if cli.sync && cli.command.is_none() {
        let concurrency = cli.concurrency.unwrap_or(settings.concurrency);
        return execute_headless_sync(
            db_path,
            &music_dir,
            None,
            concurrency,
            ip_mode,
            lang,
            settings.clean_empty_dirs,
            cli.dry_run,
            cli.verbose,
            logger,
        );
    }

    let Some(cmd) = cli.command else {
        unreachable!("No command and no --sync must launch the TUI");
    };

    match cmd {
        Commands::Sync {
            id,
            concurrency,
            dry_run,
            verbose,
        } => {
            let eff_concurrency = concurrency.unwrap_or(settings.concurrency);
            execute_headless_sync(
                db_path,
                &music_dir,
                id,
                eff_concurrency,
                ip_mode,
                lang,
                settings.clean_empty_dirs,
                dry_run,
                verbose,
                logger,
            )
        }
        Commands::Add { profile, args } => {
            handle_add_link(&mut db, db_path, &music_dir, profile, ip_mode, lang, args, &logger)
        }
        Commands::Album(args) => handle_add_link(
            &mut db,
            db_path,
            &music_dir,
            ProfileKind::Album,
            ip_mode,
            lang,
            args,
            &logger,
        ),
        Commands::Single(args) => handle_add_link(
            &mut db,
            db_path,
            &music_dir,
            ProfileKind::Single,
            ip_mode,
            lang,
            args,
            &logger,
        ),
        Commands::Mix(args) => handle_add_link(
            &mut db,
            db_path,
            &music_dir,
            ProfileKind::Mix,
            ip_mode,
            lang,
            args,
            &logger,
        ),
        Commands::Discography(args) => handle_add_link(
            &mut db,
            db_path,
            &music_dir,
            ProfileKind::Discography,
            ip_mode,
            lang,
            args,
            &logger,
        ),
        Commands::List { profile } => handle_list_sources(&db, profile, lang),
        Commands::Remove { id, yes } => handle_remove_source(
            &mut db,
            id,
            yes,
            &music_dir,
            settings.clean_empty_dirs,
            lang,
            &logger,
        ),
        Commands::Songs {
            source_id,
            profile,
            status,
            search,
        } => handle_list_songs(&db, source_id, profile, status, search.as_deref(), lang),
        Commands::Exclude { video_id, now } => {
            if now {
                let (song, removed) = sync::exclude_and_delete_song_now(
                    &db,
                    &video_id,
                    &music_dir,
                    settings.clean_empty_dirs,
                    &logger,
                )?;
                println!(
                    "{} {}: {} - {} ({removed} {})",
                    theme::ansi_red("[✗]"),
                    lang.pick("Excluida y eliminada del disco", "Excluded and deleted from disk"),
                    song.display_artist(),
                    song.title,
                    lang.pick("archivo(s)", "file(s)")
                );
            } else {
                let song = db.set_song_excluded(&video_id, true)?;
                logger.log(
                    LogLevel::Info,
                    format!(
                        "{}: {} - {} ({video_id})",
                        lang.pick("Marcada como excluida", "Marked as excluded"),
                        song.display_artist(),
                        song.title
                    ),
                );
                println!(
                    "{} {}: {} - {} {}",
                    theme::ansi_red("[✗]"),
                    lang.pick("Marcada como excluida", "Marked as excluded"),
                    song.display_artist(),
                    song.title,
                    theme::ansi_muted(lang.pick(
                        "(se borrará del disco en el próximo --sync)",
                        "(files will be deleted on the next --sync)"
                    ))
                );
            }
            Ok(())
        }
        Commands::Include { video_id } => {
            let song = db.set_song_excluded(&video_id, false)?;
            logger.log(
                LogLevel::Info,
                format!(
                    "{}: {} - {} ({video_id})",
                    lang.pick("Exclusión removida", "Exclusion removed"),
                    song.display_artist(),
                    song.title
                ),
            );
            println!(
                "{} {}: {} - {}",
                theme::ansi_green("[✓]"),
                lang.pick("Exclusión removida", "Exclusion removed"),
                song.display_artist(),
                song.title
            );
            Ok(())
        }
        Commands::Config { action } => {
            handle_config(&db, &logger, cli.dir.as_deref(), cli.ip_mode, lang, action)
        }
        Commands::Logs { tail, errors } => {
            let entries = logger.read_recent(tail, errors);
            if entries.is_empty() {
                println!(
                    "{}",
                    theme::ansi_muted(lang.pick(
                        "No hay entradas de log registradas todavía.",
                        "No log entries recorded yet."
                    ))
                );
            } else {
                for entry in entries {
                    print_log_entry(&entry);
                }
            }
            Ok(())
        }
        Commands::Service { action } => handle_service(action, cli.db.as_deref(), lang),
        Commands::Desktop { action } => handle_desktop(action, lang),
        Commands::Check => handle_check(&db, &logger, cli.dir.as_deref(), cli.ip_mode, lang),
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_headless_sync(
    db_path: &Path,
    music_dir: &Path,
    source_id: Option<i64>,
    concurrency: u8,
    ip_mode: IpMode,
    lang: Lang,
    clean_empty_dirs: bool,
    dry_run: bool,
    verbose: bool,
    logger: Logger,
) -> Result<()> {
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = SyncOptions {
        db_path: db_path.to_path_buf(),
        music_dir: music_dir.to_path_buf(),
        source_id,
        concurrency,
        ip_mode,
        lang,
        clean_empty_dirs,
        dry_run,
        verbose,
        logger,
        cancel,
    };

    let summary = sync::run_sync(opts, |event| {
        if let SyncEvent::Log(entry) = event {
            print_log_entry(&entry);
        }
    })?;

    if summary.errors > 0 {
        bail!(
            "{}",
            match lang {
                Lang::Es => format!(
                    "La sincronización finalizó con {} error(es). Revisa 'tetusic logs --errors' para más detalles.",
                    summary.errors
                ),
                Lang::En => format!(
                    "Sync finished with {} error(s). Run 'tetusic logs --errors' for details.",
                    summary.errors
                ),
            }
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_add_link(
    db: &mut Database,
    db_path: &Path,
    music_dir: &Path,
    profile: ProfileKind,
    ip_mode: IpMode,
    lang: Lang,
    args: AddLinkArgs,
    logger: &Logger,
) -> Result<()> {
    let normalized_url = if profile == ProfileKind::Discography {
        ytdlp::normalize_discography_url(&args.url)?
    } else {
        ytdlp::validate_url_syntax(&args.url)?
    };
    if let Some(existing) = db.source_exists_by_url(&normalized_url)? {
        bail!(
            "{}",
            match lang {
                Lang::Es => format!(
                    "Ese enlace ya está registrado como #{} [{}] '{}'.",
                    existing.id,
                    existing.profile.display_name(),
                    existing.name
                ),
                Lang::En => format!(
                    "That link is already registered as #{} [{}] '{}'.",
                    existing.id,
                    existing.profile.display_name(),
                    existing.name
                ),
            }
        );
    }

    println!(
        "{} {} ({}, {})...",
        theme::ansi_purple("●"),
        lang.pick("Validando enlace con yt-dlp", "Validating link with yt-dlp"),
        theme::ansi_lavender_bold(profile.display_name()),
        ip_mode.display_name(lang)
    );
    let validated = ytdlp::inspect_for_profile(profile, &normalized_url, ip_mode)?;
    let source_name = args
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&validated.title)
        .to_string();

    let source = if profile == ProfileKind::Discography && !validated.releases.is_empty() {
        println!(
            "{} {}: {} ({} {})",
            theme::ansi_green("[OK]"),
            lang.pick("Discografía válida", "Valid discography"),
            theme::ansi_lavender_bold(&source_name),
            validated.releases.len(),
            lang.pick("lanzamiento(s) detectados", "release(s) found")
        );

        let excluded_release_ids: HashSet<String> = if args.select {
            match select_cli::run_release_selector(&source_name, &validated.releases, lang)? {
                Some(excluded) => excluded,
                None => {
                    println!(
                        "{}",
                        theme::ansi_yellow(lang.pick(
                            "Operación cancelada. No se guardó el enlace.",
                            "Operation cancelled. Link was not saved."
                        ))
                    );
                    return Ok(());
                }
            }
        } else {
            HashSet::new()
        };

        let src = db.add_discography_source(
            &validated.url,
            &source_name,
            &validated.releases,
            &excluded_release_ids,
        )?;

        logger.log(
            LogLevel::Ok,
            format!(
                "{} #{} '{}' ({} {}, {} {})",
                lang.pick("Discografía agregada", "Discography added"),
                src.id,
                src.name,
                validated.releases.len(),
                lang.pick("lanzamientos", "releases"),
                excluded_release_ids.len(),
                lang.pick("excluidos", "excluded")
            ),
        );

        println!(
            "{} {} #{} [Discography] '{}' ({} {}, {} {})",
            theme::ansi_green("[OK]"),
            lang.pick("Guardada como enlace", "Saved as link"),
            src.id,
            src.name,
            validated
                .releases
                .len()
                .saturating_sub(excluded_release_ids.len()),
            lang.pick("activos", "active"),
            excluded_release_ids.len(),
            lang.pick("excluidos", "excluded")
        );
        src
    } else {
        println!(
            "{} {}: {} ({} {})",
            theme::ansi_green("[OK]"),
            lang.pick("Enlace válido", "Valid link"),
            theme::ansi_lavender_bold(&source_name),
            validated.tracks.len(),
            lang.pick("pista(s) detectadas", "track(s) found")
        );

        let excluded_ids: HashSet<String> = if args.select {
            match select_cli::run_track_selector(&source_name, profile, &validated.tracks, lang)? {
                Some(excluded) => excluded,
                None => {
                    println!(
                        "{}",
                        theme::ansi_yellow(lang.pick(
                            "Operación cancelada. No se guardó el enlace.",
                            "Operation cancelled. Link was not saved."
                        ))
                    );
                    return Ok(());
                }
            }
        } else {
            HashSet::new()
        };

        let src = db.add_source_with_tracks(
            &validated.url,
            &source_name,
            profile,
            &validated.tracks,
            &excluded_ids,
        )?;

        logger.log(
            LogLevel::Ok,
            format!(
                "{} #{} [{}] '{}' ({} {}, {} {})",
                lang.pick("Enlace agregado", "Link added"),
                src.id,
                profile.display_name(),
                src.name,
                validated.tracks.len(),
                lang.pick("pistas", "tracks"),
                excluded_ids.len(),
                lang.pick("excluidas", "excluded")
            ),
        );

        println!(
            "{} {} #{} [{}] '{}' ({} {}, {} {})",
            theme::ansi_green("[OK]"),
            lang.pick("Guardado como enlace", "Saved as link"),
            src.id,
            profile.display_name(),
            src.name,
            validated.tracks.len().saturating_sub(excluded_ids.len()),
            lang.pick("activas", "active"),
            excluded_ids.len(),
            lang.pick("excluidas", "excluded")
        );
        src
    };

    if args.sync {
        let settings = db.get_settings()?;
        let concurrency = args.concurrency.unwrap_or(settings.concurrency);
        execute_headless_sync(
            db_path,
            music_dir,
            Some(source.id),
            concurrency,
            ip_mode,
            lang,
            settings.clean_empty_dirs,
            false,
            args.verbose,
            logger.clone(),
        )?;
    }

    Ok(())
}

fn handle_list_sources(db: &Database, profile: Option<ProfileKind>, lang: Lang) -> Result<()> {
    let sources = db.list_sources(profile)?;
    if sources.is_empty() {
        println!(
            "{}",
            theme::ansi_muted(lang.pick(
                "No hay enlaces registrados. Usa 'tetusic album/single/mix/discography <URL>' o abre la TUI con 'tetusic'.",
                "No links registered yet. Use 'tetusic album/single/mix/discography <URL>' or launch the TUI with 'tetusic'."
            ))
        );
        return Ok(());
    }

    println!(
        "{}",
        theme::ansi_lavender_bold(lang.pick(
            "ID   PERFIL   ESTADO          NOMBRE",
            "ID   PROFILE  STATUS          NAME"
        ))
    );
    for item in sources {
        let tag = match item.source.profile {
            ProfileKind::Album => theme::ansi_purple("[ALB]"),
            ProfileKind::Single => theme::ansi_lavender_bold("[SGL]"),
            ProfileKind::Mix => theme::ansi_indigo("[MIX]"),
            ProfileKind::Discography => theme::ansi_green("[DSC]"),
        };
        let stats = format!(
            "{}✓ {}○ {}✗",
            item.downloaded_songs, item.pending_songs, item.excluded_songs
        );
        println!(
            "{:<4} {}    {:<15} {}",
            item.source.id, tag, stats, item.source.name
        );
    }
    Ok(())
}

fn handle_remove_source(
    db: &mut Database,
    id: i64,
    yes: bool,
    music_dir: &Path,
    clean_empty_dirs: bool,
    lang: Lang,
    logger: &Logger,
) -> Result<()> {
    let preview = db.preview_source_deletion(id)?;
    if !yes {
        println!(
            "{} {} #{} [{}] '{}'",
            theme::ansi_yellow("⚠"),
            lang.pick("Vas a eliminar el enlace", "You are about to remove link"),
            preview.source.id,
            preview.source.profile.display_name(),
            preview.source.name
        );
        println!(
            "  • {}: {} ({} {})",
            lang.pick("Pistas exclusivas a eliminar", "Orphan tracks to remove"),
            preview.orphan_songs,
            preview.orphan_files_on_disk,
            lang.pick("con archivos en disco", "with files on disk")
        );
        if preview.shared_songs_kept > 0 {
            println!(
                "  • {}: {}",
                lang.pick(
                    "Pistas compartidas con otros enlaces (se conservarán)",
                    "Tracks shared with other links (will be kept)"
                ),
                preview.shared_songs_kept
            );
        }
        print!(
            "{}",
            lang.pick(
                "¿Confirmas eliminar enlace y archivos? [s/N]: ",
                "Confirm deleting link and files? [y/N]: "
            )
        );
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        let ans = answer.trim().to_ascii_lowercase();
        if ans != "s" && ans != "si" && ans != "sí" && ans != "y" && ans != "yes" {
            println!(
                "{}",
                theme::ansi_muted(lang.pick("Operación cancelada.", "Operation cancelled."))
            );
            return Ok(());
        }
    }

    let (source, orphans, files_removed) =
        sync::delete_source_with_files(db, id, music_dir, clean_empty_dirs, logger)?;
    println!(
        "{} {} #{} '{}' ({orphans} {}, {files_removed} {}).",
        theme::ansi_green("[OK]"),
        lang.pick("Enlace eliminado", "Link removed"),
        source.id,
        source.name,
        lang.pick("pista(s) removidas", "track(s) removed"),
        lang.pick("archivo(s) borrados del disco", "file(s) deleted from disk")
    );
    Ok(())
}

fn handle_list_songs(
    db: &Database,
    source_id: Option<i64>,
    profile: Option<ProfileKind>,
    status: SongStatusFilter,
    search: Option<&str>,
    lang: Lang,
) -> Result<()> {
    let songs = db.list_all_songs(source_id, profile, status, search)?;
    if songs.is_empty() {
        println!(
            "{}",
            theme::ansi_muted(lang.pick(
                "No se encontraron canciones con esos filtros.",
                "No songs matched the given filters."
            ))
        );
        return Ok(());
    }

    for item in &songs {
        let st = item.song.status();
        let st_badge = match st {
            SongStatus::Downloaded => theme::ansi_green("[✓]"),
            SongStatus::Pending => theme::ansi_yellow("[○]"),
            SongStatus::Excluded | SongStatus::ExcludedPendingDelete => theme::ansi_red("[✗]"),
        };
        let excl_suffix = match st {
            SongStatus::Excluded => {
                format!(" {}", theme::ansi_red(&format!("({})", st.label(lang))))
            }
            SongStatus::ExcludedPendingDelete => {
                format!(" {}", theme::ansi_red(&format!("({})", st.label(lang))))
            }
            _ => String::new(),
        };
        let profile_tag = match item.profile {
            ProfileKind::Album => theme::ansi_purple("[ALB]"),
            ProfileKind::Single => theme::ansi_lavender_bold("[SGL]"),
            ProfileKind::Mix => theme::ansi_indigo("[MIX]"),
            ProfileKind::Discography => theme::ansi_green("[DSC]"),
        };
        println!(
            "{} {} {} - {} {} [{}]{}",
            st_badge,
            profile_tag,
            item.song.display_artist(),
            item.song.title,
            theme::ansi_muted(&format!("({})", item.song.display_duration())),
            theme::ansi_muted(&item.song.video_id),
            excl_suffix
        );
    }
    println!(
        "\n{}",
        theme::ansi_muted(&format!(
            "{}: {}",
            lang.pick("Total mostradas", "Total shown"),
            songs.len()
        ))
    );
    Ok(())
}

fn handle_config(
    db: &Database,
    logger: &Logger,
    cli_dir: Option<&Path>,
    cli_ip_mode: Option<IpMode>,
    lang: Lang,
    action: ConfigAction,
) -> Result<()> {
    match action {
        ConfigAction::Show => {
            let settings = db.get_settings()?;
            let eff_dir = settings.effective_music_dir(cli_dir);
            let dir_origin = if cli_dir.is_some() {
                lang.pick("override --dir", "--dir override")
            } else if settings.music_dir.is_some() {
                lang.pick("guardado en BD", "saved in DB")
            } else {
                lang.pick("valor por defecto ./music", "default ./music")
            };
            let eff_ip = settings.effective_ip_mode(cli_ip_mode);
            let ip_origin = if cli_ip_mode.is_some() {
                lang.pick("override --ip-mode", "--ip-mode override")
            } else {
                lang.pick("guardado en BD", "saved in DB")
            };
            println!(
                "{}",
                theme::ansi_lavender_bold(lang.pick("Configuración de Tetusic", "Tetusic Settings"))
            );
            println!(
                "  {:<20} : {} ({dir_origin})",
                lang.pick("Carpeta de descargas", "Download folder"),
                eff_dir.display()
            );
            println!(
                "  {:<20} : {} ({} {MIN_CONCURRENCY}-{MAX_CONCURRENCY})",
                lang.pick("Concurrencia", "Concurrency"),
                settings.concurrency,
                lang.pick("rango", "range")
            );
            println!(
                "  {:<20} : {} ({ip_origin})",
                lang.pick("Modo IP", "IP mode"),
                eff_ip.display_name(lang)
            );
            println!(
                "  {:<20} : {}",
                lang.pick("Idioma", "Language"),
                settings.language.display_name(lang)
            );
            println!(
                "  {:<20} : {}",
                lang.pick("Limpiar carpetas", "Clean empty dirs"),
                if settings.clean_empty_dirs {
                    lang.pick("Sí", "Yes")
                } else {
                    "No"
                }
            );
            println!(
                "  {:<20} : {}",
                lang.pick("Base de datos", "Database"),
                db.path().display()
            );
            println!(
                "  {:<20} : {}",
                lang.pick("Archivo de logs", "Log file"),
                logger.log_path().display()
            );
            println!(
                "\n{}",
                theme::ansi_lavender_bold(lang.pick("Perfiles:", "Profiles:"))
            );
            for p in ProfileKind::ALL {
                println!("  {:<11} → {}", p.display_name(), p.audio_template());
            }
        }
        ConfigAction::Dir { path } => {
            let saved = db.set_music_dir(&path)?;
            logger.log(
                LogLevel::Info,
                format!("Download directory saved in DB: {}", saved.display()),
            );
            println!(
                "{} {}: {}",
                theme::ansi_green("[OK]"),
                lang.pick(
                    "Carpeta de descargas guardada en BD",
                    "Download directory saved in DB"
                ),
                saved.display()
            );
        }
        ConfigAction::Concurrency { value } => {
            let saved = db.set_concurrency(value)?;
            logger.log(
                LogLevel::Info,
                format!("Default concurrency updated to {saved}"),
            );
            println!(
                "{} {}: {saved}",
                theme::ansi_green("[OK]"),
                lang.pick(
                    "Concurrencia por defecto guardada",
                    "Default concurrency saved"
                )
            );
        }
        ConfigAction::IpMode { mode } => {
            let saved = db.set_ip_mode(mode)?;
            logger.log(
                LogLevel::Info,
                format!("Default IP mode updated to {}", saved.as_str()),
            );
            println!(
                "{} {}: {}",
                theme::ansi_green("[OK]"),
                lang.pick("Modo IP por defecto guardado", "Default IP mode saved"),
                saved.display_name(lang)
            );
        }
        ConfigAction::Language { language } => {
            let saved = db.set_language(language)?;
            let new_lang = saved.resolve();
            logger.log(
                LogLevel::Info,
                format!("Language preference updated to {}", saved.as_str()),
            );
            println!(
                "{} {}: {}",
                theme::ansi_green("[OK]"),
                new_lang.pick("Idioma guardado", "Language saved"),
                saved.display_name(new_lang)
            );
        }
        ConfigAction::CleanEmptyDirs { enabled } => {
            db.set_clean_empty_dirs(enabled)?;
            println!(
                "{} {}: {}",
                theme::ansi_green("[OK]"),
                lang.pick("Limpieza de carpetas vacías", "Clean empty directories"),
                if enabled {
                    lang.pick("activada", "enabled")
                } else {
                    lang.pick("desactivada", "disabled")
                }
            );
        }
    }
    Ok(())
}

fn handle_service(action: ServiceAction, db_override: Option<&Path>, lang: Lang) -> Result<()> {
    match action {
        ServiceAction::Install {
            at,
            concurrency,
            system,
            user,
        } => {
            let scope = if system {
                ServiceScope::System
            } else {
                ServiceScope::User
            };
            let opts = InstallServiceOptions {
                scope,
                schedule_input: at,
                concurrency,
                run_as_user: user,
                db_path_override: db_override.map(Path::to_path_buf),
            };
            let status = service::install_timer(&opts)?;
            println!(
                "{} {}",
                theme::ansi_green("[OK]"),
                match (scope, lang) {
                    (ServiceScope::System, Lang::Es) => {
                        "Timer de systemd instalado y activado a nivel de sistema."
                    }
                    (ServiceScope::System, Lang::En) => {
                        "System-wide systemd timer installed and enabled."
                    }
                    (ServiceScope::User, Lang::Es) => {
                        "Timer de systemd de usuario instalado y activado."
                    }
                    (ServiceScope::User, Lang::En) => {
                        "systemd user timer installed and enabled."
                    }
                }
            );
            println!(
                "  {:<16} : {}",
                lang.pick("Ámbito", "Scope"),
                scope.display_name(lang)
            );
            if let Some(ref run_user) = status.run_as_user {
                println!(
                    "  {:<16} : {run_user}",
                    lang.pick("Usuario", "Run as user")
                );
            }
            println!(
                "  {:<16} : {}",
                lang.pick("Unidad servicio", "Service unit"),
                status.service_path.display()
            );
            println!(
                "  {:<16} : {}",
                lang.pick("Unidad timer", "Timer unit"),
                status.timer_path.display()
            );
            if let Some(sched) = status.schedule {
                println!(
                    "  {:<16} : {sched} (Persistent=true)",
                    lang.pick("Programación", "Schedule")
                );
            }
            if let Some(next) = status.next_run {
                println!(
                    "  {:<16} : {next}",
                    lang.pick("Próxima sync", "Next run")
                );
            }
            let logs_cmd = match scope {
                ServiceScope::System => "journalctl -u tetusic.service",
                ServiceScope::User => "journalctl --user -u tetusic.service",
            };
            println!(
                "  {:<16} : {}",
                lang.pick("Ver logs", "Inspect logs"),
                theme::ansi_muted(logs_cmd)
            );
        }
        ServiceAction::Status { system } => {
            let st = if system {
                service::status(ServiceScope::System)?
            } else {
                service::status_effective()?
            };
            if !st.installed {
                let hint = if system {
                    lang.pick(
                        "El timer de sistema no está instalado. Usa 'sudo tetusic service install --system --at 03:00'.",
                        "The system-wide timer is not installed. Run 'sudo tetusic service install --system --at 03:00'.",
                    )
                } else {
                    lang.pick(
                        "El timer de systemd no está instalado. Usa 'tetusic service install --at 03:00' (o con --system).",
                        "No systemd timer is installed. Run 'tetusic service install --at 03:00' (or with --system).",
                    )
                };
                println!("{} {hint}", theme::ansi_yellow("[INFO]"));
            } else {
                let badge = if st.active {
                    theme::ansi_green(lang.pick("ACTIVO", "ACTIVE"))
                } else {
                    theme::ansi_red(lang.pick("INACTIVO", "INACTIVE"))
                };
                println!(
                    "{:<19} : {badge} ({})",
                    lang.pick("Estado del servicio", "Service status"),
                    st.scope.display_name(lang)
                );
                if let Some(ref run_user) = st.run_as_user {
                    println!(
                        "{:<19} : {run_user}",
                        lang.pick("Usuario", "Run as user")
                    );
                }
                println!(
                    "{:<19} : {}",
                    lang.pick("Programación", "Schedule"),
                    st.schedule.as_deref().unwrap_or("—")
                );
                println!(
                    "{:<19} : {}",
                    lang.pick("Próxima ejecución", "Next run"),
                    st.next_run.as_deref().unwrap_or("—")
                );
                println!(
                    "{:<19} : {}",
                    lang.pick("Archivo servicio", "Service file"),
                    st.service_path.display()
                );
                println!(
                    "{:<19} : {}",
                    lang.pick("Archivo timer", "Timer file"),
                    st.timer_path.display()
                );
            }
        }
        ServiceAction::Uninstall { system } => {
            let scope = if system {
                ServiceScope::System
            } else {
                ServiceScope::User
            };
            service::uninstall_timer(scope)?;
            println!(
                "{} {}",
                theme::ansi_green("[OK]"),
                match (scope, lang) {
                    (ServiceScope::System, Lang::Es) => {
                        "Unidades de systemd de sistema desactivadas y eliminadas."
                    }
                    (ServiceScope::System, Lang::En) => {
                        "System-wide systemd units disabled and removed."
                    }
                    (ServiceScope::User, Lang::Es) => {
                        "Unidades de systemd de usuario desactivadas y eliminadas."
                    }
                    (ServiceScope::User, Lang::En) => {
                        "systemd user units disabled and removed."
                    }
                }
            );
        }
    }
    Ok(())
}

fn handle_desktop(action: DesktopAction, lang: Lang) -> Result<()> {
    match action {
        DesktopAction::Install { system, exec } => {
            let report = desktop::install(system, exec.as_deref())?;
            println!(
                "{} {}",
                theme::ansi_green("[OK]"),
                lang.pick(
                    "Aplicación de escritorio instalada.",
                    "Desktop integration installed."
                )
            );
            println!(
                "  {:<17} : {}",
                lang.pick("Archivo .desktop", ".desktop file"),
                report.desktop_file.display()
            );
            println!(
                "  {:<17} : {} ({})",
                lang.pick("Iconos instalados", "Icons installed"),
                report.icons_written,
                report.icons_root.display()
            );
        }
        DesktopAction::Uninstall { system } => {
            let removed = desktop::uninstall(system)?;
            println!(
                "{} {} ({removed} {}).",
                theme::ansi_green("[OK]"),
                lang.pick(
                    "Integración de escritorio eliminada",
                    "Desktop integration removed"
                ),
                lang.pick("archivo(s) borrados", "file(s) removed")
            );
        }
    }
    Ok(())
}

fn handle_check(
    db: &Database,
    logger: &Logger,
    cli_dir: Option<&Path>,
    cli_ip_mode: Option<IpMode>,
    lang: Lang,
) -> Result<()> {
    let settings = db.get_settings()?;
    let music_dir = settings.effective_music_dir(cli_dir);
    let ip_mode = settings.effective_ip_mode(cli_ip_mode);
    let ytdlp_dep = ytdlp::check_ytdlp();
    let ffmpeg_dep = ytdlp::check_ffmpeg();
    let counts = db.global_counts()?;
    let srv = service::status_effective().ok();

    println!(
        "{}",
        theme::ansi_lavender_bold(lang.pick("Diagnóstico de Tetusic", "Tetusic Diagnostics"))
    );
    print_dep(&ytdlp_dep, lang);
    print_dep(&ffmpeg_dep, lang);
    println!(
        "  {} {:<15} : {} ({} {}, {} ✓, {} ○, {} ✗)",
        theme::ansi_green("[OK]"),
        lang.pick("Base de datos", "Database"),
        db.path().display(),
        counts.sources,
        lang.pick("enlaces", "links"),
        counts.downloaded,
        counts.pending,
        counts.excluded
    );
    println!(
        "  {} {:<15} : {}",
        theme::ansi_green("[OK]"),
        lang.pick("Carpeta música", "Music folder"),
        music_dir.display()
    );
    println!(
        "  {} {:<15} : {}",
        theme::ansi_green("[OK]"),
        lang.pick("Modo IP", "IP mode"),
        ip_mode.display_name(lang)
    );
    println!(
        "  {} {:<15} : {}",
        theme::ansi_green("[OK]"),
        lang.pick("Idioma", "Language"),
        settings.language.display_name(lang)
    );
    println!(
        "  {} {:<15} : {}",
        theme::ansi_green("[OK]"),
        "Logs",
        logger.log_path().display()
    );
    println!(
        "  {} {:<15} : {}",
        if desktop::is_installed() {
            theme::ansi_green("[OK]")
        } else {
            theme::ansi_muted("[--]")
        },
        lang.pick("Escritorio", "Desktop"),
        if desktop::is_installed() {
            lang.pick(
                "Instalado (.desktop + iconos)",
                "Installed (.desktop + icons)",
            )
        } else {
            lang.pick(
                "No instalado (usa 'tetusic desktop install')",
                "Not installed (run 'tetusic desktop install')",
            )
        }
    );
    if let Some(st) = srv {
        println!(
            "  {} {:<15} : {}",
            if st.active {
                theme::ansi_green("[OK]")
            } else {
                theme::ansi_muted("[--]")
            },
            "Systemd timer",
            if st.active {
                format!(
                    "{} [{}] ({})",
                    lang.pick("Activo", "Active"),
                    st.scope.display_name(lang),
                    st.schedule
                        .as_deref()
                        .unwrap_or(lang.pick("programado", "scheduled"))
                )
            } else {
                lang.pick(
                    "No activo (usa 'tetusic service install --at 03:00')",
                    "Inactive (run 'tetusic service install --at 03:00')",
                )
                .to_string()
            }
        );
    }

    if !ytdlp_dep.found {
        bail!(
            "{}",
            lang.pick(
                "Falta la dependencia requerida 'yt-dlp'.",
                "Missing required dependency 'yt-dlp'."
            )
        );
    }
    Ok(())
}

fn print_dep(dep: &ytdlp::DependencyStatus, lang: Lang) {
    if dep.found {
        let ver = dep
            .version
            .as_deref()
            .map(|v| format!(" ({v})"))
            .unwrap_or_default();
        let path = dep
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        println!(
            "  {} {:<15} : {}{}",
            theme::ansi_green("[OK]"),
            dep.name,
            path,
            ver
        );
    } else {
        println!(
            "  {} {:<15} : {}",
            theme::ansi_red("[!!]"),
            dep.name,
            lang.pick("NO ENCONTRADO en PATH", "NOT FOUND in PATH")
        );
    }
}
