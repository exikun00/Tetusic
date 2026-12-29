// Tetusic — Single-binary TUI and headless music downloader/manager
// Author:       Exikun00
// Repository:   https://github.com/exikun00/tetusic
// Release Date: 2026-12-27
// License:      GNU General Public License v3.0 or later (GPL-3.0-or-later)
//
// Copyright (C) 2026 Exikun00
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program. If not, see <https://www.gnu.org/licenses/>.

mod cli;
mod db;
mod desktop;
mod i18n;
mod logger;
mod models;
mod service;
mod sync;
mod theme;
mod tui;
mod ytdlp;
mod ytmusic;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches};

use crate::cli::Cli;
use crate::db::Database;
use crate::i18n::{Lang, LanguagePref};

pub const APP_AUTHOR: &str = "Exikun00";
pub const APP_REPOSITORY: &str = "https://github.com/exikun00/tetusic";
pub const APP_RELEASE_DATE: &str = "2026-12-27";
pub const APP_LICENSE: &str = "GPL-3.0-or-later";

pub fn formatted_version(lang: Lang) -> String {
    format!(
        "{} ({APP_RELEASE_DATE})\n{}: {APP_AUTHOR}\n{}: {APP_REPOSITORY}\n{}: {APP_LICENSE}",
        env!("CARGO_PKG_VERSION"),
        lang.pick("Autor", "Author"),
        lang.pick("Repositorio", "Repository"),
        lang.pick("Licencia", "License"),
    )
}

fn peek_db_arg() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    for (idx, arg) in args.iter().enumerate() {
        if arg == "--db" {
            return args.get(idx + 1).map(PathBuf::from);
        }
        if let Some(val) = arg.strip_prefix("--db=") {
            return Some(PathBuf::from(val));
        }
    }
    None
}

fn resolve_startup_lang() -> Lang {
    let db_override = peek_db_arg();
    if let Ok(db_path) = Database::resolve_default_path(db_override.as_deref())
        && db_path.exists()
        && let Ok(db) = Database::open(&db_path)
        && let Ok(settings) = db.get_settings()
    {
        return settings.language.resolve();
    }
    LanguagePref::System.resolve()
}

fn main() -> ExitCode {
    let startup_lang = resolve_startup_lang();
    let cmd = cli::localize_command(Cli::command(), startup_lang);
    let matches = cmd.get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(parsed) => parsed,
        Err(err) => err.exit(),
    };

    let result = (|| -> anyhow::Result<()> {
        let db_path = Database::resolve_default_path(cli.db.as_deref())?;
        if !cli.sync && cli.command.is_none() {
            tui::run_tui(&db_path, cli.dir, cli.ip_mode)
        } else {
            cli::run_cli(cli, &db_path)
        }
    })();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{} {err:#}", theme::ansi_red("Error:"));
            ExitCode::FAILURE
        }
    }
}
