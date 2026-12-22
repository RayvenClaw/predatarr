//! Language normalization and subtitle filename parsing (SPEC §3.2).
//!
//! Canonical form is the ISO 639-2/T (= 639-3 for these) lowercase code.
//! Inputs may be 639-1, 639-2/B, 639-2/T, *arr language names or BCP-47 tags.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A known language in canonical three-letter form.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lang([u8; 3]);

/// What a raw language tag means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Norm {
    Lang(Lang),
    /// `und`, `unk`, `mul`, `mis`, empty, *arr `Unknown`, or anything unmapped.
    Undetermined,
    /// `zxx` (no linguistic content): ignored entirely.
    NoLinguisticContent,
}

/// (639-1, 639-2/T, English name). The ISO 639-1 set plus a few 639-2-only codes.
const TABLE: &[(&str, &str, &str)] = &[
    ("aa", "aar", "Afar"),
    ("ab", "abk", "Abkhazian"),
    ("ae", "ave", "Avestan"),
    ("af", "afr", "Afrikaans"),
    ("ak", "aka", "Akan"),
    ("am", "amh", "Amharic"),
    ("an", "arg", "Aragonese"),
    ("ar", "ara", "Arabic"),
    ("as", "asm", "Assamese"),
    ("av", "ava", "Avaric"),
    ("ay", "aym", "Aymara"),
    ("az", "aze", "Azerbaijani"),
    ("ba", "bak", "Bashkir"),
    ("be", "bel", "Belarusian"),
    ("bg", "bul", "Bulgarian"),
    ("bi", "bis", "Bislama"),
    ("bm", "bam", "Bambara"),
    ("bn", "ben", "Bengali"),
    ("bo", "bod", "Tibetan"),
    ("br", "bre", "Breton"),
    ("bs", "bos", "Bosnian"),
    ("ca", "cat", "Catalan"),
    ("ce", "che", "Chechen"),
    ("ch", "cha", "Chamorro"),
    ("co", "cos", "Corsican"),
    ("cr", "cre", "Cree"),
    ("cs", "ces", "Czech"),
    ("cu", "chu", "Church Slavic"),
    ("cv", "chv", "Chuvash"),
    ("cy", "cym", "Welsh"),
    ("da", "dan", "Danish"),
    ("de", "deu", "German"),
    ("dv", "div", "Divehi"),
    ("dz", "dzo", "Dzongkha"),
    ("ee", "ewe", "Ewe"),
    ("el", "ell", "Greek"),
    ("en", "eng", "English"),
    ("eo", "epo", "Esperanto"),
    ("es", "spa", "Spanish"),
    ("et", "est", "Estonian"),
    ("eu", "eus", "Basque"),
    ("fa", "fas", "Persian"),
    ("ff", "ful", "Fulah"),
    ("fi", "fin", "Finnish"),
    ("fj", "fij", "Fijian"),
    ("fo", "fao", "Faroese"),
    ("fr", "fra", "French"),
    ("fy", "fry", "Western Frisian"),
    ("ga", "gle", "Irish"),
    ("gd", "gla", "Scottish Gaelic"),
    ("gl", "glg", "Galician"),
    ("gn", "grn", "Guarani"),
    ("gu", "guj", "Gujarati"),
    ("gv", "glv", "Manx"),
    ("ha", "hau", "Hausa"),
    ("he", "heb", "Hebrew"),
    ("hi", "hin", "Hindi"),
    ("ho", "hmo", "Hiri Motu"),
    ("hr", "hrv", "Croatian"),
    ("ht", "hat", "Haitian"),
    ("hu", "hun", "Hungarian"),
    ("hy", "hye", "Armenian"),
    ("hz", "her", "Herero"),
    ("ia", "ina", "Interlingua"),
    ("id", "ind", "Indonesian"),
    ("ie", "ile", "Interlingue"),
    ("ig", "ibo", "Igbo"),
    ("ii", "iii", "Sichuan Yi"),
    ("ik", "ipk", "Inupiaq"),
    ("io", "ido", "Ido"),
    ("is", "isl", "Icelandic"),
    ("it", "ita", "Italian"),
    ("iu", "iku", "Inuktitut"),
    ("ja", "jpn", "Japanese"),
    ("jv", "jav", "Javanese"),
    ("ka", "kat", "Georgian"),
    ("kg", "kon", "Kongo"),
    ("ki", "kik", "Kikuyu"),
    ("kj", "kua", "Kuanyama"),
    ("kk", "kaz", "Kazakh"),
    ("kl", "kal", "Kalaallisut"),
    ("km", "khm", "Khmer"),
    ("kn", "kan", "Kannada"),
    ("ko", "kor", "Korean"),
    ("kr", "kau", "Kanuri"),
    ("ks", "kas", "Kashmiri"),
    ("ku", "kur", "Kurdish"),
    ("kv", "kom", "Komi"),
    ("kw", "cor", "Cornish"),
    ("ky", "kir", "Kyrgyz"),
    ("la", "lat", "Latin"),
    ("lb", "ltz", "Luxembourgish"),
    ("lg", "lug", "Ganda"),
    ("li", "lim", "Limburgish"),
    ("ln", "lin", "Lingala"),
    ("lo", "lao", "Lao"),
    ("lt", "lit", "Lithuanian"),
    ("lu", "lub", "Luba-Katanga"),
    ("lv", "lav", "Latvian"),
    ("mg", "mlg", "Malagasy"),
    ("mh", "mah", "Marshallese"),
    ("mi", "mri", "Maori"),
    ("mk", "mkd", "Macedonian"),
    ("ml", "mal", "Malayalam"),
    ("mn", "mon", "Mongolian"),
    ("mr", "mar", "Marathi"),
    ("ms", "msa", "Malay"),
    ("mt", "mlt", "Maltese"),
    ("my", "mya", "Burmese"),
    ("na", "nau", "Nauru"),
    ("nd", "nde", "North Ndebele"),
    ("ne", "nep", "Nepali"),
    ("ng", "ndo", "Ndonga"),
    ("nl", "nld", "Dutch"),
    ("no", "nor", "Norwegian"),
    ("nr", "nbl", "South Ndebele"),
    ("nv", "nav", "Navajo"),
    ("ny", "nya", "Chichewa"),
    ("oc", "oci", "Occitan"),
    ("oj", "oji", "Ojibwa"),
    ("om", "orm", "Oromo"),
    ("or", "ori", "Oriya"),
    ("os", "oss", "Ossetian"),
    ("pa", "pan", "Punjabi"),
    ("pi", "pli", "Pali"),
    ("pl", "pol", "Polish"),
    ("ps", "pus", "Pashto"),
    ("pt", "por", "Portuguese"),
    ("qu", "que", "Quechua"),
    ("rm", "roh", "Romansh"),
    ("rn", "run", "Rundi"),
    ("ro", "ron", "Romanian"),
    ("ru", "rus", "Russian"),
    ("rw", "kin", "Kinyarwanda"),
    ("sa", "san", "Sanskrit"),
    ("sc", "srd", "Sardinian"),
    ("sd", "snd", "Sindhi"),
    ("se", "sme", "Northern Sami"),
    ("sg", "sag", "Sango"),
    ("si", "sin", "Sinhala"),
    ("sk", "slk", "Slovak"),
    ("sl", "slv", "Slovenian"),
    ("sm", "smo", "Samoan"),
    ("sn", "sna", "Shona"),
    ("so", "som", "Somali"),
    ("sq", "sqi", "Albanian"),
    ("sr", "srp", "Serbian"),
    ("ss", "ssw", "Swati"),
    ("st", "sot", "Southern Sotho"),
    ("su", "sun", "Sundanese"),
    ("sv", "swe", "Swedish"),
    ("sw", "swa", "Swahili"),
    ("ta", "tam", "Tamil"),
    ("te", "tel", "Telugu"),
    ("tg", "tgk", "Tajik"),
    ("th", "tha", "Thai"),
    ("ti", "tir", "Tigrinya"),
    ("tk", "tuk", "Turkmen"),
    ("tl", "tgl", "Tagalog"),
    ("tn", "tsn", "Tswana"),
    ("to", "ton", "Tonga"),
    ("tr", "tur", "Turkish"),
    ("ts", "tso", "Tsonga"),
    ("tt", "tat", "Tatar"),
    ("tw", "twi", "Twi"),
    ("ty", "tah", "Tahitian"),
    ("ug", "uig", "Uyghur"),
    ("uk", "ukr", "Ukrainian"),
    ("ur", "urd", "Urdu"),
    ("uz", "uzb", "Uzbek"),
    ("ve", "ven", "Venda"),
    ("vi", "vie", "Vietnamese"),
    ("vo", "vol", "Volapük"),
    ("wa", "wln", "Walloon"),
    ("wo", "wol", "Wolof"),
    ("xh", "xho", "Xhosa"),
    ("yi", "yid", "Yiddish"),
    ("yo", "yor", "Yoruba"),
    ("za", "zha", "Zhuang"),
    ("zh", "zho", "Chinese"),
    ("zu", "zul", "Zulu"),
    ("", "fil", "Filipino"),
];

/// The 20 codes where 639-2/B differs from 639-2/T.
const B_TO_T: &[(&str, &str)] = &[
    ("alb", "sqi"),
    ("arm", "hye"),
    ("baq", "eus"),
    ("bur", "mya"),
    ("chi", "zho"),
    ("cze", "ces"),
    ("dut", "nld"),
    ("fre", "fra"),
    ("geo", "kat"),
    ("ger", "deu"),
    ("gre", "ell"),
    ("ice", "isl"),
    ("mac", "mkd"),
    ("mao", "mri"),
    ("may", "msa"),
    ("per", "fas"),
    ("rum", "ron"),
    ("slo", "slk"),
    ("tib", "bod"),
    ("wel", "cym"),
];

/// Codes folded into their macrolanguage, because ffprobe/mkvmerge tag either
/// and users mean the same thing: Bokmål/Nynorsk → Norwegian, Mandarin → Chinese.
const FOLD: &[(&str, &str)] = &[("nob", "nor"), ("nb", "nor"), ("nno", "nor"), ("nn", "nor"), ("cmn", "zho")];

/// *arr language names that aren't plain English names from `TABLE`.
const ARR_NAMES: &[(&str, &str)] =
    &[("flemish", "nld"), ("brazilian", "por"), ("latino", "spa"), ("norwegian bokmal", "nor"), ("farsi", "fas")];

const UNDETERMINED: &[&str] = &["und", "unk", "mul", "mis", "unknown", "any", "original", "none"];

struct Index {
    by_code: HashMap<&'static str, Lang>,
    by_name: HashMap<String, Lang>,
    names: HashMap<Lang, &'static str>,
}

fn lang_of(code: &str) -> Lang {
    let b = code.as_bytes();
    Lang([b[0], b[1], b[2]])
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let mut by_code = HashMap::new();
    let mut by_name = HashMap::new();
    let mut names = HashMap::new();
    for &(one, three, name) in TABLE {
        let lang = lang_of(three);
        if !one.is_empty() {
            by_code.insert(one, lang);
        }
        by_code.insert(three, lang);
        by_name.insert(name.to_lowercase(), lang);
        names.insert(lang, name);
    }
    for &(b, t) in B_TO_T {
        by_code.insert(b, lang_of(t));
    }
    for &(from, to) in FOLD {
        by_code.insert(from, lang_of(to));
    }
    for &(name, code) in ARR_NAMES {
        by_name.insert(name.to_owned(), lang_of(code));
    }
    Index { by_code, by_name, names }
});

impl Lang {
    pub fn as_str(&self) -> &str {
        // Only built from ASCII table entries.
        std::str::from_utf8(&self.0).unwrap_or("und")
    }

    /// English display name.
    pub fn name(&self) -> &'static str {
        INDEX.names.get(self).copied().unwrap_or("Unknown")
    }

    /// Parse any accepted form into a known language.
    pub fn parse(raw: &str) -> Option<Lang> {
        match normalize(raw) {
            Norm::Lang(l) => Some(l),
            _ => None,
        }
    }

    /// Every known language, sorted by name (for the GUI language picker).
    pub fn all() -> Vec<Lang> {
        let mut all: Vec<Lang> = TABLE.iter().map(|&(_, three, _)| lang_of(three)).collect();
        all.sort_by_key(|l| l.name());
        all
    }
}

impl fmt::Debug for Lang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for Lang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Lang {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Lang {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Lang::parse(&raw).ok_or_else(|| serde::de::Error::custom("unknown language"))
    }
}

/// Normalize one raw language value (SPEC §3.2).
pub fn normalize(raw: &str) -> Norm {
    let raw = raw.trim();
    if raw.len() > 64 {
        return Norm::Undetermined;
    }
    let lower = raw.to_ascii_lowercase();
    if lower == "zxx" {
        return Norm::NoLinguisticContent;
    }
    if lower.is_empty() || UNDETERMINED.contains(&lower.as_str()) {
        return Norm::Undetermined;
    }
    // BCP-47: keep the primary subtag (`de-AT` → `de`, `pt_BR` → `pt`).
    let primary = lower.split(['-', '_']).next().unwrap_or("");
    if (2..=3).contains(&primary.len()) && primary.bytes().all(|b| b.is_ascii_lowercase()) {
        if primary == "zxx" {
            return Norm::NoLinguisticContent;
        }
        return INDEX.by_code.get(primary).map_or(Norm::Undetermined, |&l| Norm::Lang(l));
    }
    // *arr / English names, e.g. "German", "Portuguese (Brazil)", "Spanish (Latino)".
    if let Some(&l) = INDEX.by_name.get(&lower) {
        return Norm::Lang(l);
    }
    if let Some((base, _)) = lower.split_once(" (")
        && let Some(&l) = INDEX.by_name.get(base.trim())
    {
        return Norm::Lang(l);
    }
    Norm::Undetermined
}

/// One raw value plus its meaning, as stored for the UI ("raw tag → normalized").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Track {
    pub raw: String,
    /// `None` = undetermined.
    #[schema(value_type = Option<String>)]
    pub lang: Option<Lang>,
    /// The file does not say: a person set `lang` for the title's untagged audio (SPEC §4.4.1).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub declared: bool,
}

/// Split a `/`-joined mediaInfo language string (`ger/eng`) into tracks.
/// Empty tags and `zxx` are dropped; at most 64 tracks are kept.
pub fn parse_track_list(joined: &str) -> Vec<Track> {
    joined
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|raw| match normalize(raw) {
            Norm::NoLinguisticContent => None,
            Norm::Lang(l) => Some(Track { raw: truncate(raw), lang: Some(l), declared: false }),
            Norm::Undetermined => Some(Track { raw: truncate(raw), lang: None, declared: false }),
        })
        .take(64)
        .collect()
}

fn truncate(s: &str) -> String {
    s.chars().take(32).collect()
}

pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "sub", "idx", "sup", "vtt"];

/// An external subtitle file's language and flags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ExternalSub {
    pub path: String,
    #[schema(value_type = Option<String>)]
    pub lang: Option<Lang>,
    pub forced: bool,
    pub sdh: bool,
}

/// Parse `<video-stem>.<seg>[.<seg>…].<ext>` (SPEC §3.2). `video_stem` is the
/// video file's name without extension, when known; without it only the last
/// three segments are considered, so title words ("The.It.Movie") aren't
/// mistaken for languages. Returns `None` for non-subtitle extensions.
pub fn parse_subtitle_filename(relative_path: &str, video_stem: Option<&str>, tags: &[String]) -> Option<ExternalSub> {
    let file = relative_path.rsplit(['/', '\\']).next().unwrap_or(relative_path);
    let (stem, ext) = file.rsplit_once('.')?;
    if !SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
        return None;
    }
    let segments: Vec<&str> = match video_stem.and_then(|v| stem.strip_prefix(v)) {
        Some(rest) => rest.split('.').filter(|s| !s.is_empty()).collect(),
        None => {
            let all: Vec<&str> = stem.split('.').collect();
            all[1.min(all.len())..].iter().rev().take(3).rev().copied().collect()
        }
    };

    let as_lang = |s: &str| match normalize(s) {
        Norm::Lang(l) => Some(l),
        _ => None,
    };
    // A flag word that is also a code (`hi`) is a language only if nothing else is.
    let lang_idx = segments
        .iter()
        .position(|s| !is_flag(s) && as_lang(s).is_some())
        .or_else(|| segments.iter().position(|s| as_lang(s).is_some()));
    let lang = lang_idx.and_then(|i| as_lang(segments[i]));
    let mut flags: Vec<String> = tags.iter().map(|t| t.to_ascii_lowercase()).collect();
    flags
        .extend(segments.iter().enumerate().filter(|&(i, _)| Some(i) != lang_idx).map(|(_, s)| s.to_ascii_lowercase()));
    let forced = flags.iter().any(|f| f == "forced" || f == "foreign");
    let sdh = flags.iter().any(|f| matches!(f.as_str(), "sdh" | "cc" | "hi" | "hoh"));
    Some(ExternalSub { path: truncate_path(relative_path), lang, forced, sdh })
}

/// Flag words that also happen to be language codes (`hi` = Hindi).
fn is_flag(seg: &str) -> bool {
    matches!(seg.to_ascii_lowercase().as_str(), "hi" | "cc" | "sdh" | "forced")
}

fn truncate_path(s: &str) -> String {
    s.chars().take(512).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(raw: &str) -> Option<String> {
        Lang::parse(raw).map(|l| l.to_string())
    }

    #[test]
    fn accepted_forms() {
        for raw in ["de", "DE", "ger", "deu", "German", "german", "de-AT", "de_DE", " ger "] {
            assert_eq!(code(raw).as_deref(), Some("deu"), "{raw}");
        }
        assert_eq!(code("Portuguese (Brazil)").as_deref(), Some("por"));
        assert_eq!(code("pt-BR").as_deref(), Some("por"));
        assert_eq!(code("Spanish (Latino)").as_deref(), Some("spa"));
        assert_eq!(code("Flemish").as_deref(), Some("nld"));
        assert_eq!(code("nob").as_deref(), Some("nor"));
        assert_eq!(code("fil").as_deref(), Some("fil"));
    }

    #[test]
    fn all_twenty_b_aliases() {
        assert_eq!(B_TO_T.len(), 20);
        for &(b, t) in B_TO_T {
            assert_eq!(code(b).as_deref(), Some(t), "{b}");
            assert_eq!(code(t).as_deref(), Some(t), "{t} must itself be a known code");
        }
    }

    #[test]
    fn table_is_consistent() {
        let mut seen = std::collections::HashSet::new();
        for &(one, three, name) in TABLE {
            assert!(one.is_empty() || one.len() == 2, "{one}");
            assert_eq!(three.len(), 3, "{three}");
            assert!(seen.insert(three), "duplicate {three}");
            assert_eq!(Lang::parse(three).unwrap().name(), name);
        }
        assert!(TABLE.len() >= 180);
    }

    #[test]
    fn undetermined_and_ignored() {
        for raw in ["und", "UNK", "mul", "mis", "", "Unknown", "xx", "qaa", "garbage", "Any"] {
            assert_eq!(normalize(raw), Norm::Undetermined, "{raw}");
        }
        assert_eq!(normalize("zxx"), Norm::NoLinguisticContent);
        assert_eq!(normalize(&"x".repeat(100)), Norm::Undetermined);
    }

    #[test]
    fn track_lists() {
        let tracks = parse_track_list("ger/eng//und/zxx/ fre ");
        let langs: Vec<_> = tracks.iter().map(|t| t.lang.map(|l| l.to_string())).collect();
        assert_eq!(langs, [Some("deu".into()), Some("eng".into()), None, Some("fra".into())]);
        assert_eq!(tracks[0].raw, "ger");
        assert!(parse_track_list("").is_empty());
        assert_eq!(parse_track_list(&"eng/".repeat(100)).len(), 64);
    }

    #[test]
    fn subtitle_filenames() {
        let s = parse_subtitle_filename("Movie (2020)/Movie (2020).de.forced.srt", Some("Movie (2020)"), &[]).unwrap();
        assert_eq!((s.lang.map(|l| l.to_string()), s.forced, s.sdh), (Some("deu".into()), true, false));

        let s = parse_subtitle_filename("Movie.de.srt", None, &[]).unwrap();
        assert_eq!((s.lang.map(|l| l.to_string()), s.forced), (Some("deu".into()), false));

        let s = parse_subtitle_filename("Show/S01/Show - S01E01.en.sdh.ass", Some("Show - S01E01"), &[]).unwrap();
        assert_eq!((s.lang.map(|l| l.to_string()), s.sdh), (Some("eng".into()), true));

        // Tags from the *arr merge in.
        let s = parse_subtitle_filename("M.eng.srt", Some("M"), &["forced".into()]).unwrap();
        assert!(s.forced);

        // `hi` is a flag here, not Hindi.
        let s = parse_subtitle_filename("M.en.hi.srt", Some("M"), &[]).unwrap();
        assert_eq!((s.lang.map(|l| l.to_string()), s.sdh), (Some("eng".into()), true));

        // Alone, `hi` is Hindi.
        let s = parse_subtitle_filename("M.hi.srt", Some("M"), &[]).unwrap();
        assert_eq!((s.lang.map(|l| l.to_string()), s.sdh), (Some("hin".into()), false));

        // No language segment.
        assert_eq!(parse_subtitle_filename("M.srt", Some("M"), &[]).unwrap().lang, None);
        // Title words are not languages when the stem is unknown and far from the end.
        let s = parse_subtitle_filename("The.It.Crowd.Special.Edition.Final.srt", None, &[]).unwrap();
        assert_eq!(s.lang, None);
        assert!(parse_subtitle_filename("Movie.nfo", None, &[]).is_none());
        assert!(parse_subtitle_filename("noext", None, &[]).is_none());
    }

    #[test]
    fn serde_round_trip() {
        let l: Lang = serde_json::from_str("\"ger\"").unwrap();
        assert_eq!(serde_json::to_string(&l).unwrap(), "\"deu\"");
        assert!(serde_json::from_str::<Lang>("\"klingon\"").is_err());
    }
}
