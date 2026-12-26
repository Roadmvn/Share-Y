//! Slint owns the UI translation bundle. Native prompts and shortcut labels
//! follow the same selection, including when a window is already open.
use crate::{Language, settings};
use std::{
    fs, io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

static FRENCH: AtomicBool = AtomicBool::new(false);

pub fn is_french() -> bool {
    FRENCH.load(Ordering::Relaxed)
}

pub fn text<T>(english: T, french: T) -> T {
    if is_french() { french } else { english }
}

fn french_locale(locale: &str) -> bool {
    locale
        .split(['-', '_', '.', '@'])
        .next()
        .is_some_and(|language| language.eq_ignore_ascii_case("fr"))
}

pub fn system_is_french() -> bool {
    sys_locale::get_locale()
        .as_deref()
        .is_some_and(french_locale)
}

impl Language {
    fn resolve(self, system_french: bool) -> bool {
        match self {
            Self::Automatic => system_french,
            Self::English => false,
            Self::French => true,
        }
    }

    pub fn activate(self, system_french: bool) -> Result<(), slint::SelectBundledTranslationError> {
        let french = self.resolve(system_french);
        slint::select_bundled_translation(if french { "fr" } else { "en" })?;
        FRENCH.store(french, Ordering::Relaxed);
        Ok(())
    }

    fn read(path: &Path) -> Self {
        match fs::read_to_string(path).unwrap_or_default().trim() {
            "en" => Self::English,
            "fr" => Self::French,
            _ => Self::Automatic,
        }
    }

    fn write(self, path: &Path) -> io::Result<()> {
        let value = match self {
            Self::Automatic => "auto",
            Self::English => "en",
            Self::French => "fr",
        };
        settings::save(path, value)
    }

    pub fn load() -> Self {
        settings::path("language.txt")
            .as_deref()
            .map_or(Self::Automatic, Self::read)
    }

    pub fn save(self) -> io::Result<()> {
        let path = settings::path("language.txt").ok_or(io::ErrorKind::NotFound)?;
        self.write(&path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_french_locales_and_english_fallback() {
        for locale in ["fr", "fr-FR", "fr-CA", "fr_CH.UTF-8", "FR-be", "fr@euro"] {
            assert!(french_locale(locale), "{locale}");
        }
        for locale in ["", "C", "en-FR", "de", "frisian", "es_MX.UTF-8", "zh-Hans"] {
            assert!(!french_locale(locale), "{locale}");
        }
    }

    #[test]
    fn manual_selection_overrides_the_desktop_until_reset() {
        for french in [true, false] {
            assert_eq!(Language::Automatic.resolve(french), french);
            assert!(!Language::English.resolve(french));
            assert!(Language::French.resolve(french));
        }
    }

    #[test]
    fn language_changes_survive_restart_without_altering_shortcuts() {
        let tmp = tempfile::tempdir().unwrap();
        let language = tmp.path().join("ShareY/language.txt");
        let keys = tmp.path().join("ShareY/shortcuts.txt");
        assert_eq!(Language::read(&language), Language::Automatic);
        assert!(!language.exists());
        settings::save(&keys, "zone=F3\nscreen=F4").unwrap();
        for choice in [Language::French, Language::English, Language::Automatic] {
            choice.write(&language).unwrap();
            assert_eq!(Language::read(&language), choice);
        }
        fs::write(&language, "unknown").unwrap();
        assert_eq!(Language::read(&language), Language::Automatic);
        assert_eq!(fs::read_to_string(keys).unwrap(), "zone=F3\nscreen=F4\n");
    }
}
