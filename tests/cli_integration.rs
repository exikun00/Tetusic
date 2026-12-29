use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::tempdir;

fn tetusic_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tetusic"))
}

/// Creates a mock `yt-dlp` executable in `bin_dir` that handles `--version`,
/// `--flat-playlist --dump-json` (for playlists and `/releases` discographies),
/// IP flags (`-4`/`-6`), and download commands matching Tetusic's exact args.
fn create_mock_ytdlp(bin_dir: &Path, flag_log: &Path) -> PathBuf {
    let script_path = bin_dir.join("yt-dlp");
    let script = format!(
        r#"#!/usr/bin/env python3
import json
import os
import sys

args = sys.argv[1:]
with open({flag_log:?}, "a", encoding="utf-8") as lf:
    lf.write(" ".join(args) + "\n")

if "--version" in args:
    print("2026.12.26")
    sys.exit(0)

url = args[-1]

if "--flat-playlist" in args and "--dump-json" in args:
    if "invalid" in url:
        sys.stderr.write("ERROR: Unable to extract playlist\n")
        sys.exit(1)
    if "@kanromusic/releases" in url:
        entries = [
            {{
                "ie_key": "YoutubeTab",
                "id": "OLAK_ALB_1",
                "title": "Angels",
                "url": "https://www.youtube.com/playlist?list=OLAK_ALB_1",
                "playlist_channel": "Kanro",
                "playlist_title": "Kanro - Releases",
            }},
            {{
                "ie_key": "YoutubeTab",
                "id": "OLAK_SGL_1",
                "title": "Pinkie",
                "url": "https://www.youtube.com/playlist?list=OLAK_SGL_1",
                "playlist_channel": "Kanro",
                "playlist_title": "Kanro - Releases",
            }},
        ]
    elif "OLAK_ALB_1" in url:
        entries = [
            {{
                "id": "dsc_alb_1",
                "title": "Come On",
                "artist": "Kanro",
                "album": "Angels",
                "duration": 148,
                "playlist_title": "Album - Angels",
                "webpage_url": "https://music.youtube.com/watch?v=dsc_alb_1",
            }},
            {{
                "id": "dsc_alb_2",
                "title": "Answer Me",
                "artist": "Kanro",
                "album": "Angels",
                "duration": 190,
                "playlist_title": "Album - Angels",
                "webpage_url": "https://music.youtube.com/watch?v=dsc_alb_2",
            }},
        ]
    elif "OLAK_SGL_1" in url:
        entries = [
            {{
                "id": "dsc_sgl_1",
                "title": "Pinkie",
                "artist": "Kanro",
                "album": "Pinkie",
                "duration": 205,
                "playlist_title": "Pinkie",
                "webpage_url": "https://music.youtube.com/watch?v=dsc_sgl_1",
            }},
        ]
    elif "playlist_album" in url:
        entries = [
            {{
                "id": "alb_track_1",
                "title": "One More Time",
                "artist": "Daft Punk",
                "album": "Discovery",
                "duration": 320,
                "playlist_title": "Discovery",
                "webpage_url": "https://music.youtube.com/watch?v=alb_track_1",
            }},
            {{
                "id": "alb_track_2",
                "title": "Digital Love",
                "artist": "Daft Punk",
                "album": "Discovery",
                "duration": 298,
                "playlist_title": "Discovery",
                "webpage_url": "https://music.youtube.com/watch?v=alb_track_2",
            }},
        ]
    elif "playlist_single" in url:
        entries = [
            {{
                "id": "sgl_track_1",
                "title": "Instant Crush",
                "artist": "Daft Punk",
                "album": "Instant Crush",
                "duration": 337,
                "playlist_title": "Instant Crush",
                "webpage_url": "https://music.youtube.com/watch?v=sgl_track_1",
            }}
        ]
    elif "playlist_mix" in url:
        entries = [
            {{
                "id": "mix_track_1",
                "title": "Midnight Lofi Session",
                "uploader": "Lofi Channel",
                "duration": 1800,
                "playlist_title": "Lofi Mixes",
                "webpage_url": "https://music.youtube.com/watch?v=mix_track_1",
            }}
        ]
    else:
        entries = []

    for e in entries:
        print(json.dumps(e))
    sys.exit(0)

# Download simulation: parse -o templates
audio_tmpl = None
thumb_tmpl = None
i = 0
while i < len(args):
    if args[i] == "-o" and i + 1 < len(args):
        val = args[i + 1]
        if val.startswith("thumbnail:"):
            thumb_tmpl = val[len("thumbnail:"):]
        else:
            audio_tmpl = val
        i += 2
    else:
        i += 1

tracks_meta = {{
    "alb_track_1": ("Daft Punk", "Daft Punk", "Discovery", "One More Time"),
    "alb_track_2": ("Daft Punk", "Daft Punk", "Discovery", "Digital Love"),
    "sgl_track_1": ("Daft Punk", "Daft Punk", "Instant Crush", "Instant Crush"),
    "mix_track_1": ("Lofi Channel", "Lofi Channel", "", "Midnight Lofi Session"),
    "dsc_alb_1": ("Kanro", "Kanro", "Angels", "Come On"),
    "dsc_alb_2": ("Kanro", "Kanro", "Angels", "Answer Me"),
    "dsc_sgl_1": ("Kanro", "Kanro", "Pinkie", "Pinkie"),
}}

vid = url.split("v=")[-1]
artist, uploader, album, title = tracks_meta[vid]

import re
def expand(tmpl, ext):
    out = tmpl
    out = out.replace("%(uploader,artist)s", uploader or artist)
    out = out.replace("%(artist,uploader)s", artist or uploader)
    out = out.replace("%(artist)s", artist)
    out = re.sub(r"%\(album(?:\|[^)]*)?\)s", album or "Unknown", out)
    out = out.replace("%(title)s", title)
    out = out.replace("%(ext)s", ext)
    return out

audio_rel = expand(audio_tmpl, "opus")
thumb_rel = expand(thumb_tmpl, "jpg")

os.makedirs(os.path.dirname(audio_rel), exist_ok=True)
os.makedirs(os.path.dirname(thumb_rel), exist_ok=True)

with open(audio_rel, "wb") as f:
    f.write(b"fake-opus-data")
with open(thumb_rel, "wb") as f:
    f.write(b"fake-jpg-data")

print(f'[ThumbnailsConvertor] Converting thumbnail "{{thumb_rel[:-4]}}.webp" to jpg')
print(f"TETUSIC_AUDIO:{{os.path.abspath(audio_rel)}}")
print(f"TETUSIC_META:{{title}}\t{{artist}}\t{{album}}")
sys.exit(0)
"#,
        flag_log = flag_log.to_string_lossy()
    );
    fs::write(&script_path, script).unwrap();
    let mut perms = fs::metadata(&script_path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script_path, perms).unwrap();
    script_path
}

fn run_tetusic(
    args: &[&str],
    mock_bin: &Path,
    db_path: &Path,
    xdg_data: &Path,
) -> std::process::Output {
    let orig_path = std::env::var("PATH").unwrap_or_default();
    let new_path = format!("{}:{orig_path}", mock_bin.display());
    Command::new(tetusic_bin())
        .args(args)
        .env("PATH", new_path)
        .env("TETUSIC_DB", db_path)
        .env("XDG_DATA_HOME", xdg_data)
        .env("TETUSIC_DISABLE_YTMUSIC_API", "1")
        .env("NO_COLOR", "1")
        .output()
        .expect("failed to execute tetusic binary")
}

#[test]
fn full_end_to_end_cli_workflow() {
    let tmp = tempdir().unwrap();
    let mock_bin = tmp.path().join("bin");
    fs::create_dir_all(&mock_bin).unwrap();
    let flag_log = tmp.path().join("ytdlp_args.log");
    create_mock_ytdlp(&mock_bin, &flag_log);

    let db_path = tmp.path().join("data").join("tetusic.db");
    let xdg_data = tmp.path().join("xdg_share");
    let music_dir = tmp.path().join("my_library");

    // 1. Version & config persistence (including IP mode & language)
    let ver = run_tetusic(&["--version"], &mock_bin, &db_path, &xdg_data);
    assert!(ver.status.success());
    let ver_out = String::from_utf8_lossy(&ver.stdout);
    assert!(ver_out.contains("tetusic"));
    assert!(ver_out.contains("1.0.0"));
    assert!(ver_out.contains("Exikun00"));
    assert!(ver_out.contains("https://github.com/exikun00/tetusic"));
    assert!(ver_out.contains("2026-12-27"));
    assert!(ver_out.contains("GPL-3.0-or-later"));

    let set_en = run_tetusic(&["config", "language", "en"], &mock_bin, &db_path, &xdg_data);
    assert!(set_en.status.success());
    let cfg_en = run_tetusic(&["config", "show"], &mock_bin, &db_path, &xdg_data);
    assert!(String::from_utf8_lossy(&cfg_en.stdout).contains("Tetusic Settings"));

    let set_es = run_tetusic(&["config", "language", "es"], &mock_bin, &db_path, &xdg_data);
    assert!(set_es.status.success());
    let cfg_es = run_tetusic(&["config", "show"], &mock_bin, &db_path, &xdg_data);
    assert!(String::from_utf8_lossy(&cfg_es.stdout).contains("Configuración de Tetusic"));

    let set_dir = run_tetusic(
        &["config", "dir", music_dir.to_str().unwrap()],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(set_dir.status.success(), "{}", String::from_utf8_lossy(&set_dir.stderr));

    let set_j = run_tetusic(&["config", "concurrency", "2"], &mock_bin, &db_path, &xdg_data);
    assert!(set_j.status.success());

    // Reject concurrency > 3
    let bad_j = run_tetusic(&["config", "concurrency", "4"], &mock_bin, &db_path, &xdg_data);
    assert!(!bad_j.status.success());

    // 2. Reject invalid link via yt-dlp validation (defaults to -4 IPv4)
    let bad_link = run_tetusic(
        &["album", "https://music.youtube.com/playlist?list=invalid"],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(!bad_link.status.success());
    let logged = fs::read_to_string(&flag_log).unwrap();
    assert!(logged.contains("-4 "), "Default IP mode should pass -4");

    // Verify --ip-mode ipv6 and config ip-mode auto
    let set_ip = run_tetusic(&["config", "ip-mode", "auto"], &mock_bin, &db_path, &xdg_data);
    assert!(set_ip.status.success());
    let _ = fs::write(&flag_log, "");

    // 3. Add Album, Single (--sync -j 2 --ip-mode ipv6), and Mix (--sync)
    let add_alb = run_tetusic(
        &["album", "https://music.youtube.com/playlist?list=playlist_album"],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(add_alb.status.success(), "{}", String::from_utf8_lossy(&add_alb.stderr));
    let auto_logged = fs::read_to_string(&flag_log).unwrap();
    assert!(
        !auto_logged.contains("-4 ") && !auto_logged.contains("-6 "),
        "Auto IP mode should not force -4 or -6: {auto_logged}"
    );

    let _ = fs::write(&flag_log, "");
    let add_sgl = run_tetusic(
        &[
            "single",
            "https://music.youtube.com/playlist?list=playlist_single",
            "--sync",
            "-j",
            "2",
            "--ip-mode",
            "ipv6",
        ],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(add_sgl.status.success(), "{}", String::from_utf8_lossy(&add_sgl.stderr));
    let v6_logged = fs::read_to_string(&flag_log).unwrap();
    assert!(v6_logged.contains("-6 "), "IPv6 override should pass -6");

    let add_mix = run_tetusic(
        &[
            "mix",
            "https://music.youtube.com/playlist?list=playlist_mix",
            "--sync",
        ],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(add_mix.status.success(), "{}", String::from_utf8_lossy(&add_mix.stderr));

    // Verify exact profile folder structures for Single and Mix
    let sgl_audio = music_dir.join("Daft Punk/Singles/Instant Crush/Daft Punk - Instant Crush.opus");
    let sgl_cover = music_dir.join("Daft Punk/Singles/Instant Crush/cover.Daft Punk - Instant Crush.jpg");
    assert!(sgl_audio.exists(), "Single audio missing: {}", sgl_audio.display());
    assert!(sgl_cover.exists(), "Single cover missing: {}", sgl_cover.display());

    let mix_audio = music_dir.join("Lofi Channel/Mixes/Midnight Lofi Session/Lofi Channel - Midnight Lofi Session.opus");
    let mix_cover = music_dir.join("Lofi Channel/Mixes/Midnight Lofi Session/cover.Lofi Channel - Midnight Lofi Session.jpg");
    assert!(mix_audio.exists(), "Mix audio missing: {}", mix_audio.display());
    assert!(mix_cover.exists(), "Mix cover missing: {}", mix_cover.display());

    // 4. Add full Discography and verify automatic Album + Single classification & organization
    let add_dsc = run_tetusic(
        &[
            "discography",
            "https://music.youtube.com/@kanromusic",
            "--sync",
            "-j",
            "2",
        ],
        &mock_bin,
        &db_path,
        &xdg_data,
    );
    assert!(add_dsc.status.success(), "{}", String::from_utf8_lossy(&add_dsc.stderr));
    let dsc_alb1 = music_dir.join("Kanro/Albums/Angels/Kanro - Come On.opus");
    let dsc_alb2 = music_dir.join("Kanro/Albums/Angels/Kanro - Answer Me.opus");
    let dsc_sgl1 = music_dir.join("Kanro/Singles/Pinkie/Kanro - Pinkie.opus");
    let dsc_sgl1_cover = music_dir.join("Kanro/Singles/Pinkie/cover.Kanro - Pinkie.jpg");
    assert!(dsc_alb1.exists(), "Discography album track 1 missing");
    assert!(dsc_alb2.exists(), "Discography album track 2 missing");
    assert!(dsc_sgl1.exists(), "Discography single track missing");
    assert!(dsc_sgl1_cover.exists(), "Discography single cover missing");

    // 5. Headless --sync downloads remaining Album tracks concurrently
    let sync_all = run_tetusic(&["--sync", "-j", "3"], &mock_bin, &db_path, &xdg_data);
    assert!(sync_all.status.success(), "{}", String::from_utf8_lossy(&sync_all.stderr));

    let alb1_audio = music_dir.join("Daft Punk/Albums/Discovery/Daft Punk - One More Time.opus");
    let alb2_audio = music_dir.join("Daft Punk/Albums/Discovery/Daft Punk - Digital Love.opus");
    let alb2_cover = music_dir.join("Daft Punk/Albums/Discovery/cover.Daft Punk - Digital Love.jpg");
    assert!(alb1_audio.exists());
    assert!(alb2_audio.exists());
    assert!(alb2_cover.exists());

    // 6. Exclude alb_track_2 -> appears marked as excluded -> deleted on next --sync
    let excl = run_tetusic(&["exclude", "alb_track_2"], &mock_bin, &db_path, &xdg_data);
    assert!(excl.status.success());

    let songs_before = run_tetusic(&["songs"], &mock_bin, &db_path, &xdg_data);
    let songs_out = String::from_utf8_lossy(&songs_before.stdout);
    assert!(songs_out.contains("Digital Love"));
    assert!(songs_out.contains("excluida"));

    let sync_clean = run_tetusic(&["--sync"], &mock_bin, &db_path, &xdg_data);
    assert!(sync_clean.status.success());
    assert!(alb1_audio.exists());
    assert!(!alb2_audio.exists(), "Excluded audio should be deleted on sync");
    assert!(!alb2_cover.exists(), "Excluded cover should be deleted on sync");

    // Excluded song still visibly displayed in `songs`
    let songs_after = run_tetusic(&["songs"], &mock_bin, &db_path, &xdg_data);
    let songs_after_out = String::from_utf8_lossy(&songs_after.stdout);
    assert!(songs_after_out.contains("Digital Love"));
    assert!(songs_after_out.contains("(excluida)"));

    // 7. Remove Mix source (#3) deletes files and cleans empty folders
    let rm_mix = run_tetusic(&["remove", "3", "--yes"], &mock_bin, &db_path, &xdg_data);
    assert!(rm_mix.status.success(), "{}", String::from_utf8_lossy(&rm_mix.stderr));
    assert!(!mix_audio.exists());
    assert!(!mix_cover.exists());
    assert!(!music_dir.join("Lofi Channel").exists());

    // 8. Persistent logs exist and `tetusic logs` prints entries
    let logs = run_tetusic(&["logs", "-n", "20"], &mock_bin, &db_path, &xdg_data);
    assert!(logs.status.success());
    let logs_out = String::from_utf8_lossy(&logs.stdout);
    assert!(logs_out.contains("Sincronización finalizada"));

    // 9. Desktop install & uninstall into isolated XDG_DATA_HOME
    let desk_in = run_tetusic(&["desktop", "install"], &mock_bin, &db_path, &xdg_data);
    assert!(desk_in.status.success(), "{}", String::from_utf8_lossy(&desk_in.stderr));
    assert!(xdg_data.join("applications/tetusic.desktop").exists());
    assert!(xdg_data.join("icons/hicolor/scalable/apps/tetusic.svg").exists());
    assert!(xdg_data.join("icons/hicolor/256x256/apps/tetusic.png").exists());

    let desk_un = run_tetusic(&["desktop", "uninstall"], &mock_bin, &db_path, &xdg_data);
    assert!(desk_un.status.success());
    assert!(!xdg_data.join("applications/tetusic.desktop").exists());
    assert!(!xdg_data.join("icons/hicolor/scalable/apps/tetusic.svg").exists());
}
