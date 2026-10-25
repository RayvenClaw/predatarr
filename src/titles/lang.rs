//! Which languages an instance wants titles in (German, English, Japanese). The *arr lists
//! alternate titles without a language, so those are judged by their script and by whether a
//! source that does know the language (IMDb, Wikidata) has data for the item.

use crate::settings::InstanceSettings;

pub const GERMAN: &str = "de";
pub const ENGLISH: &str = "en";
pub const JAPANESE: &str = "ja";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Langs {
    pub de: bool,
    pub en: bool,
    pub ja: bool,
}

impl Langs {
    pub const ALL: Self = Self { de: true, en: true, ja: true };

    pub fn from_settings(s: &InstanceSettings) -> Self {
        Self { de: s.titles_lang_de, en: s.titles_lang_en, ja: s.titles_lang_ja }
    }

    pub fn allows(self, lang: &str) -> bool {
        match lang {
            GERMAN => self.de,
            ENGLISH => self.en,
            JAPANESE => self.ja,
            _ => false,
        }
    }
}

/// The language of an IMDb `akas` row, when it is one we keep.
pub fn imdb_lang(region: Option<&str>, language: Option<&str>) -> Option<&'static str> {
    if matches!(region, Some("DE" | "AT" | "CH")) || language == Some("de") {
        return Some(GERMAN);
    }
    match (language, region) {
        (Some("en"), _) => Some(ENGLISH),
        (Some("ja"), _) => Some(JAPANESE),
        (Some(_), _) => None,
        (None, Some("US" | "GB" | "AU" | "CA" | "IE" | "NZ" | "XWW")) => Some(ENGLISH),
        (None, Some("JP")) => Some(JAPANESE),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    /// Latin letters only: German, English, French, Polish… the script cannot tell.
    Latin,
    /// Kana or Han characters.
    Japanese,
    /// Cyrillic, Greek, Hangul, Arabic… none of the supported languages.
    Other,
}

pub fn script(title: &str) -> Script {
    let (mut han, mut other) = (false, false);
    for c in title.chars() {
        match c as u32 {
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => return Script::Japanese,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF => han = true,
            0x0000..=0x024F | 0x1E00..=0x1EFF => {}
            _ if c.is_alphabetic() => other = true,
            _ => {}
        }
    }
    if other {
        Script::Other
    } else if han {
        Script::Japanese
    } else {
        Script::Latin
    }
}

/// One stored alias, as the filter sees it.
pub struct Judged<'a> {
    pub title: &'a str,
    pub source: &'a str,
    pub role: &'a str,
    pub lang: &'a str,
}

/// Whether an item has titles from a source that knows their language.
fn has_language_data(aliases: &[Judged<'_>]) -> bool {
    aliases.iter().any(|a| a.source != "arr" && a.source != "manual" && a.role != "original" && a.lang != "und")
}

/// Drop the aliases an instance did not ask for, keeping the order of the rest.
pub fn retain<T>(langs: Langs, items: &mut Vec<T>, judge: impl for<'a> Fn(&'a T) -> Judged<'a>) {
    let has_data = has_language_data(&items.iter().map(&judge).collect::<Vec<_>>());
    items.retain(|i| wanted(langs, &judge(i), has_data));
}

/// Whether to show and use an alias. The user's own titles, the original title and anything
/// from a source that names the language is judged by that; an *arr alternate by its script,
/// and a Latin one only while no source knows better (it is likely another language then).
pub fn wanted(langs: Langs, a: &Judged<'_>, has_data: bool) -> bool {
    if a.source == "manual" || a.role == "original" {
        return true;
    }
    if a.source != "arr" {
        return langs.allows(a.lang);
    }
    match script(a.title) {
        Script::Japanese => langs.ja,
        Script::Other => false,
        Script::Latin => !has_data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts() {
        assert_eq!(script("Dreamship Carnival"), Script::Latin);
        assert_eq!(script("A Espaçonave das Festas"), Script::Latin);
        assert_eq!(script("Gwiezdne bale: Część I - Zimowy Świerk"), Script::Latin);
        assert_eq!(script("ドリームシップ エピソード1/2"), Script::Japanese);
        assert_eq!(script("千と千尋の神隠し"), Script::Japanese);
        assert_eq!(script("Космический океан. Эпизод 1"), Script::Other);
        assert_eq!(script("기생충"), Script::Other);
        assert_eq!(script("2012"), Script::Latin);
    }

    #[test]
    fn imdb_rows() {
        assert_eq!(imdb_lang(Some("AT"), None), Some("de"));
        assert_eq!(imdb_lang(Some("US"), Some("en")), Some("en"));
        assert_eq!(imdb_lang(Some("XWW"), None), Some("en"));
        assert_eq!(imdb_lang(Some("JP"), Some("ja")), Some("ja"));
        assert_eq!(imdb_lang(Some("US"), Some("es")), None);
        assert_eq!(imdb_lang(Some("FR"), Some("fr")), None);
    }

    #[test]
    fn arr_titles_need_a_script_or_no_better_source() {
        let arr = |t| Judged { title: t, source: "arr", role: "alternative", lang: "und" };
        let langs = Langs { de: true, en: true, ja: false };
        assert!(wanted(langs, &arr("La Parade"), false));
        assert!(!wanted(langs, &arr("La Parade"), true));
        assert!(!wanted(langs, &arr("ドリーム"), false));
        assert!(wanted(Langs::ALL, &arr("ドリーム"), true));
        assert!(!wanted(Langs::ALL, &arr("Космос"), false));
        let imdb = Judged { title: "Der Pate", source: "imdb", role: "official", lang: "de" };
        assert!(wanted(langs, &imdb, true));
        assert!(!wanted(Langs { de: false, ..langs }, &imdb, true));
    }
}
