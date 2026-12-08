//! Minimal localization helpers (accessibility + i18n).

use crate::StudioError;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    En,
    Es,
    Fr,
    De,
}

impl Locale {
    pub fn code(&self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Es => "es",
            Locale::Fr => "fr",
            Locale::De => "de",
        }
    }

    pub fn from_code(code: &str) -> Self {
        match code {
            "es" => Locale::Es,
            "fr" => Locale::Fr,
            "de" => Locale::De,
            _ => Locale::En,
        }
    }
}

pub struct Translator {
    locale: Locale,
    strings: HashMap<&'static str, &'static str>,
}

impl Translator {
    pub fn new(locale: Locale) -> Self {
        let mut strings = HashMap::new();
        // English base strings (accessibility labels).
        strings.insert("app.title", "Studio Effects");
        strings.insert("btn.start", "Start");
        strings.insert("btn.stop", "Stop");
        strings.insert("btn.save", "Save Settings");
        strings.insert("label.device", "Processing Device");
        Self { locale, strings }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .map(|s| s.to_string())
            .unwrap_or_else(|| key.to_string())
    }
}

impl Default for Translator {
    fn default() -> Self {
        Self::new(Locale::En)
    }
}

pub fn parse_locale(code: &str) -> Result<Locale, StudioError> {
    Ok(Locale::from_code(code))
}
