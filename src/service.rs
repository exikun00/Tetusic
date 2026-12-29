use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use directories::BaseDirs;

use crate::i18n::Lang;

const SERVICE_NAME: &str = "tetusic.service";
const TIMER_NAME: &str = "tetusic.timer";
const SYSTEM_UNIT_DIR: &str = "/etc/systemd/system";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceScope {
    User,
    System,
}

impl ServiceScope {
    pub fn display_name(self, lang: Lang) -> &'static str {
        match self {
            ServiceScope::User => lang.pick("usuario", "user"),
            ServiceScope::System => lang.pick("sistema", "system"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ServiceStatus {
    pub scope: ServiceScope,
    pub installed: bool,
    pub active: bool,
    pub schedule: Option<String>,
    pub next_run: Option<String>,
    pub run_as_user: Option<String>,
    pub service_path: PathBuf,
    pub timer_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct InstallServiceOptions {
    pub scope: ServiceScope,
    pub schedule_input: String,
    pub concurrency: Option<u8>,
    pub run_as_user: Option<String>,
    pub db_path_override: Option<PathBuf>,
}

pub fn systemd_unit_dir(scope: ServiceScope) -> Result<PathBuf> {
    match scope {
        ServiceScope::User => systemd_user_dir(),
        ServiceScope::System => Ok(PathBuf::from(SYSTEM_UNIT_DIR)),
    }
}

pub fn systemd_user_dir() -> Result<PathBuf> {
    if let Ok(xdg_cfg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg_cfg.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("systemd").join("user"));
        }
    }
    let base = BaseDirs::new()
        .ok_or_else(|| anyhow::anyhow!("Could not determine user configuration directory"))?;
    Ok(base.config_dir().join("systemd").join("user"))
}

pub fn normalize_calendar_spec(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("Schedule time cannot be empty (example: 03:00).");
    }

    // Support simple HH:MM format -> daily at HH:MM:00
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() == 2
        && parts[0].len() <= 2
        && parts[1].len() == 2
        && let (Ok(h), Ok(m)) = (parts[0].parse::<u8>(), parts[1].parse::<u8>())
    {
        if h < 24 && m < 60 {
            return Ok(format!("*-*-* {h:02}:{m:02}:00"));
        } else {
            bail!("Invalid time '{trimmed}'. Use 24-hour format between 00:00 and 23:59.");
        }
    }

    // Also allow full systemd OnCalendar expressions (e.g. "daily", "Mon..Fri 04:00")
    Ok(trimmed.to_string())
}

pub fn install_timer(opts: &InstallServiceOptions) -> Result<ServiceStatus> {
    let on_calendar = normalize_calendar_spec(&opts.schedule_input)?;
    let unit_dir = systemd_unit_dir(opts.scope)?;
    fs::create_dir_all(&unit_dir).map_err(|e| annotate_fs_error(e, &unit_dir, opts.scope))?;

    let exe_path =
        std::env::current_exe().context("Could not determine current executable path")?;

    let (run_user, user_home) = match opts.scope {
        ServiceScope::User => (None, None),
        ServiceScope::System => {
            let resolved_user = resolve_system_run_user(opts.run_as_user.as_deref())?;
            let home = lookup_user_home(&resolved_user)?;
            (Some(resolved_user), Some(home))
        }
    };

    let (service_content, timer_content) = render_unit_files(
        opts.scope,
        &exe_path,
        &on_calendar,
        opts.concurrency,
        run_user.as_deref(),
        user_home.as_deref(),
        opts.db_path_override.as_deref(),
    );

    let service_path = unit_dir.join(SERVICE_NAME);
    let timer_path = unit_dir.join(TIMER_NAME);

    fs::write(&service_path, service_content)
        .map_err(|e| annotate_fs_error(e, &service_path, opts.scope))?;
    fs::write(&timer_path, timer_content)
        .map_err(|e| annotate_fs_error(e, &timer_path, opts.scope))?;

    match opts.scope {
        ServiceScope::User => {
            run_systemctl(&["--user", "daemon-reload"])?;
            run_systemctl(&["--user", "enable", "--now", TIMER_NAME])?;
        }
        ServiceScope::System => {
            run_systemctl(&["daemon-reload"])?;
            run_systemctl(&["enable", "--now", TIMER_NAME])?;
        }
    }

    status(opts.scope)
}

pub fn uninstall_timer(scope: ServiceScope) -> Result<()> {
    let unit_dir = systemd_unit_dir(scope)?;
    let service_path = unit_dir.join(SERVICE_NAME);
    let timer_path = unit_dir.join(TIMER_NAME);

    let disable_args: &[&str] = match scope {
        ServiceScope::User => &["--user", "disable", "--now", TIMER_NAME],
        ServiceScope::System => &["disable", "--now", TIMER_NAME],
    };
    let _ = Command::new("systemctl").args(disable_args).output();

    if timer_path.exists() {
        fs::remove_file(&timer_path).map_err(|e| annotate_fs_error(e, &timer_path, scope))?;
    }
    if service_path.exists() {
        fs::remove_file(&service_path).map_err(|e| annotate_fs_error(e, &service_path, scope))?;
    }

    let reload_args: &[&str] = match scope {
        ServiceScope::User => &["--user", "daemon-reload"],
        ServiceScope::System => &["daemon-reload"],
    };
    let _ = Command::new("systemctl").args(reload_args).output();

    Ok(())
}

/// Returns status for the requested scope (user or system).
pub fn status(scope: ServiceScope) -> Result<ServiceStatus> {
    let unit_dir = systemd_unit_dir(scope)?;
    let service_path = unit_dir.join(SERVICE_NAME);
    let timer_path = unit_dir.join(TIMER_NAME);
    let installed = service_path.exists() && timer_path.exists();

    let schedule = if timer_path.exists() {
        fs::read_to_string(&timer_path).ok().and_then(|content| {
            content
                .lines()
                .find_map(|l| l.strip_prefix("OnCalendar=").map(|v| v.trim().to_string()))
        })
    } else {
        None
    };

    let run_as_user = if scope == ServiceScope::System && service_path.exists() {
        fs::read_to_string(&service_path).ok().and_then(|content| {
            content
                .lines()
                .find_map(|l| l.strip_prefix("User=").map(|v| v.trim().to_string()))
        })
    } else {
        None
    };

    let active = if installed {
        let mut cmd = Command::new("systemctl");
        if scope == ServiceScope::User {
            cmd.arg("--user");
        }
        cmd.args(["is-active", "--quiet", TIMER_NAME])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        false
    };

    let next_run = if active {
        let mut cmd = Command::new("systemctl");
        if scope == ServiceScope::User {
            cmd.arg("--user");
        }
        cmd.args([
            "show",
            TIMER_NAME,
            "--property=NextElapseUSecRealtime",
            "--value",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty() && s != "n/a")
    } else {
        None
    };

    Ok(ServiceStatus {
        scope,
        installed,
        active,
        schedule,
        next_run,
        run_as_user,
        service_path,
        timer_path,
    })
}

/// Returns the user timer status if installed, otherwise falls back to the system timer if installed.
pub fn status_effective() -> Result<ServiceStatus> {
    let user_status = status(ServiceScope::User)?;
    if user_status.installed {
        return Ok(user_status);
    }
    if let Ok(system_status) = status(ServiceScope::System)
        && system_status.installed
    {
        return Ok(system_status);
    }
    Ok(user_status)
}

fn render_unit_files(
    scope: ServiceScope,
    exe_path: &Path,
    on_calendar: &str,
    concurrency: Option<u8>,
    run_user: Option<&str>,
    user_home: Option<&Path>,
    db_path_override: Option<&Path>,
) -> (String, String) {
    let exe_str = exe_path.to_string_lossy();
    let exec_line = if let Some(j) = concurrency {
        format!("\"{exe_str}\" --sync --concurrency {j}")
    } else {
        format!("\"{exe_str}\" --sync")
    };

    let mut service_lines = vec![
        "[Unit]".to_string(),
        "Description=Tetusic — Scheduled automatic music sync".to_string(),
        "After=network-online.target".to_string(),
        "Wants=network-online.target".to_string(),
        String::new(),
        "[Service]".to_string(),
        "Type=oneshot".to_string(),
    ];

    match scope {
        ServiceScope::User => {
            let path_env = std::env::var("PATH")
                .unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_string());
            service_lines.push(format!("Environment=\"PATH={path_env}\""));
            if let Some(db_override) = db_path_override {
                service_lines.push(format!(
                    "Environment=\"TETUSIC_DB={}\"",
                    db_override.display()
                ));
            }
        }
        ServiceScope::System => {
            if let Some(user) = run_user {
                service_lines.push(format!("User={user}"));
            }
            if let Some(home) = user_home {
                service_lines.push(format!("WorkingDirectory={}", home.display()));
            }
            let path_env = build_system_path_env(user_home);
            service_lines.push(format!("Environment=\"PATH={path_env}\""));

            let resolved_db = db_path_override.map(Path::to_path_buf).or_else(|| {
                user_home.map(|h| h.join(".local").join("share").join("tetusic").join("tetusic.db"))
            });
            if let Some(db_path) = resolved_db {
                service_lines.push(format!("Environment=\"TETUSIC_DB={}\"", db_path.display()));
            }
        }
    }

    service_lines.push(format!("ExecStart={exec_line}"));
    let mut service_content = service_lines.join("\n");
    service_content.push('\n');

    let timer_content = format!(
        "[Unit]\n\
         Description=Tetusic scheduled sync timer\n\
         \n\
         [Timer]\n\
         OnCalendar={on_calendar}\n\
         Persistent=true\n\
         RandomizedDelaySec=60\n\
         \n\
         [Install]\n\
         WantedBy=timers.target\n"
    );

    (service_content, timer_content)
}

fn build_system_path_env(user_home: Option<&Path>) -> String {
    let mut entries: Vec<String> = Vec::new();
    if let Some(home) = user_home {
        // Include pip/pipx user binaries (~/.local/bin) and deno (~/.deno/bin if present)
        entries.push(home.join(".local").join("bin").to_string_lossy().to_string());
        let deno_bin = home.join(".deno").join("bin");
        if deno_bin.is_dir() {
            entries.push(deno_bin.to_string_lossy().to_string());
        }
    }
    for default_dir in ["/usr/local/bin", "/usr/bin", "/bin"] {
        if !entries.iter().any(|e| e == default_dir) {
            entries.push(default_dir.to_string());
        }
    }
    entries.join(":")
}

fn resolve_system_run_user(explicit: Option<&str>) -> Result<String> {
    if let Some(user) = explicit {
        let trimmed = user.trim();
        if trimmed.is_empty() {
            bail!("--user cannot be empty.");
        }
        return Ok(trimmed.to_string());
    }
    if let Ok(sudo_user) = std::env::var("SUDO_USER") {
        let trimmed = sudo_user.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    Ok("root".to_string())
}

fn lookup_user_home(username: &str) -> Result<PathBuf> {
    let content = fs::read_to_string("/etc/passwd")
        .context("Could not read /etc/passwd to resolve user home directory")?;
    parse_passwd_home(&content, username)
        .ok_or_else(|| anyhow::anyhow!("System user '{username}' was not found in /etc/passwd."))
}

fn parse_passwd_home(passwd_content: &str, username: &str) -> Option<PathBuf> {
    for line in passwd_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.split(':');
        let name = fields.next()?;
        if name == username {
            // /etc/passwd fields: name:pw:uid:gid:gecos:home:shell
            let home = fields.nth(4)?.trim();
            if !home.is_empty() {
                return Some(PathBuf::from(home));
            }
        }
    }
    None
}

fn annotate_fs_error(err: std::io::Error, path: &Path, scope: ServiceScope) -> anyhow::Error {
    if scope == ServiceScope::System && err.kind() == ErrorKind::PermissionDenied {
        anyhow::anyhow!(
            "Permission denied accessing '{}'. Run this command with sudo for --system.",
            path.display()
        )
    } else {
        anyhow::Error::new(err).context(format!("Filesystem error on '{}'", path.display()))
    }
}

fn run_systemctl(args: &[&str]) -> Result<()> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .context("Could not execute 'systemctl'. Are you running on a systemd-based system?")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("systemctl {} failed: {}", args.join(" "), stderr.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hh_mm_schedule() {
        assert_eq!(normalize_calendar_spec("03:00").unwrap(), "*-*-* 03:00:00");
        assert_eq!(normalize_calendar_spec("9:30").unwrap(), "*-*-* 09:30:00");
        assert!(normalize_calendar_spec("25:00").is_err());
        assert_eq!(normalize_calendar_spec("daily").unwrap(), "daily");
    }

    #[test]
    fn parses_passwd_home_directory() {
        let sample = "\
root:x:0:0:root:/root:/bin/bash
media:x:1001:1001:Media Server:/srv/media:/usr/sbin/nologin
";
        assert_eq!(
            parse_passwd_home(sample, "root"),
            Some(PathBuf::from("/root"))
        );
        assert_eq!(
            parse_passwd_home(sample, "media"),
            Some(PathBuf::from("/srv/media"))
        );
        assert_eq!(parse_passwd_home(sample, "missing"), None);
    }

    #[test]
    fn renders_system_service_unit_with_user_and_db() {
        let (service, timer) = render_unit_files(
            ServiceScope::System,
            Path::new("/usr/local/bin/tetusic"),
            "*-*-* 03:00:00",
            Some(2),
            Some("media"),
            Some(Path::new("/home/media")),
            None,
        );

        assert!(service.contains("User=media\n"));
        assert!(service.contains("WorkingDirectory=/home/media\n"));
        assert!(service.contains("Environment=\"PATH=/home/media/.local/bin:"));
        assert!(service.contains("Environment=\"TETUSIC_DB=/home/media/.local/share/tetusic/tetusic.db\"\n"));
        assert!(service.contains("ExecStart=\"/usr/local/bin/tetusic\" --sync --concurrency 2\n"));
        assert!(timer.contains("OnCalendar=*-*-* 03:00:00\n"));
        assert!(timer.contains("Persistent=true\n"));
    }

    #[test]
    fn renders_user_service_unit_without_user_directive() {
        let (service, _) = render_unit_files(
            ServiceScope::User,
            Path::new("/home/alice/.local/bin/tetusic"),
            "*-*-* 04:30:00",
            None,
            None,
            None,
            None,
        );

        assert!(!service.contains("User="));
        assert!(!service.contains("WorkingDirectory="));
        assert!(service.contains("ExecStart=\"/home/alice/.local/bin/tetusic\" --sync\n"));
    }
}
