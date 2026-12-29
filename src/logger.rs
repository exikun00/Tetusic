use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use chrono::Local;

use crate::models::{LogEntry, LogLevel};
use crate::theme;

const MAX_LOG_SIZE_BYTES: u64 = 5 * 1024 * 1024; // 5 MiB per file
const MAX_ROTATED_FILES: usize = 3;

#[derive(Clone)]
pub struct Logger {
    path: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl Logger {
    pub fn from_db_path(db_path: &Path) -> Result<Self> {
        let base_dir = db_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let logs_dir = base_dir.join("logs");
        fs::create_dir_all(&logs_dir)?;
        let path = logs_dir.join("tetusic.log");
        Ok(Self {
            path,
            lock: Arc::new(Mutex::new(())),
        })
    }

    pub fn log_path(&self) -> &Path {
        &self.path
    }

    pub fn log(&self, level: LogLevel, message: impl Into<String>) -> LogEntry {
        let message = message.into();
        let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let entry = LogEntry {
            timestamp,
            level,
            message,
        };

        if let Ok(_guard) = self.lock.lock() {
            let _ = self.rotate_if_needed();
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)
            {
                let _ = writeln!(
                    file,
                    "{} [{}] {}",
                    entry.timestamp,
                    entry.level.tag(),
                    entry.message
                );
            }
        }

        entry
    }

    pub fn read_recent(&self, limit: usize, only_errors: bool) -> Vec<LogEntry> {
        let Ok(_guard) = self.lock.lock() else {
            return Vec::new();
        };
        if !self.path.exists() {
            return Vec::new();
        }
        let Ok(file) = fs::File::open(&self.path) else {
            return Vec::new();
        };
        let reader = BufReader::new(file);
        let mut entries = Vec::new();
        for line in reader.lines().map_while(Result::ok) {
            if let Some(parsed) = parse_log_line(&line)
                && (!only_errors || parsed.level.is_error_or_warn())
            {
                entries.push(parsed);
            }
        }
        if entries.len() > limit {
            entries.drain(0..entries.len() - limit);
        }
        entries
    }

    fn rotate_if_needed(&self) -> Result<()> {
        let Ok(meta) = fs::metadata(&self.path) else {
            return Ok(());
        };
        if meta.len() < MAX_LOG_SIZE_BYTES {
            return Ok(());
        }

        for i in (1..=MAX_ROTATED_FILES).rev() {
            let dst = rotated_path(&self.path, i);
            if i == MAX_ROTATED_FILES && dst.exists() {
                let _ = fs::remove_file(&dst);
            }
            if i == 1 {
                if self.path.exists() {
                    let _ = fs::rename(&self.path, &dst);
                }
            } else {
                let src = rotated_path(&self.path, i - 1);
                if src.exists() {
                    let _ = fs::rename(&src, &dst);
                }
            }
        }
        Ok(())
    }
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(format!(".{index}"));
    PathBuf::from(os)
}

pub fn parse_log_line(line: &str) -> Option<LogEntry> {
    // Expected format: YYYY-MM-DD HH:MM:SS [TAG ] message
    let open = line.find('[')?;
    let close = line[open..].find(']')? + open;
    let timestamp = line[..open].trim().to_string();
    let tag = &line[open + 1..close];
    let message = line[close + 1..].trim().to_string();
    Some(LogEntry {
        timestamp,
        level: LogLevel::from_tag(tag),
        message,
    })
}

pub fn print_log_entry(entry: &LogEntry) {
    let ts = theme::ansi_muted(&entry.timestamp);
    let badge = match entry.level {
        LogLevel::Info => theme::ansi_indigo("[INFO]"),
        LogLevel::Ok => theme::ansi_green("[OK  ]"),
        LogLevel::Down => theme::ansi_purple("[DOWN]"),
        LogLevel::Del => theme::ansi_yellow("[DEL ]"),
        LogLevel::Warn => theme::ansi_yellow("[WARN]"),
        LogLevel::Error => theme::ansi_red("[ERR ]"),
    };
    if entry.level == LogLevel::Error {
        eprintln!("{ts} {badge} {}", entry.message);
    } else {
        println!("{ts} {badge} {}", entry.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn writes_and_reads_logs() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("tetusic.db");
        let logger = Logger::from_db_path(&db_path).unwrap();
        logger.log(LogLevel::Info, "Inicio de sync");
        logger.log(LogLevel::Error, "Fallo yt-dlp");
        logger.log(LogLevel::Ok, "Descarga completa");

        let all = logger.read_recent(10, false);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].level, LogLevel::Info);
        assert_eq!(all[1].level, LogLevel::Error);
        assert_eq!(all[2].message, "Descarga completa");

        let errs = logger.read_recent(10, true);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].message, "Fallo yt-dlp");
    }
}
