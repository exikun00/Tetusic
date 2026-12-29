use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use directories::BaseDirs;

const ICON_SVG: &[u8] = include_bytes!("../assets/icons/hicolor/scalable/apps/tetusic.svg");
const ICON_16: &[u8] = include_bytes!("../assets/icons/hicolor/16x16/apps/tetusic.png");
const ICON_32: &[u8] = include_bytes!("../assets/icons/hicolor/32x32/apps/tetusic.png");
const ICON_48: &[u8] = include_bytes!("../assets/icons/hicolor/48x48/apps/tetusic.png");
const ICON_64: &[u8] = include_bytes!("../assets/icons/hicolor/64x64/apps/tetusic.png");
const ICON_128: &[u8] = include_bytes!("../assets/icons/hicolor/128x128/apps/tetusic.png");
const ICON_256: &[u8] = include_bytes!("../assets/icons/hicolor/256x256/apps/tetusic.png");
const ICON_512: &[u8] = include_bytes!("../assets/icons/hicolor/512x512/apps/tetusic.png");
const DESKTOP_TEMPLATE: &str = include_str!("../assets/tetusic.desktop");

const PNG_ICONS: &[(&str, &[u8])] = &[
    ("16x16", ICON_16),
    ("32x32", ICON_32),
    ("48x48", ICON_48),
    ("64x64", ICON_64),
    ("128x128", ICON_128),
    ("256x256", ICON_256),
    ("512x512", ICON_512),
];

#[derive(Debug, Clone)]
pub struct DesktopInstallReport {
    pub desktop_file: PathBuf,
    pub icons_root: PathBuf,
    pub icons_written: usize,
}

fn share_base_dir(system_wide: bool) -> Result<PathBuf> {
    if system_wide {
        return Ok(PathBuf::from("/usr/local/share"));
    }
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    let base = BaseDirs::new()
        .ok_or_else(|| anyhow::anyhow!("No se pudo determinar ~/.local/share"))?;
    Ok(base.data_local_dir().to_path_buf())
}

pub fn install(system_wide: bool, exec_override: Option<&Path>) -> Result<DesktopInstallReport> {
    let base = share_base_dir(system_wide)?;
    let icons_root = base.join("icons").join("hicolor");
    let apps_dir = base.join("applications");

    let svg_dir = icons_root.join("scalable").join("apps");
    fs::create_dir_all(&svg_dir)
        .with_context(|| format!("No se pudo crear {}", svg_dir.display()))?;
    fs::write(svg_dir.join("tetusic.svg"), ICON_SVG)?;

    let mut icons_written = 1usize;
    for (size, bytes) in PNG_ICONS {
        let dir = icons_root.join(size).join("apps");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("tetusic.png"), bytes)?;
        icons_written += 1;
    }

    fs::create_dir_all(&apps_dir)?;
    let exec_target = if let Some(custom) = exec_override {
        custom.to_string_lossy().to_string()
    } else if crate::ytdlp::find_in_path("tetusic").is_some() {
        "tetusic".to_string()
    } else {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "tetusic".to_string())
    };

    let desktop_content = DESKTOP_TEMPLATE.replace("Exec=tetusic", &format!("Exec={exec_target}"));
    let desktop_file = apps_dir.join("tetusic.desktop");
    fs::write(&desktop_file, desktop_content)?;

    refresh_desktop_caches(&icons_root, &apps_dir);

    Ok(DesktopInstallReport {
        desktop_file,
        icons_root,
        icons_written,
    })
}

pub fn uninstall(system_wide: bool) -> Result<usize> {
    let base = share_base_dir(system_wide)?;
    let icons_root = base.join("icons").join("hicolor");
    let apps_dir = base.join("applications");

    let mut removed = 0usize;
    let desktop_file = apps_dir.join("tetusic.desktop");
    if desktop_file.exists() {
        fs::remove_file(&desktop_file)?;
        removed += 1;
    }

    let svg_file = icons_root.join("scalable").join("apps").join("tetusic.svg");
    if svg_file.exists() {
        fs::remove_file(&svg_file)?;
        removed += 1;
    }

    for (size, _) in PNG_ICONS {
        let png = icons_root.join(size).join("apps").join("tetusic.png");
        if png.exists() {
            fs::remove_file(&png)?;
            removed += 1;
        }
    }

    refresh_desktop_caches(&icons_root, &apps_dir);
    Ok(removed)
}

pub fn is_installed() -> bool {
    let user_ok = share_base_dir(false)
        .map(|b| b.join("applications").join("tetusic.desktop").exists())
        .unwrap_or(false);
    let sys_ok = Path::new("/usr/local/share/applications/tetusic.desktop").exists()
        || Path::new("/usr/share/applications/tetusic.desktop").exists();
    user_ok || sys_ok
}

fn refresh_desktop_caches(icons_root: &Path, apps_dir: &Path) {
    let _ = Command::new("gtk-update-icon-cache")
        .args(["-f", "-t"])
        .arg(icons_root)
        .output();
    let _ = Command::new("update-desktop-database")
        .arg(apps_dir)
        .output();
}
