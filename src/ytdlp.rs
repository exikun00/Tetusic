use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;
use url::Url;

use crate::models::{
    DiscoveredRelease, DiscoveredTrack, DownloadJob, IpMode, ProfileKind, ValidatedSource,
};
use crate::ytmusic;

const INSPECT_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone)]
pub struct DependencyStatus {
    pub name: &'static str,
    pub found: bool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadOutcome {
    pub audio_path: PathBuf,
    pub cover_path: Option<PathBuf>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub raw_output: Vec<String>,
}

pub fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn check_ytdlp() -> DependencyStatus {
    let path = find_in_path("yt-dlp");
    let version = path.as_ref().and_then(|p| {
        Command::new(p)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    });
    DependencyStatus {
        name: "yt-dlp",
        found: path.is_some(),
        path,
        version,
    }
}

pub fn check_ffmpeg() -> DependencyStatus {
    let path = find_in_path("ffmpeg");
    let version = path.as_ref().and_then(|p| {
        Command::new(p)
            .arg("-version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()
                    .map(|l| l.trim().to_string())
            })
    });
    DependencyStatus {
        name: "ffmpeg",
        found: path.is_some(),
        path,
        version,
    }
}

pub fn ensure_ytdlp() -> Result<PathBuf> {
    match find_in_path("yt-dlp") {
        Some(path) => Ok(path),
        None => bail!(
            "No se encontró 'yt-dlp' en el PATH del sistema. Instálalo aparte (por ejemplo: 'pip install -U yt-dlp') e inténtalo de nuevo."
        ),
    }
}

pub fn validate_url_syntax(raw_url: &str) -> Result<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        bail!("La URL no puede estar vacía.");
    }
    let parsed = Url::parse(trimmed)
        .with_context(|| format!("La URL no tiene un formato válido: '{trimmed}'"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => bail!("Esquema de URL no soportado ('{other}'). Usa http:// o https://"),
    }
    if parsed.host_str().is_none() {
        bail!("La URL debe incluir un dominio válido.");
    }
    Ok(trimmed.to_string())
}

/// Normalizes a YouTube / YouTube Music artist channel URL to its official `/releases` tab
/// so yt-dlp extracts albums and singles cleanly instead of Shorts or unrelated uploads.
pub fn normalize_discography_url(raw_url: &str) -> Result<String> {
    let clean = validate_url_syntax(raw_url)?;
    let mut parsed = Url::parse(&clean)?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();

    if host == "music.youtube.com" || host == "www.youtube.com" || host == "youtube.com" || host == "m.youtube.com" {
        let path = parsed.path().trim_end_matches('/');
        if path.starts_with("/@") || path.starts_with("/channel/") || path.starts_with("/c/") || path.starts_with("/user/") {
            let base_path = path
                .strip_suffix("/releases")
                .or_else(|| path.strip_suffix("/videos"))
                .or_else(|| path.strip_suffix("/playlists"))
                .or_else(|| path.strip_suffix("/featured"))
                .unwrap_or(path);
            let releases_path = format!("{base_path}/releases");
            let _ = parsed.set_host(Some("www.youtube.com"));
            parsed.set_path(&releases_path);
            parsed.set_query(None);
            parsed.set_fragment(None);
            return Ok(parsed.to_string());
        }
    }

    Ok(clean)
}

/// Classifies a YouTube Music release playlist as Album or Single based on track count and title metadata.
pub fn classify_release(
    release_title: &str,
    playlist_title: &str,
    tracks: &[DiscoveredTrack],
) -> ProfileKind {
    let pl_lower = playlist_title.trim().to_ascii_lowercase();
    let rel_lower = release_title.trim().to_ascii_lowercase();

    if tracks.len() <= 1 {
        return ProfileKind::Single;
    }
    if pl_lower.starts_with("album - ") || pl_lower.starts_with("ep - ") {
        return ProfileKind::Album;
    }
    if rel_lower.ends_with(" - single") || rel_lower.contains("(single)") {
        return ProfileKind::Single;
    }
    ProfileKind::Album
}

fn run_flat_json(url: &str, ip_mode: IpMode) -> Result<(String, String)> {
    run_flat_json_limited(url, ip_mode, None)
}

fn run_flat_json_limited(
    url: &str,
    ip_mode: IpMode,
    playlist_end: Option<usize>,
) -> Result<(String, String)> {
    let ytdlp = ensure_ytdlp()?;
    let mut args: Vec<String> = Vec::new();
    if let Some(flag) = ip_mode.ytdlp_flag() {
        args.push(flag.to_string());
    }
    args.extend([
        "--socket-timeout".to_string(),
        "20".to_string(),
        "--flat-playlist".to_string(),
        "--dump-json".to_string(),
        "--ignore-errors".to_string(),
        "--no-warnings".to_string(),
    ]);
    if let Some(limit) = playlist_end {
        args.push("--playlist-end".to_string());
        args.push(limit.to_string());
    }
    args.push(url.to_string());

    let mut child = Command::new(&ytdlp)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Error al ejecutar yt-dlp para inspeccionar el enlace")?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(pipe) = stdout_pipe {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        buf
    });

    let err_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(pipe) = stderr_pipe {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                buf.push_str(&line);
                buf.push('\n');
            }
        }
        buf
    });

    let started = Instant::now();
    loop {
        if let Some(_status) = child.try_wait()? {
            break;
        }
        if started.elapsed() >= INSPECT_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_handle.join();
            let _ = err_handle.join();
            bail!(
                "Tiempo de espera agotado ({}s) validando el enlace con yt-dlp. Revisa tu conexión o el modo IP (--ip-mode).",
                INSPECT_TIMEOUT.as_secs()
            );
        }
        thread::sleep(Duration::from_millis(80));
    }

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok((stdout, stderr))
}

pub fn inspect_source(raw_url: &str, ip_mode: IpMode) -> Result<ValidatedSource> {
    let url = validate_url_syntax(raw_url)?;
    let (stdout, stderr) = run_flat_json(&url, ip_mode)?;
    let (title, tracks) = parse_inspect_json_lines(&stdout, &url);

    if tracks.is_empty() {
        let reason = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("No se encontraron pistas válidas o el enlace no es accesible.");
        bail!("Enlace rechazado por yt-dlp: {reason}");
    }

    Ok(ValidatedSource {
        url,
        title,
        tracks,
        releases: Vec::new(),
    })
}

pub fn inspect_discography(raw_url: &str, ip_mode: IpMode) -> Result<ValidatedSource> {
    let url = normalize_discography_url(raw_url)?;

    // Prefer pure YouTube Music audio-only releases (Albums, EPs, Singles) over youtube.com/releases
    // which mixes official music videos with audio tracks.
    let use_ytmusic = std::env::var_os("TETUSIC_DISABLE_YTMUSIC_API").is_none();
    if use_ytmusic {
        let mut channel_id = ytmusic::extract_channel_id_from_url(raw_url)
            .or_else(|| ytmusic::extract_channel_id_from_url(&url));
        let mut fallback_artist = url.clone();

        if channel_id.is_none()
            && let Ok((probe_out, _)) = run_flat_json_limited(&url, ip_mode, Some(1))
        {
            let (cid, cname) = extract_channel_meta_from_json(&probe_out);
            channel_id = cid;
            if let Some(name) = cname {
                fallback_artist = name;
            }
        }

        if let Some(cid) = channel_id
            && let Ok(dsc) = ytmusic::fetch_artist_discography(&cid, &fallback_artist, ip_mode)
            && !dsc.releases.is_empty()
        {
            return Ok(ValidatedSource {
                url,
                title: dsc.artist_name,
                tracks: Vec::new(),
                releases: dsc.releases,
            });
        }
    }

    // Fallback to yt-dlp flat-playlist parsing
    let (stdout, stderr) = run_flat_json(&url, ip_mode)?;
    let (artist_title, releases) = parse_discography_releases(&stdout, &url);

    if releases.is_empty() {
        // Fallback: if the channel has no /releases playlists, try treating returned entries as tracks
        let (fallback_title, tracks) = parse_inspect_json_lines(&stdout, &url);
        if !tracks.is_empty() {
            return Ok(ValidatedSource {
                url,
                title: fallback_title,
                tracks,
                releases: Vec::new(),
            });
        }
        let reason = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("No se encontraron lanzamientos (álbumes/singles) en el canal del artista.");
        bail!("Discografía rechazada por yt-dlp: {reason}");
    }

    Ok(ValidatedSource {
        url,
        title: artist_title,
        tracks: Vec::new(),
        releases,
    })
}

fn extract_channel_meta_from_json(stdout: &str) -> (Option<String>, Option<String>) {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let cid = json_non_empty_str(&val, "playlist_channel_id")
            .or_else(|| json_non_empty_str(&val, "channel_id"))
            .filter(|id| id.starts_with("UC"));
        let cname = json_non_empty_str(&val, "playlist_channel")
            .or_else(|| json_non_empty_str(&val, "playlist_uploader"))
            .or_else(|| json_non_empty_str(&val, "channel"));
        if cid.is_some() {
            return (cid, cname);
        }
    }
    (None, None)
}

pub fn inspect_for_profile(
    profile: ProfileKind,
    raw_url: &str,
    ip_mode: IpMode,
) -> Result<ValidatedSource> {
    match profile {
        ProfileKind::Discography => inspect_discography(raw_url, ip_mode),
        _ => inspect_source(raw_url, ip_mode),
    }
}

pub fn parse_discography_releases(
    stdout: &str,
    fallback_url: &str,
) -> (String, Vec<DiscoveredRelease>) {
    let mut artist_name: Option<String> = None;
    let mut releases = Vec::new();
    let mut seen_ids = HashSet::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if artist_name.is_none() {
            artist_name = json_non_empty_str(&val, "playlist_channel")
                .or_else(|| json_non_empty_str(&val, "playlist_uploader"))
                .or_else(|| {
                    json_non_empty_str(&val, "playlist_title")
                        .map(|t| t.trim_end_matches(" - Releases").to_string())
                });
        }

        let ie_key = json_non_empty_str(&val, "ie_key").unwrap_or_default();
        let entry_url = json_non_empty_str(&val, "url")
            .or_else(|| json_non_empty_str(&val, "webpage_url"))
            .unwrap_or_default();
        let is_playlist_tab = ie_key.eq_ignore_ascii_case("YoutubeTab")
            || entry_url.contains("playlist?list=");
        if !is_playlist_tab {
            continue;
        }

        let Some(id) = json_non_empty_str(&val, "id") else {
            continue;
        };
        if !seen_ids.insert(id.clone()) {
            continue;
        }

        let title = json_non_empty_str(&val, "title").unwrap_or_else(|| id.clone());
        let release_url = if entry_url.starts_with("http://") || entry_url.starts_with("https://") {
            entry_url
        } else {
            format!("https://www.youtube.com/playlist?list={id}")
        };

        releases.push(DiscoveredRelease {
            release_id: id,
            release_url,
            title,
            release_profile: None,
        });
    }

    let final_title = artist_name.unwrap_or_else(|| fallback_url.to_string());
    (final_title, releases)
}

pub fn parse_inspect_json_lines(stdout: &str, fallback_url: &str) -> (String, Vec<DiscoveredTrack>) {
    let mut playlist_title: Option<String> = None;
    let mut tracks = Vec::new();
    let mut seen_ids = HashSet::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if playlist_title.is_none() {
            playlist_title = json_non_empty_str(&val, "playlist_title")
                .or_else(|| json_non_empty_str(&val, "playlist"));
        }

        let Some(id) = json_non_empty_str(&val, "id") else {
            continue;
        };

        let title = json_non_empty_str(&val, "title").unwrap_or_else(|| id.clone());
        if title == "[Deleted video]" || title == "[Private video]" {
            continue;
        }

        if !seen_ids.insert(id.clone()) {
            continue;
        }

        let artist = json_non_empty_str(&val, "artist")
            .or_else(|| json_non_empty_str(&val, "track_artist"))
            .or_else(|| json_non_empty_str(&val, "creator"));
        let uploader = json_non_empty_str(&val, "uploader")
            .or_else(|| json_non_empty_str(&val, "channel"));
        let album = json_non_empty_str(&val, "album");
        let duration_secs = val
            .get("duration")
            .and_then(|v| v.as_f64())
            .map(|d| d.round() as i64);

        let webpage_url = resolve_track_url(&val, &id, fallback_url);

        tracks.push(DiscoveredTrack {
            video_id: id,
            title,
            artist,
            uploader,
            album,
            duration_secs,
            webpage_url,
        });
    }

    let final_title = playlist_title
        .or_else(|| tracks.first().map(|t| t.title.clone()))
        .unwrap_or_else(|| fallback_url.to_string());

    (final_title, tracks)
}

fn resolve_track_url(val: &Value, id: &str, fallback_url: &str) -> String {
    if let Some(wp) = json_non_empty_str(val, "webpage_url")
        && (wp.starts_with("http://") || wp.starts_with("https://"))
    {
        return wp;
    }
    if let Some(u) = json_non_empty_str(val, "url")
        && (u.starts_with("http://") || u.starts_with("https://"))
    {
        return u;
    }
    let ie_key = json_non_empty_str(val, "ie_key").unwrap_or_default();
    if ie_key.to_ascii_lowercase().contains("youtube")
        || fallback_url.contains("youtube.com")
        || fallback_url.contains("youtu.be")
    {
        return format!("https://music.youtube.com/watch?v={id}");
    }
    fallback_url.to_string()
}

fn json_non_empty_str(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != "NA" && s != "None")
}

pub fn download_track(
    job: &DownloadJob,
    music_dir: &Path,
    ip_mode: IpMode,
    cancel: &Arc<AtomicBool>,
) -> Result<DownloadOutcome> {
    let ytdlp = ensure_ytdlp()?;
    fs::create_dir_all(music_dir).with_context(|| {
        format!(
            "No se pudo crear la carpeta de descargas: {}",
            music_dir.display()
        )
    })?;

    if cancel.load(Ordering::Relaxed) {
        bail!("Descarga cancelada por el usuario");
    }

    let audio_tmpl = job
        .profile
        .audio_template_for_download(job.album_fallback.as_deref());
    let cover_tmpl = job
        .profile
        .cover_template_for_download(job.album_fallback.as_deref());

    let mut args: Vec<String> = Vec::new();
    if let Some(flag) = ip_mode.ytdlp_flag() {
        args.push(flag.to_string());
    }
    args.extend([
        "--socket-timeout".to_string(),
        "20".to_string(),
        "-i".to_string(),
        "-f".to_string(),
        "bestaudio[acodec=opus]/bestaudio".to_string(),
        "-x".to_string(),
        "--audio-format".to_string(),
        "opus".to_string(),
        "--embed-metadata".to_string(),
        "--write-thumbnail".to_string(),
        "--convert-thumbnails".to_string(),
        "jpg".to_string(),
        "-o".to_string(),
        audio_tmpl,
        "-o".to_string(),
        cover_tmpl,
        "--no-playlist".to_string(),
        "--no-simulate".to_string(),
        "--no-quiet".to_string(),
        "--newline".to_string(),
        "--print".to_string(),
        "after_move:TETUSIC_AUDIO:%(filepath)s".to_string(),
        "--print".to_string(),
        "after_move:TETUSIC_META:%(title)s\t%(artist,uploader)s\t%(album)s".to_string(),
        job.song.webpage_url.clone(),
    ]);

    let mut child = Command::new(&ytdlp)
        .current_dir(music_dir)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("No se pudo iniciar yt-dlp para descargar la canción")?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_handle = thread::spawn(move || {
        let mut lines = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                lines.push(line);
            }
        }
        lines
    });

    let err_handle = thread::spawn(move || {
        let mut lines = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let reader = BufReader::new(pipe);
            for line in reader.lines().map_while(Result::ok) {
                lines.push(line);
            }
        }
        lines
    });

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_handle.join();
            let _ = err_handle.join();
            bail!("Descarga cancelada por el usuario");
        }
        match child.try_wait()? {
            Some(status) => break status,
            None => thread::sleep(Duration::from_millis(80)),
        }
    };

    let stdout_lines = out_handle.join().unwrap_or_default();
    let stderr_lines = err_handle.join().unwrap_or_default();

    let mut raw_output = Vec::with_capacity(stdout_lines.len() + stderr_lines.len());
    raw_output.extend(stdout_lines.iter().cloned());
    raw_output.extend(stderr_lines.iter().cloned());

    let mut audio_path_raw: Option<String> = None;
    let mut thumb_paths_written: Vec<String> = Vec::new();
    let mut meta_title: Option<String> = None;
    let mut meta_artist: Option<String> = None;
    let mut meta_album: Option<String> = None;

    for line in &raw_output {
        if let Some(rest) = line.strip_prefix("TETUSIC_AUDIO:") {
            let p = rest.trim();
            if !p.is_empty() && p != "NA" {
                audio_path_raw = Some(p.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("TETUSIC_META:") {
            let parts: Vec<&str> = rest.split('\t').collect();
            if let Some(t) = parts
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "NA")
            {
                meta_title = Some(t.to_string());
            }
            if let Some(a) = parts
                .get(1)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "NA")
            {
                meta_artist = Some(a.to_string());
            }
            if let Some(al) = parts
                .get(2)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && *s != "NA")
            {
                meta_album = Some(al.to_string());
            }
        } else if let Some(parsed_thumb) = extract_thumbnail_path_from_line(line) {
            thumb_paths_written.push(parsed_thumb);
        }
    }

    if !status.success() && audio_path_raw.is_none() {
        cleanup_orphan_thumbnails(music_dir, &thumb_paths_written);
        let err_msg = stderr_lines
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("yt-dlp terminó con código {:?}", status.code()));
        bail!("{err_msg}");
    }

    let Some(audio_raw) = audio_path_raw else {
        cleanup_orphan_thumbnails(music_dir, &thumb_paths_written);
        bail!("yt-dlp terminó pero no reportó la ruta del archivo de audio descargado");
    };

    let audio_path = absolutize_in_dir(music_dir, Path::new(&audio_raw));
    if !audio_path.exists() {
        cleanup_orphan_thumbnails(music_dir, &thumb_paths_written);
        bail!(
            "El archivo de audio reportado por yt-dlp no existe en disco: {}",
            audio_path.display()
        );
    }

    let thumb_path_raw = thumb_paths_written.last().map(String::as_str);
    let cover_path = resolve_cover_path(music_dir, &audio_path, thumb_path_raw);

    Ok(DownloadOutcome {
        audio_path,
        cover_path,
        title: meta_title,
        artist: meta_artist,
        album: meta_album,
        raw_output,
    })
}

/// Removes orphan thumbnail files left behind when yt-dlp writes the thumbnail before
/// an audio download fails (e.g. HTTP 403), and prunes any resulting empty folders.
fn cleanup_orphan_thumbnails(music_dir: &Path, written_paths: &[String]) {
    for raw in written_paths {
        let candidate = absolutize_in_dir(music_dir, Path::new(raw));
        let mut variants = vec![candidate.clone()];
        let mut as_jpg = candidate.clone();
        as_jpg.set_extension("jpg");
        if as_jpg != candidate {
            variants.push(as_jpg);
        }
        for path in variants {
            if path.is_file() {
                let _ = fs::remove_file(&path);
                if let Some(parent) = path.parent() {
                    crate::sync::prune_empty_parents(parent, music_dir);
                }
            }
        }
    }
}

fn absolutize_in_dir(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

pub fn extract_thumbnail_path_from_line(line: &str) -> Option<String> {
    // Example: [ThumbnailsConvertor] Converting thumbnail "Artist/Albums/Album/cover.Artist - Title.webp" to jpg
    if let Some(idx) = line.find("Converting thumbnail \"") {
        let after = &line[idx + "Converting thumbnail \"".len()..];
        if let Some(end_quote) = after.find('"') {
            let orig = &after[..end_quote];
            let mut pb = PathBuf::from(orig);
            pb.set_extension("jpg");
            return Some(pb.to_string_lossy().to_string());
        }
    }
    // Example: [info] Writing video thumbnail 41 to: Artist/Albums/Album/cover.Artist - Title.jpg
    if let Some(idx) = line.find("Writing video thumbnail")
        && let Some(to_idx) = line[idx..].find(" to: ")
    {
        let target = line[idx + to_idx + 5..].trim();
        if !target.is_empty() {
            return Some(target.to_string());
        }
    }
    None
}

pub fn resolve_cover_path(
    music_dir: &Path,
    audio_path: &Path,
    captured_thumb: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = captured_thumb {
        let p = absolutize_in_dir(music_dir, Path::new(raw));
        if p.exists() {
            return Some(p);
        }
        let mut as_jpg = p.clone();
        as_jpg.set_extension("jpg");
        if as_jpg.exists() {
            return Some(as_jpg);
        }
    }
    derive_sibling_cover_path(audio_path).filter(|p| p.exists())
}

pub fn derive_sibling_cover_path(audio_path: &Path) -> Option<PathBuf> {
    let parent = audio_path.parent()?;
    let stem = audio_path.file_stem()?.to_string_lossy();
    Some(parent.join(format!("cover.{stem}.jpg")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_playlist_json_and_skips_deleted() {
        let sample = r#"
{"id": "abc123", "title": "One More Time", "artist": "Daft Punk", "album": "Discovery", "duration": 320.4, "playlist_title": "Discovery", "ie_key": "Youtube"}
{"id": "del999", "title": "[Deleted video]", "playlist_title": "Discovery"}
{"id": "def456", "title": "Aerodynamic", "uploader": "Daft Punk", "duration": 207, "webpage_url": "https://music.youtube.com/watch?v=def456", "playlist_title": "Discovery"}
"#;
        let (title, tracks) =
            parse_inspect_json_lines(sample, "https://music.youtube.com/playlist?list=TEST");
        assert_eq!(title, "Discovery");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].video_id, "abc123");
        assert_eq!(tracks[0].duration_secs, Some(320));
        assert_eq!(
            tracks[0].webpage_url,
            "https://music.youtube.com/watch?v=abc123"
        );
        assert_eq!(tracks[1].video_id, "def456");
    }

    #[test]
    fn normalizes_artist_channel_urls_to_releases() {
        assert_eq!(
            normalize_discography_url("https://music.youtube.com/@kanromusic").unwrap(),
            "https://www.youtube.com/@kanromusic/releases"
        );
        assert_eq!(
            normalize_discography_url("https://www.youtube.com/@kanromusic/videos").unwrap(),
            "https://www.youtube.com/@kanromusic/releases"
        );
        assert_eq!(
            normalize_discography_url("https://www.youtube.com/channel/UC12345").unwrap(),
            "https://www.youtube.com/channel/UC12345/releases"
        );
    }

    #[test]
    fn classifies_discography_releases_as_single_or_album() {
        let one_track = vec![DiscoveredTrack {
            video_id: "t1".into(),
            title: "Pinkie".into(),
            artist: Some("Kanro".into()),
            uploader: None,
            album: Some("Pinkie".into()),
            duration_secs: Some(200),
            webpage_url: "https://music.youtube.com/watch?v=t1".into(),
        }];
        let mut two_tracks = one_track.clone();
        two_tracks.push(DiscoveredTrack {
            video_id: "t2".into(),
            title: "Come On".into(),
            artist: Some("Kanro".into()),
            uploader: None,
            album: Some("Angels".into()),
            duration_secs: Some(150),
            webpage_url: "https://music.youtube.com/watch?v=t2".into(),
        });

        assert_eq!(
            classify_release("Pinkie", "Pinkie", &one_track),
            ProfileKind::Single
        );
        assert_eq!(
            classify_release("Angels", "Album - Angels", &two_tracks),
            ProfileKind::Album
        );
        assert_eq!(
            classify_release("Bonus - Single", "Bonus - Single", &two_tracks),
            ProfileKind::Single
        );
    }

    #[test]
    fn extracts_converted_thumbnail_path() {
        let line = r#"[ThumbnailsConvertor] Converting thumbnail "Daft Punk/Albums/Discovery/cover.Daft Punk - One More Time.webp" to jpg"#;
        let parsed = extract_thumbnail_path_from_line(line);
        assert_eq!(
            parsed.as_deref(),
            Some("Daft Punk/Albums/Discovery/cover.Daft Punk - One More Time.jpg")
        );
    }

    #[test]
    fn rejects_invalid_urls() {
        assert!(validate_url_syntax("").is_err());
        assert!(validate_url_syntax("not-a-url").is_err());
        assert!(validate_url_syntax("ftp://example.com/file").is_err());
        assert!(validate_url_syntax("https://music.youtube.com/playlist?list=ABC").is_ok());
    }
}
