//! Which languages an instance wants titles in. The *arr lists alternate titles without a
//! language, so those are judged by their script and by whether a source that does know the
//! language (IMDb, Wikidata) has data for the item.

use crate::settings::InstanceSettings;

pub const GERMAN: &str = "de";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    /// Latin letters only: German, English, French, Polish… the script cannot tell.
    Latin,
    /// Kana, with or without kanji: Japanese.
    Kana,
    /// Han characters without kana: Chinese or Japanese.
    Han,
    Hangul,
    Cyrillic,
    Greek,
    Hebrew,
    Arabic,
    Devanagari,
    Bengali,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Thai,
    /// A script none of the supported languages is written in.
    Other,
}

/// A language titles can be kept in.
pub struct TitleLang {
    /// ISO 639-1: what the settings and `title_alias.lang` hold.
    pub code: &'static str,
    pub name: &'static str,
    /// Scripts its titles are written in.
    pub scripts: &'static [Script],
    /// Further codes the IMDb dataset uses for it (`cmn` for Chinese, `nb` for Norwegian).
    pub imdb: &'static [&'static str],
    /// IMDb regions whose rows without a language are taken to be in it.
    pub regions: &'static [&'static str],
}

const fn l(
    code: &'static str,
    name: &'static str,
    scripts: &'static [Script],
    imdb: &'static [&'static str],
    regions: &'static [&'static str],
) -> TitleLang {
    TitleLang { code, name, scripts, imdb, regions }
}

use Script::*;

/// Every language titles can be kept in. At most 64, so a set of them fits [`Langs`]. A region
/// whose titles come in several languages (Belgium, India) is left out of all of them.
pub const LANGUAGES: &[TitleLang] = &[
    l("de", "German", &[Latin], &[], &["DE", "AT", "CH"]),
    l("en", "English", &[Latin], &[], &["US", "GB", "AU", "CA", "IE", "NZ", "XWW"]),
    l("ja", "Japanese", &[Kana, Han], &[], &["JP"]),
    l("ar", "Arabic", &[Arabic], &[], &["EG", "SA", "AE", "JO", "LB", "SY", "IQ", "KW", "QA"]),
    l("bg", "Bulgarian", &[Cyrillic], &[], &["BG"]),
    l("bn", "Bengali", &[Bengali], &[], &["BD"]),
    l("ca", "Catalan", &[Latin], &[], &[]),
    l("cs", "Czech", &[Latin], &[], &["CZ"]),
    l("da", "Danish", &[Latin], &[], &["DK"]),
    l("el", "Greek", &[Greek], &[], &["GR", "CY"]),
    l(
        "es",
        "Spanish",
        &[Latin],
        &[],
        &[
            "ES", "MX", "AR", "CL", "CO", "PE", "VE", "UY", "EC", "BO", "PY", "CR", "CU", "DO", "GT", "HN", "NI", "PA",
            "SV", "PR",
        ],
    ),
    l("et", "Estonian", &[Latin], &[], &["EE"]),
    l("eu", "Basque", &[Latin], &[], &[]),
    l("fa", "Persian", &[Arabic], &[], &["IR"]),
    l("fi", "Finnish", &[Latin], &[], &["FI"]),
    l("fr", "French", &[Latin], &[], &["FR"]),
    l("gl", "Galician", &[Latin], &[], &[]),
    l("he", "Hebrew", &[Hebrew], &[], &["IL"]),
    l("hi", "Hindi", &[Devanagari], &[], &[]),
    l("hr", "Croatian", &[Latin], &[], &["HR"]),
    l("hu", "Hungarian", &[Latin], &[], &["HU"]),
    l("id", "Indonesian", &[Latin], &[], &["ID"]),
    l("is", "Icelandic", &[Latin], &[], &["IS"]),
    l("it", "Italian", &[Latin], &[], &["IT"]),
    l("kn", "Kannada", &[Kannada], &[], &[]),
    l("ko", "Korean", &[Hangul, Han], &[], &["KR"]),
    l("lt", "Lithuanian", &[Latin], &[], &["LT"]),
    l("lv", "Latvian", &[Latin], &[], &["LV"]),
    l("ml", "Malayalam", &[Malayalam], &[], &[]),
    l("mr", "Marathi", &[Devanagari], &[], &[]),
    l("ms", "Malay", &[Latin], &[], &["MY"]),
    l("nl", "Dutch", &[Latin], &[], &["NL"]),
    l("no", "Norwegian", &[Latin], &["nb", "nn"], &["NO"]),
    l("pl", "Polish", &[Latin], &[], &["PL"]),
    l("pt", "Portuguese", &[Latin], &[], &["PT", "BR"]),
    l("ro", "Romanian", &[Latin], &[], &["RO"]),
    l("ru", "Russian", &[Cyrillic], &[], &["RU", "SUHH"]),
    l("sk", "Slovak", &[Latin], &[], &["SK"]),
    l("sl", "Slovenian", &[Latin], &[], &["SI"]),
    l("sr", "Serbian", &[Cyrillic, Latin], &[], &["RS"]),
    l("sv", "Swedish", &[Latin], &[], &["SE"]),
    l("ta", "Tamil", &[Tamil], &[], &[]),
    l("te", "Telugu", &[Telugu], &[], &[]),
    l("th", "Thai", &[Thai], &[], &["TH"]),
    l("tl", "Filipino", &[Latin], &["fil"], &[]),
    l("tr", "Turkish", &[Latin], &[], &["TR"]),
    l("uk", "Ukrainian", &[Cyrillic], &[], &["UA"]),
    l("vi", "Vietnamese", &[Latin], &[], &["VN"]),
    l("zh", "Chinese", &[Han], &["cmn", "yue"], &["CN", "TW", "HK"]),
];

/// The table entry for a code.
pub fn find(code: &str) -> Option<&'static TitleLang> {
    LANGUAGES.iter().find(|l| l.code == code)
}

/// How preferred a title in `code` from `region` is among that language's titles: the table lists
/// each language's home region first, so `DE` goes before `AT` before `CH`, and a French title
/// from `FR` before one from `CA`. A region outside the language's own comes last.
pub fn region_rank(code: &str, region: Option<&str>) -> u16 {
    find(code).zip(region).and_then(|(l, r)| l.regions.iter().position(|c| *c == r)).map_or(u16::MAX, |i| i as u16)
}

/// How preferred an alias is for an instance that lists `codes`: by the place of its language in
/// the list, then by [`region_rank`]. Lower is better.
pub fn alias_rank<S: AsRef<str>>(codes: &[S], code: &str, region: Option<&str>) -> u32 {
    let place = codes.iter().position(|c| c.as_ref() == code).map_or(u16::MAX, |i| i as u16);
    u32::from(place) << 16 | u32::from(region_rank(code, region))
}

/// Where a language stands in [`LANGUAGES`]: a stable order, not a preference.
pub fn position(code: &str) -> u16 {
    LANGUAGES.iter().position(|l| l.code == code).map_or(u16::MAX, |i| i as u16)
}

/// A set of [`LANGUAGES`], one bit per entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Langs(u64);

impl Langs {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(if LANGUAGES.len() == 64 { u64::MAX } else { (1 << LANGUAGES.len()) - 1 });

    /// The set of `codes`; unknown ones are ignored (settings are validated before this).
    pub fn of<S: AsRef<str>>(codes: &[S]) -> Self {
        Self(codes.iter().filter_map(|c| bit(c.as_ref())).fold(0, |acc, b| acc | b))
    }

    pub fn from_settings(s: &InstanceSettings) -> Self {
        Self::of(&s.titles_languages)
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn allows(self, code: &str) -> bool {
        bit(code).is_some_and(|b| self.0 & b != 0)
    }

    /// The languages in the set, in table order.
    pub fn iter(self) -> impl Iterator<Item = &'static TitleLang> {
        LANGUAGES.iter().enumerate().filter(move |(i, _)| self.0 & (1 << i) != 0).map(|(_, l)| l)
    }

    /// Whether a language in the set is written in `script`.
    pub fn writes(self, script: Script) -> bool {
        self.iter().any(|l| l.scripts.contains(&script))
    }

    /// A stable fingerprint, for remembering what a pass fetched.
    pub fn bits(self) -> u64 {
        self.0
    }
}

fn bit(code: &str) -> Option<u64> {
    LANGUAGES.iter().position(|l| l.code == code).map(|i| 1 << i)
}

/// The language of an IMDb `akas` row, when it is one we keep. Germany and Austria win over the
/// row's language, and so does Switzerland unless the row says French or Italian (Swiss rows are
/// German titles more often than not); otherwise the language
/// decides, and a row without one is judged by its region.
pub fn imdb_lang(region: Option<&str>, language: Option<&str>) -> Option<&'static str> {
    let swiss_other = region == Some("CH") && matches!(language, Some("fr" | "it"));
    if !swiss_other && (matches!(region, Some("DE" | "AT" | "CH")) || language == Some(GERMAN)) {
        return Some(GERMAN);
    }
    match (language, region) {
        (Some(code), _) => LANGUAGES.iter().find(|l| l.code == code || l.imdb.contains(&code)).map(|l| l.code),
        (None, Some(region)) => LANGUAGES.iter().find(|l| l.regions.contains(&region)).map(|l| l.code),
        (None, None) => None,
    }
}

pub fn script(title: &str) -> Script {
    let (mut han, mut found) = (false, None);
    for c in title.chars() {
        let s = match c as u32 {
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => return Kana,
            0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => {
                han = true;
                continue;
            }
            0x0000..=0x024F | 0x1E00..=0x1EFF => continue,
            0x0370..=0x03FF | 0x1F00..=0x1FFF => Greek,
            0x0400..=0x052F => Cyrillic,
            0x0590..=0x05FF => Hebrew,
            0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Arabic,
            0x0900..=0x097F => Devanagari,
            0x0980..=0x09FF => Bengali,
            0x0B80..=0x0BFF => Tamil,
            0x0C00..=0x0C7F => Telugu,
            0x0C80..=0x0CFF => Kannada,
            0x0D00..=0x0D7F => Malayalam,
            0x0E00..=0x0E7F => Thai,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Hangul,
            _ if c.is_alphabetic() => Other,
            _ => continue,
        };
        // Two different non-Latin scripts: none of the languages writes such a title.
        match found {
            None => found = Some(s),
            Some(f) if f != s => return Other,
            Some(_) => {}
        }
    }
    match (found, han) {
        (Some(s), _) => s,
        (None, true) => Han,
        (None, false) => Latin,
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
        Other => false,
        Latin => !has_data && langs.writes(Latin),
        s => langs.writes(s),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_table_is_consistent() {
        assert!(LANGUAGES.len() <= 64);
        let mut codes = HashSet::new();
        let mut regions = HashSet::new();
        for l in LANGUAGES {
            assert!(l.code.len() == 2 && l.code.bytes().all(|b| b.is_ascii_lowercase()), "{}", l.code);
            assert!(codes.insert(l.code), "{} twice", l.code);
            assert!(!l.scripts.is_empty() && !l.scripts.contains(&Other), "{}", l.code);
            for r in l.regions {
                assert!(regions.insert(*r), "region {r} belongs to two languages");
            }
            for c in l.imdb {
                assert!(codes.insert(c), "{c} twice");
            }
        }
        assert_eq!(Langs::ALL.iter().count(), LANGUAGES.len());
    }

    #[test]
    fn sets() {
        let s = Langs::of(&["fr", "ja", "xx"]);
        assert!(s.allows("fr") && s.allows("ja") && !s.allows("de") && !s.allows("xx"));
        assert_eq!(s.iter().map(|l| l.code).collect::<Vec<_>>(), ["ja", "fr"]);
        assert!(s.writes(Han) && s.writes(Latin) && !s.writes(Cyrillic));
        assert!(Langs::of::<&str>(&[]).is_empty());
        assert_eq!(s.union(Langs::of(&["de"])), Langs::of(&["de", "fr", "ja"]));
    }

    #[test]
    fn scripts() {
        assert_eq!(script("Dreamship Carnival"), Latin);
        assert_eq!(script("A Espaçonave das Festas"), Latin);
        assert_eq!(script("Gwiezdne bale: Część I - Zimowy Świerk"), Latin);
        assert_eq!(script("ドリームシップ エピソード1/2"), Kana);
        assert_eq!(script("千と千尋の神隠し"), Kana);
        assert_eq!(script("千与千寻"), Han);
        assert_eq!(script("Космический океан. Эпизод 1"), Cyrillic);
        assert_eq!(script("기생충"), Hangul);
        assert_eq!(script("Ο Νονός"), Greek);
        assert_eq!(script("הסנדק"), Hebrew);
        assert_eq!(script("العراب"), Arabic);
        assert_eq!(script("शोले"), Devanagari);
        assert_eq!(script("Космос ბოლო"), Other);
        assert_eq!(script("2012"), Latin);
    }

    #[test]
    fn imdb_rows() {
        assert_eq!(imdb_lang(Some("AT"), None), Some("de"));
        assert_eq!(imdb_lang(Some("CH"), Some("fr")), Some("fr"));
        assert_eq!(imdb_lang(Some("CH"), Some("it")), Some("it"));
        assert_eq!(imdb_lang(Some("CH"), Some("de")), Some("de"));
        assert_eq!(imdb_lang(Some("CH"), Some("en")), Some("de"));
        assert_eq!(imdb_lang(Some("CH"), None), Some("de"));
        assert_eq!(imdb_lang(Some("DE"), Some("en")), Some("de"));
        assert_eq!(imdb_lang(Some("US"), Some("en")), Some("en"));
        assert_eq!(imdb_lang(Some("XWW"), None), Some("en"));
        assert_eq!(imdb_lang(Some("JP"), Some("ja")), Some("ja"));
        assert_eq!(imdb_lang(Some("US"), Some("es")), Some("es"));
        assert_eq!(imdb_lang(Some("FR"), Some("fr")), Some("fr"));
        assert_eq!(imdb_lang(Some("FR"), None), Some("fr"));
        assert_eq!(imdb_lang(Some("BR"), None), Some("pt"));
        assert_eq!(imdb_lang(Some("TW"), Some("cmn")), Some("zh"));
        assert_eq!(imdb_lang(Some("NO"), Some("nb")), Some("no"));
        assert_eq!(imdb_lang(Some("IN"), None), None, "India's titles come in many languages");
        assert_eq!(imdb_lang(Some("IN"), Some("hi")), Some("hi"));
        assert_eq!(imdb_lang(Some("XX"), Some("qbn")), None);
        assert_eq!(imdb_lang(None, None), None);
    }

    #[test]
    fn regions_rank_within_their_language() {
        let r = |code, region| region_rank(code, Some(region));
        assert!(r("de", "DE") < r("de", "AT") && r("de", "AT") < r("de", "CH"), "German stays as it was");
        assert!(r("es", "ES") < r("es", "MX"));
        assert!(r("fr", "FR") < r("fr", "CA"), "another language's region says nothing here");
        assert_eq!(r("xx", "FR"), u16::MAX);
        assert_eq!(region_rank("fr", None), u16::MAX);
        let codes = ["fr", "de"];
        assert!(alias_rank(&codes, "fr", None) < alias_rank(&codes, "de", Some("DE")), "the language comes first");
        assert!(alias_rank(&codes, "de", Some("AT")) < alias_rank(&codes, "und", Some("DE")));
    }

    #[test]
    fn arr_titles_need_a_script_or_no_better_source() {
        let arr = |t| Judged { title: t, source: "arr", role: "alternative", lang: "und" };
        let langs = Langs::of(&["de", "en"]);
        assert!(wanted(langs, &arr("La Parade"), false));
        assert!(!wanted(langs, &arr("La Parade"), true));
        assert!(!wanted(langs, &arr("ドリーム"), false));
        assert!(wanted(Langs::of(&["ja"]), &arr("ドリーム"), true));
        assert!(!wanted(Langs::of(&["ja"]), &arr("La Parade"), false), "no Latin language was asked for");
        assert!(!wanted(Langs::of(&["zh"]), &arr("ドリーム"), false), "kana is Japanese");
        assert!(wanted(Langs::of(&["zh"]), &arr("千与千寻"), true));
        assert!(wanted(Langs::of(&["ja"]), &arr("千与千寻"), true));
        assert!(!wanted(Langs::ALL, &arr("Космос ბოლო"), false));
        assert!(wanted(Langs::of(&["ru"]), &arr("Космос"), true));
        assert!(!wanted(langs, &arr("Космос"), false));
        let imdb = Judged { title: "Der Pate", source: "imdb", role: "official", lang: "de" };
        assert!(wanted(langs, &imdb, true));
        assert!(!wanted(Langs::of(&["en"]), &imdb, true));
        let fr = Judged { title: "Le Parrain", source: "imdb", role: "official", lang: "fr" };
        assert!(wanted(Langs::of(&["fr"]), &fr, true) && !wanted(langs, &fr, true));
    }
}
