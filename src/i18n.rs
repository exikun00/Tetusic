use std::fmt;
use std::fs;
use std::str::FromStr;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

/// Effective runtime display language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Es,
    En,
}

impl Lang {
    /// Returns the Spanish or English string for the active language.
    #[inline]
    pub const fn pick<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Es => es,
            Lang::En => en,
        }
    }

    pub const fn name_in(self, ui_lang: Lang) -> &'static str {
        match (self, ui_lang) {
            (Lang::Es, Lang::Es) => "Español",
            (Lang::En, Lang::Es) => "Inglés",
            (Lang::Es, Lang::En) => "Spanish",
            (Lang::En, Lang::En) => "English",
        }
    }
}

/// Persisted language preference stored in SQLite (`settings.language`).
/// Cannot be overridden via custom environment variables; only changed inside Tetusic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguagePref {
    /// Automatically match the OS locale (Spanish -> ES, any other language -> EN fallback).
    #[default]
    System,
    /// Force Spanish.
    Es,
    /// Force English.
    En,
}

impl LanguagePref {
    pub const fn as_str(self) -> &'static str {
        match self {
            LanguagePref::System => "system",
            LanguagePref::Es => "es",
            LanguagePref::En => "en",
        }
    }

    pub fn resolve(self) -> Lang {
        match self {
            LanguagePref::System => detect_system_lang(),
            LanguagePref::Es => Lang::Es,
            LanguagePref::En => Lang::En,
        }
    }

    pub fn display_name(self, ui_lang: Lang) -> String {
        match self {
            LanguagePref::System => {
                let detected = detect_system_lang();
                match ui_lang {
                    Lang::Es => format!("Sistema ({})", detected.name_in(Lang::Es)),
                    Lang::En => format!("System ({})", detected.name_in(Lang::En)),
                }
            }
            LanguagePref::Es => "Español".to_string(),
            LanguagePref::En => "English".to_string(),
        }
    }

    pub const fn next(self) -> Self {
        match self {
            LanguagePref::System => LanguagePref::Es,
            LanguagePref::Es => LanguagePref::En,
            LanguagePref::En => LanguagePref::System,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            LanguagePref::System => LanguagePref::En,
            LanguagePref::Es => LanguagePref::System,
            LanguagePref::En => LanguagePref::Es,
        }
    }
}

impl fmt::Display for LanguagePref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LanguagePref {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" | "sistema" | "auto" => Ok(LanguagePref::System),
            "es" | "spanish" | "espanol" | "español" => Ok(LanguagePref::Es),
            "en" | "english" | "ingles" | "inglés" => Ok(LanguagePref::En),
            other => anyhow::bail!(
                "Invalid language '{other}'. Valid values: system, es, en"
            ),
        }
    }
}

/// Detects the OS locale and resolves it to Spanish (`es*`) or English (fallback for all other locales).
pub fn detect_system_lang() -> Lang {
    if let Some(locale) = read_os_locale() {
        return lang_from_locale_str(&locale);
    }
    Lang::En
}

pub fn lang_from_locale_str(locale: &str) -> Lang {
    let primary = locale
        .trim()
        .split(['.', '@', '_', '-'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if primary == "es" {
        Lang::Es
    } else {
        Lang::En
    }
}

fn read_os_locale() -> Option<String> {
    // Standard POSIX locale lookup order
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return Some(trimmed.to_string());
            }
        }
    }

    // Fallback to /etc/locale.conf on Linux systems (e.g., systemd services)
    if let Ok(content) = fs::read_to_string("/etc/locale.conf") {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(val) = trimmed
                .strip_prefix("LANG=")
                .or_else(|| trimmed.strip_prefix("LC_ALL="))
            {
                let clean = val.trim().trim_matches('"').trim_matches('\'');
                if !clean.is_empty() {
                    return Some(clean.to_string());
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_spanish_locales_to_es_and_others_to_en() {
        assert_eq!(lang_from_locale_str("es_ES.UTF-8"), Lang::Es);
        assert_eq!(lang_from_locale_str("es_DO.UTF-8"), Lang::Es);
        assert_eq!(lang_from_locale_str("es-419"), Lang::Es);
        assert_eq!(lang_from_locale_str("en_US.UTF-8"), Lang::En);
        assert_eq!(lang_from_locale_str("fr_FR.UTF-8"), Lang::En);
        assert_eq!(lang_from_locale_str("ja_JP.UTF-8"), Lang::En);
        assert_eq!(lang_from_locale_str("C"), Lang::En);
        assert_eq!(lang_from_locale_str(""), Lang::En);
    }

    #[test]
    fn parses_language_preferences() {
        assert_eq!("system".parse::<LanguagePref>().unwrap(), LanguagePref::System);
        assert_eq!("es".parse::<LanguagePref>().unwrap(), LanguagePref::Es);
        assert_eq!("en".parse::<LanguagePref>().unwrap(), LanguagePref::En);
        assert!("de".parse::<LanguagePref>().is_err());
    }
}
