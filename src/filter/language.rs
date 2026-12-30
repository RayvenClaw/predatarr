//! Release languages the *arr's way (docs/specs/release-filter.md §6.5). The filter needs the
//! languages the *arr will decide on, not the true ones, so this ports what decides them: Sonarr
//! 4.0 and Radarr 6.4 `LanguageParser.ParseLanguages`, the indexer's `language` attributes, and
//! `AggregateLanguages` (the library item's original language as the fallback, `Original`, and
//! language words that belong to the name). Every answer is sure or `None`: the parse runs on each
//! plausible reading of the title, and only an answer they all agree on counts.
//!
//! The patterns and language lists are those of Sonarr and Radarr, Copyright 2010-2025 their contributors,
//! GPL-3.0 (THIRD-PARTY.md).

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{Version, title};
use crate::arr::MainKind;

/// A language by the *arr's name for it ("German", "Portuguese (Brazil)").
pub type Lang = &'static str;
pub const UNKNOWN: Lang = "Unknown";
pub const ORIGINAL: Lang = "Original";
pub const ANY: Lang = "Any";

/// Sonarr 4.0's `Language` ids (src/NzbDrone.Core/Languages/Language.cs).
const SONARR: &[(i64, Lang)] = &[
    (0, UNKNOWN),
    (1, "English"),
    (2, "French"),
    (3, "Spanish"),
    (4, "German"),
    (5, "Italian"),
    (6, "Danish"),
    (7, "Dutch"),
    (8, "Japanese"),
    (9, "Icelandic"),
    (10, "Chinese"),
    (11, "Russian"),
    (12, "Polish"),
    (13, "Vietnamese"),
    (14, "Swedish"),
    (15, "Norwegian"),
    (16, "Finnish"),
    (17, "Turkish"),
    (18, "Portuguese"),
    (19, "Flemish"),
    (20, "Greek"),
    (21, "Korean"),
    (22, "Hungarian"),
    (23, "Hebrew"),
    (24, "Lithuanian"),
    (25, "Czech"),
    (26, "Arabic"),
    (27, "Hindi"),
    (28, "Bulgarian"),
    (29, "Malayalam"),
    (30, "Ukrainian"),
    (31, "Slovak"),
    (32, "Thai"),
    (33, "Portuguese (Brazil)"),
    (34, "Spanish (Latino)"),
    (35, "Romanian"),
    (36, "Latvian"),
    (37, "Persian"),
    (38, "Catalan"),
    (39, "Croatian"),
    (40, "Serbian"),
    (41, "Bosnian"),
    (42, "Estonian"),
    (43, "Tamil"),
    (44, "Indonesian"),
    (45, "Macedonian"),
    (46, "Slovenian"),
    (-2, ORIGINAL),
];

/// Radarr 7.0's `Language` ids (6.4's, and Irish).
const RADARR: &[(i64, Lang)] = &[
    (0, UNKNOWN),
    (1, "English"),
    (2, "French"),
    (3, "Spanish"),
    (4, "German"),
    (5, "Italian"),
    (6, "Danish"),
    (7, "Dutch"),
    (8, "Japanese"),
    (9, "Icelandic"),
    (10, "Chinese"),
    (11, "Russian"),
    (12, "Polish"),
    (13, "Vietnamese"),
    (14, "Swedish"),
    (15, "Norwegian"),
    (16, "Finnish"),
    (17, "Turkish"),
    (18, "Portuguese"),
    (19, "Flemish"),
    (20, "Greek"),
    (21, "Korean"),
    (22, "Hungarian"),
    (23, "Hebrew"),
    (24, "Lithuanian"),
    (25, "Czech"),
    (26, "Hindi"),
    (27, "Romanian"),
    (28, "Thai"),
    (29, "Bulgarian"),
    (30, "Portuguese (Brazil)"),
    (31, "Arabic"),
    (32, "Ukrainian"),
    (33, "Persian"),
    (34, "Bengali"),
    (35, "Slovak"),
    (36, "Latvian"),
    (37, "Spanish (Latino)"),
    (38, "Catalan"),
    (39, "Croatian"),
    (40, "Serbian"),
    (41, "Bosnian"),
    (42, "Estonian"),
    (43, "Tamil"),
    (44, "Indonesian"),
    (45, "Telugu"),
    (46, "Macedonian"),
    (47, "Slovenian"),
    (48, "Malayalam"),
    (49, "Kannada"),
    (50, "Albanian"),
    (51, "Afrikaans"),
    (52, "Marathi"),
    (53, "Tagalog"),
    (54, "Urdu"),
    (55, "Romansh"),
    (56, "Mongolian"),
    (57, "Georgian"),
    (58, "Irish"),
    (-1, ANY),
    (-2, ORIGINAL),
];

fn table(kind: MainKind) -> &'static [(i64, Lang)] {
    match kind {
        MainKind::Sonarr => SONARR,
        MainKind::Radarr => RADARR,
    }
}

/// The language behind a `LanguageSpecification` value or a `Language` id.
pub fn by_id(kind: MainKind, id: i64) -> Option<Lang> {
    table(kind).iter().find(|(i, _)| *i == id).map(|(_, l)| *l)
}

/// The *arr's language of that name (any case), pseudo-languages excluded: the library's original
/// language as the *arr reported it.
pub fn by_name(kind: MainKind, name: &str) -> Option<Lang> {
    table(kind).iter().map(|(_, l)| *l).find(|l| ![UNKNOWN, ORIGINAL, ANY].contains(l) && l.eq_ignore_ascii_case(name))
}

/// `IsoLanguages.FindByName`: what a feed's `language` value maps to. Radarr's ISO table has no
/// Flemish; everything else of the real languages is in both.
fn iso_by_name(kind: MainKind, name: &str) -> Option<Lang> {
    by_name(kind, name).filter(|l| !(kind == MainKind::Radarr && *l == "Flemish"))
}

/// The *arr's name of a language by its code, if it takes that name from a feed. A language with variants
/// (Portuguese, Spanish) is the plain one, which comes first in the tables.
pub fn by_code(kind: MainKind, code: crate::lang::Lang) -> Option<Lang> {
    let of = |name: Lang| crate::lang::Lang::parse(name) == Some(code);
    iso_by_name(kind, table(kind).iter().map(|(_, l)| *l).find(|l| of(l))?)
}

struct Parser {
    /// `(needles, language)` for the plain `lowerTitle.Contains(..)` checks, in source order;
    /// `a|b` is one check for either word.
    words: &'static [(&'static str, Lang)],
    words_after_regex: &'static [(&'static str, Lang)],
    case_sensitive: Regex,
    /// Sonarr reads only the first case-sensitive match, Radarr every one.
    case_sensitive_all: bool,
    /// What the case-sensitive regex can match at all: it has lookarounds (fancy-regex's slow
    /// engine), so it runs only when one of these is in the title.
    case_tokens: &'static [&'static str],
    insensitive: Regex,
    /// Group names of both regexes with their language.
    groups: &'static [(&'static str, Lang)],
}

const SONARR_WORDS: &[(&str, Lang)] = &[
    ("spanish", "Spanish"),
    ("danish", "Danish"),
    ("dutch", "Dutch"),
    ("japanese", "Japanese"),
    ("icelandic", "Icelandic"),
    ("mandarin|cantonese|chinese", "Chinese"),
    ("korean", "Korean"),
    ("russian", "Russian"),
    ("polish", "Polish"),
    ("vietnamese", "Vietnamese"),
    ("swedish", "Swedish"),
    ("norwegian", "Norwegian"),
    ("finnish", "Finnish"),
    ("turkish", "Turkish"),
    ("portuguese", "Portuguese"),
    ("hungarian", "Hungarian"),
    ("hebrew", "Hebrew"),
    ("arabic", "Arabic"),
    ("hindi", "Hindi"),
    ("malayalam", "Malayalam"),
    ("ukrainian", "Ukrainian"),
    ("bulgarian", "Bulgarian"),
    ("slovak", "Slovak"),
    ("brazilian|dublado", "Portuguese (Brazil)"),
    ("latino", "Spanish (Latino)"),
    ("latvian", "Latvian"),
];

const RADARR_WORDS: &[(&str, Lang)] = &[
    ("english", "English"),
    ("spanish", "Spanish"),
    ("danish", "Danish"),
    ("dutch", "Dutch"),
    ("japanese", "Japanese"),
    ("icelandic", "Icelandic"),
    ("mandarin|cantonese|chinese", "Chinese"),
    ("korean", "Korean"),
    ("russian", "Russian"),
    ("romanian", "Romanian"),
    ("hindi", "Hindi"),
    ("arabic", "Arabic"),
    ("thai", "Thai"),
    ("bulgarian", "Bulgarian"),
    ("polish", "Polish"),
    ("vietnamese", "Vietnamese"),
    ("swedish", "Swedish"),
    ("norwegian", "Norwegian"),
    ("finnish", "Finnish"),
    ("turkish", "Turkish"),
    ("portuguese", "Portuguese"),
    ("brazilian", "Portuguese (Brazil)"),
    ("hungarian", "Hungarian"),
    ("hebrew", "Hebrew"),
    ("ukrainian", "Ukrainian"),
    ("persian", "Persian"),
    ("bengali", "Bengali"),
    ("slovak", "Slovak"),
    ("latvian", "Latvian"),
    ("latino", "Spanish (Latino)"),
    ("tamil", "Tamil"),
    ("telugu", "Telugu"),
    ("malayalam", "Malayalam"),
    ("kannada", "Kannada"),
    ("albanian", "Albanian"),
    ("afrikaans", "Afrikaans"),
    ("marathi", "Marathi"),
    ("tagalog", "Tagalog"),
];

const GROUPS: &[(&str, Lang)] = &[
    ("english", "English"),
    ("lithuanian", "Lithuanian"),
    ("czech", "Czech"),
    ("polish", "Polish"),
    ("bulgarian", "Bulgarian"),
    ("slovak", "Slovak"),
    ("spanish", "Spanish"),
    ("german", "German"),
    ("italian", "Italian"),
    ("flemish", "Flemish"),
    ("greek", "Greek"),
    ("french", "French"),
    ("russian", "Russian"),
    ("brazilian", "Portuguese (Brazil)"),
    ("hungarian", "Hungarian"),
    ("hebrew", "Hebrew"),
    ("chinese", "Chinese"),
    ("ukrainian", "Ukrainian"),
    ("thai", "Thai"),
    ("romanian", "Romanian"),
    ("catalan", "Catalan"),
    ("latvian", "Latvian"),
    ("turkish", "Turkish"),
    ("telugu", "Telugu"),
    ("vietnamese", "Vietnamese"),
    ("japanese", "Japanese"),
    ("korean", "Korean"),
    ("urdu", "Urdu"),
    ("romansh", "Romansh"),
    ("mongolian", "Mongolian"),
    ("georgian", "Georgian"),
    ("irish", "Irish"),
    ("original", ORIGINAL),
];

fn re(src: &str) -> Regex {
    Regex::new(src).expect("language pattern compiles")
}

// The patterns are the *arr's, with .NET's variable-length lookbehind `(?<!WEB[-_. ]?)` written as
// two fixed ones, and Radarr's IgnorePatternWhitespace layout removed (whitespace inside a class is
// literal there, and kept here).
static SONARR_PARSER: LazyLock<Parser> = LazyLock::new(|| Parser {
    words: SONARR_WORDS,
    words_after_regex: &[("english", "English")],
    case_sensitive: re(
        r"(?:(?i)(?<!SUB[\W|_|^]))(?:(?<lithuanian>\bLT\b)|(?<czech>\bCZ\b)|(?<polish>\bPL\b)|(?<bulgarian>\bBG\b)|(?<slovak>\bSK\b))(?:(?i)(?![\W|_|^]SUB))",
    ),
    case_sensitive_all: false,
    case_tokens: &["LT", "CZ", "PL", "BG", "SK"],
    insensitive: re(concat!(
        r"(?i)(?:\W|_)(?<english>\b(?:ing|eng)\b)|(?<italian>\b(?:ita|italian)\b)|(?<german>german\b|videomann|ger[. ]dub)|",
        r"(?<flemish>flemish)|(?<greek>greek)|(?<french>(?:\W|_)(?:FR|VF|VF2|VFF|VFI|VFQ|TRUEFRENCH|FRENCH)(?:\W|_))|",
        r"(?<russian>\b(?:rus|ru)\b)|(?<hungarian>\b(?:HUNDUB|HUN)\b)|(?<hebrew>\bHebDub\b)|",
        r"(?<polish>\b(?:PL\W?DUB|DUB\W?PL|LEK\W?PL|PL\W?LEK)\b)|(?<chinese>\[(?:CH[ST]|BIG5|GB)\]|简|繁|字幕)|",
        r"(?<bulgarian>\bbgaudio\b)|(?<spanish>\b(?:español|castellano|esp|spa)\b)|",
        r"(?<ukrainian>\b(?:\dx?)?(?:ukr))|(?<thai>\b(?:THAI)\b)|(?<romanian>\b(?:RoDubbed|ROMANIAN)\b)|",
        r"(?<catalan>[-,. ]cat[. ](?:DD|subs)|\b(?:catalan|catalán)\b)|(?<latvian>\b(?:lat|lav|lv)\b)|",
        r"(?<turkish>\b(?:tur)\b)|(?<original>\b(?:orig|original)\b)"
    )),
    groups: GROUPS,
});

static RADARR_PARSER: LazyLock<Parser> = LazyLock::new(|| Parser {
    words: RADARR_WORDS,
    words_after_regex: &[],
    case_sensitive: re(concat!(
        r"(?:(?i)(?<!SUB[\W|_|^]))(?:(?<english>\bEN\b)|(?<lithuanian>\bLT\b)|(?<czech>\bCZ\b)|(?<polish>\bPL\b)|",
        r"(?<bulgarian>\bBG\b)|(?<slovak>\bSK\b)|(?<german>\bDE\b)|(?<spanish>\b(?<!DTS[._ -])ES\b))(?:(?i)(?![\W|_|^]SUB))"
    )),
    case_sensitive_all: true,
    case_tokens: &["EN", "LT", "CZ", "PL", "BG", "SK", "DE", "ES"],
    insensitive: re(concat!(
        r"(?i)(?:\W|_|^)(?<english>\beng\b)|(?<italian>\b(?:ita|italian)\b)|(?<german>(?:swiss)?german\b|videomann|ger[. ]dub|\bger\b)|",
        r"(?<flemish>flemish)|(?<bulgarian>bgaudio)|(?<romanian>rodubbed)|(?<brazilian>\b(dublado|pt-BR)\b)|(?<greek>greek)|",
        r"(?<french>\b(?:FR|VO|VF|VFF|VFQ|VFI|VF2|TRUEFRENCH|FRENCH|FRE|FRA)\b)|(?<russian>\b(?:rus|ru)\b)|",
        r"(?<hungarian>\b(?:HUNDUB|HUN)\b)|(?<hebrew>\b(?:HebDub|HebDubbed)\b)|",
        r"(?<polish>\b(?:PL\W?DUB|DUB\W?PL|LEK\W?PL|PL\W?LEK)\b)|(?<chinese>\[(?:CH[ST]|BIG5|GB)\]|简|繁|字幕)|",
        r"(?<ukrainian>(?:(?:\dx)?UKR))|(?<spanish>\b(?:español|castellano)\b)|(?<catalan>\b(?:catalan?|catalán|català)\b)|",
        r"(?<latvian>\b(?:lat|lav|lv)\b)|(?<telugu>\btel\b)|(?<vietnamese>\bVIE\b)|(?<japanese>\bJAP\b)|(?<korean>\bKOR\b)|",
        r"(?<urdu>\burdu\b)|(?<romansh>\b(?:romansh|rumantsch|romansch)\b)|(?<mongolian>\b(?:mongolian|khalkha)\b)|",
        r"(?<georgian>\b(?:georgian|geo|ka|kat)\b)|(?<irish>\b(?:irish|gaeilge)\b)|(?<original>\b(?:orig|original)\b)"
    )),
    groups: GROUPS,
});

static SONARR_CLEAN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i).*?[_. ](S\d{2}(?:E\d{2,4})*[_. ].*)"));
static GERMAN_DL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?<!WEB[-_. ])(?<!WEB)\bDL\b"));
static GERMAN_ML: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bML\b"));
static MULTI: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[_. ]multi[_. ]"));

fn is_match(r: &Regex, s: &str) -> bool {
    // The patterns are the *arr's fixed ones: they cannot run into the backtracking limit on
    // titles of bounded length, and an error means "no match", as a timeout would.
    r.is_match(s).unwrap_or(false)
}

/// Whether a name holds a language word at all.
pub fn names_one(kind: MainKind, text: &str) -> bool {
    !parse(kind, text).contains(&UNKNOWN)
}

/// `LanguageParser.ParseLanguages`: the languages a text names, with `Unknown` when none.
pub fn parse(kind: MainKind, text: &str) -> Vec<Lang> {
    let p: &Parser = match kind {
        MainKind::Sonarr => &SONARR_PARSER,
        MainKind::Radarr => &RADARR_PARSER,
    };
    let mut title = text.to_owned();
    if kind == MainKind::Sonarr
        && let Ok(Some(c)) = SONARR_CLEAN.captures(&title)
        && let (Some(all), Some(keep)) = (c.get(0), c.get(1))
    {
        title = format!("{}{}{}", &title[..all.start()], keep.as_str(), &title[all.end()..]);
    }
    let lower = title.to_lowercase();
    let mut out: Vec<Lang> = Vec::new();
    for (needles, lang) in p.words {
        if needles.split('|').any(|n| lower.contains(n)) {
            out.push(lang);
        }
    }
    let mut from = if p.case_tokens.iter().any(|t| title.contains(t)) { 0 } else { title.len() + 1 };
    while from <= title.len() {
        let Ok(Some(c)) = p.case_sensitive.captures_from_pos(&title, from) else { break };
        for (g, lang) in p.groups {
            if c.name(g).is_some() {
                out.push(lang);
            }
        }
        let m = c.get(0).expect("whole match");
        if !p.case_sensitive_all {
            break;
        }
        from = if m.end() > m.start() { m.end() } else { next_char(&title, m.end()) };
    }
    let mut from = 0;
    while from <= title.len() {
        let Ok(Some(c)) = p.insensitive.captures_from_pos(&title, from) else { break };
        // Sonarr's `spa(?!\(Latino\))`, checked here so the regex needs no lookahead.
        let latino = c.name("spanish").is_some_and(|g| {
            g.as_str().eq_ignore_ascii_case("spa")
                && title.get(g.end()..g.end() + 8).is_some_and(|n| n.eq_ignore_ascii_case("(latino)"))
        });
        for (g, lang) in p.groups.iter().filter(|_| !latino) {
            if c.name(g).is_some() {
                out.push(lang);
            }
        }
        let m = c.get(0).expect("whole match");
        from = if m.end() > m.start() { m.end() } else { next_char(&title, m.end()) };
    }
    for (needle, lang) in p.words_after_regex {
        if lower.contains(needle) {
            out.push(lang);
        }
    }
    if out.is_empty() {
        out.push(UNKNOWN);
    }
    if out == ["German"] {
        if is_match(&GERMAN_DL, &title) {
            out.push(ORIGINAL);
        } else if is_match(&GERMAN_ML, &title) {
            out.push(ORIGINAL);
            out.push("English");
        }
    }
    let mut seen = Vec::with_capacity(out.len());
    out.retain(|l| {
        let new = !seen.contains(l);
        seen.push(*l);
        new
    });
    out
}

fn next_char(s: &str, at: usize) -> usize {
    s[at..].chars().next().map_or(s.len() + 1, |c| at + c.len_utf8())
}

/// `Parser.HasMultipleLanguages`: the title says MULTi, so the indexer's multi-language setting
/// applies.
pub fn has_multi(title: &str) -> bool {
    is_match(&MULTI, title)
}

/// The feed's `language` attributes as the *arr read them: Torznab one language per attribute,
/// Newznab a comma list; names the *arr does not know are skipped.
pub fn from_attrs<'a>(kind: MainKind, torrent: bool, values: impl Iterator<Item = &'a str>) -> Vec<Lang> {
    let mut out = Vec::new();
    for v in values {
        let parts: Vec<&str> =
            if torrent { vec![v] } else { v.split(',').map(str::trim).filter(|s| !s.is_empty()).collect() };
        for p in parts {
            if let Some(l) = iso_by_name(kind, p) {
                out.push(l);
            }
        }
    }
    out
}

/// What the aggregation needs of the library item the *arr will match the release to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaFacts {
    /// The movie's or series' title as the *arr has it.
    pub title: String,
    pub year: Option<i32>,
    /// `None`: the *arr's name was not one predatarr knows. `Some(UNKNOWN)` is a real answer.
    pub original: Option<Lang>,
}

/// The first versions whose `LanguageParser` is the one ported here; the ones before read fewer
/// languages, and some no `German.DL`.
const PORTED_RADARR: Version = [5, 27, 5, 10184];
const PORTED_SONARR: Version = [4, 0, 10, 2656];
/// Radarr reads `irish` since then.
const IRISH_RADARR: Version = [7, 0, 0, 10815];

/// Everything `AggregateLanguages` reads.
pub struct Inputs<'a> {
    pub kind: MainKind,
    /// `None` is read as a current one here: before it, hardly a language is read alike.
    pub version: Option<Version>,
    /// The title the *arr receives.
    pub title: &'a str,
    /// Languages from the feed's attributes (`from_attrs`).
    pub indexer: &'a [Lang],
    /// The item the *arr will match the release to, if predatarr knows it.
    pub media: Option<&'a MediaFacts>,
    /// Sonarr: the titles of the episodes the release is for, when all of them are known.
    pub episode_titles: Option<&'a [String]>,
    /// The indexer's multi-language setting in the *arr, if known.
    pub multi: Option<&'a [Lang]>,
}

/// Every text the *arr may have parsed the title's languages from. More than one when predatarr
/// cannot reproduce the *arr's exact cut; the answer then counts only if they all agree.
fn readings(i: &Inputs<'_>) -> Vec<String> {
    match i.kind {
        // Sonarr parses the `ReleaseTokens`, from the end of the last season/episode number on.
        MainKind::Sonarr => {
            let mut out = Vec::new();
            for t in title::sonarr_titles(i.title).unwrap_or_default() {
                let Some(end) = episode_end(&t) else { return Vec::new() };
                out.push(t[end..].to_owned());
                out.push(t.into_owned());
            }
            out
        }
        // Radarr parses its simple title, the group replaced by `RlsGrp` (C# `string.Replace`:
        // ordinal, every occurrence).
        MainKind::Radarr => {
            let Some((simple, groups)) = title::simple_title(i.title).zip(title::groups(i.title, i.kind)) else {
                // Wherever the movie's name ends, a title without a language word names none.
                let release = title::without_extension(i.title, i.kind).trim_matches(['-', '_']);
                let none = title::unreadable(release).is_none() && !names_one(i.kind, release);
                return if none { vec![release.to_owned()] } else { Vec::new() };
            };
            groups.iter().map(|g| if g.is_empty() { simple.clone() } else { simple.replace(g, "RlsGrp") }).collect()
        }
    }
}

static EPISODE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:\bS\d{1,4}(?:[-_. ]?E\d{1,4})+|\b\d{1,2}x\d{2,4}(?:[-_.]\d{1,2}x\d{2,4})*|\bS\d{1,4}\b|\s-\s\d{1,4}(?:v\d)?\b|[\s._]-[\s._]\d{2,4}(?:v\d)?(?:\b|(?=_)))",
    )
});

/// Where the last season/episode number of a Sonarr title ends, if there is one.
fn episode_end(title: &str) -> Option<usize> {
    let mut end = None;
    let mut from = 0;
    while let Ok(Some(m)) = EPISODE_MARK.find_from_pos(title, from) {
        end = Some(m.end());
        from = if m.end() > m.start() { m.end() } else { next_char(title, m.end()) };
        if from > title.len() {
            break;
        }
    }
    end
}

/// Does the release title itself name a language, read where the *arr reads it (Radarr's simple
/// title, Sonarr's tokens from the last episode number on)? Without one the *arr lists the item's
/// original language in its place. `None` when predatarr cannot tell.
pub fn title_names_language(kind: MainKind, title: &str) -> Option<bool> {
    let i = Inputs { kind, version: None, title, indexer: &[], media: None, episode_titles: None, multi: None };
    let named: Vec<bool> = readings(&i).iter().map(|t| parse(kind, t).iter().any(|l| *l != UNKNOWN)).collect();
    let first = *named.first()?;
    named.iter().all(|n| *n == first).then_some(first)
}

/// Why predatarr cannot be sure of a release's languages (for the filter's diagnostics).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unsure {
    /// A MULTi title from an indexer whose multi-language setting predatarr does not know.
    MultiSetting,
    /// The *arr is older than the language parser predatarr has.
    OldVersion,
    /// No text to parse: Sonarr found no episode number, Radarr no sure end of the movie's name.
    NoText,
    /// The texts the *arr may parse give different languages.
    Readings,
    /// Radarr: the movie's name names a language the title names too.
    MovieName,
    /// Sonarr: the title names a language and the episode titles are not known.
    EpisodeTitles,
    /// Sonarr: an episode title names a language the title names too.
    EpisodeTitle,
    /// The original language is needed and the release names no library item.
    NoItem,
    /// The original language is needed and predatarr does not know the item's.
    Original,
}

impl Unsure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MultiSetting => "multi_setting_unknown",
            Self::OldVersion => "old_version",
            Self::NoText => "no_text",
            Self::Readings => "readings_disagree",
            Self::MovieName => "movie_name_language",
            Self::EpisodeTitles => "episode_titles_unknown",
            Self::EpisodeTitle => "episode_title_language",
            Self::NoItem => "no_item",
            Self::Original => "original_unknown",
        }
    }
}

/// The languages the *arr will decide on for this release (`AggregateLanguages`), or `None` when
/// predatarr cannot be sure.
pub fn decide(i: &Inputs<'_>) -> Option<Vec<Lang>> {
    decide_why(i).ok()
}

/// [`decide`], saying why when it cannot.
pub fn decide_why(i: &Inputs<'_>) -> Result<Vec<Lang>, Unsure> {
    let original = || i.media.ok_or(Unsure::NoItem)?.original.ok_or(Unsure::Original);
    let media = i.media;
    // A MULTi title from an indexer with a multi-language setting: the indexer gives the release
    // those languages when the feed named none (`IndexerBase`, spec §13 P7), and the aggregation
    // adds them again.
    let multi: &[Lang] = if has_multi(i.title) { i.multi.ok_or(Unsure::MultiSetting)? } else { &[] };
    let feed: &[Lang] = if i.indexer.is_empty() { multi } else { i.indexer };
    let mut langs: Vec<Lang> = if !feed.is_empty() {
        feed.to_vec()
    } else {
        let older_than = |v: Version| i.version.is_some_and(|version| version < v);
        if older_than(if i.kind == MainKind::Radarr { PORTED_RADARR } else { PORTED_SONARR }) {
            return Err(Unsure::OldVersion);
        }
        let mut answers = readings(i).into_iter().map(|t| parse(i.kind, &t));
        let first = answers.next().ok_or(Unsure::NoText)?;
        if answers.any(|a| !same_set(&a, &first)) {
            return Err(Unsure::Readings);
        }
        if first.contains(&"Irish") && older_than(IRISH_RADARR) {
            return Err(Unsure::OldVersion);
        }
        let named = |l: &Lang| *l != UNKNOWN;
        if first.iter().any(named) {
            // Language words of the movie's name (Radarr) or of an episode title (Sonarr) are
            // dropped when that name is in the parsed text. Without a name that names one of the
            // languages nothing changes.
            match i.kind {
                // Radarr's text is the simple title, where the name already is `A.Movie`: the name
                // is in it only when repeated after the year (`NormalizeMovieTitle` + IndexOf).
                MainKind::Radarr => {
                    if let (Some(m), Some(simple)) = (media, title::simple_title(i.title)) {
                        let in_name = parse(i.kind, &m.title);
                        let shared = !in_name.contains(&UNKNOWN) && in_name.iter().any(|l| first.contains(l));
                        if shared && normalize_movie_title(&simple).contains(&normalize_movie_title(&m.title)) {
                            return Err(Unsure::MovieName);
                        }
                    }
                }
                MainKind::Sonarr => {
                    for n in i.episode_titles.ok_or(Unsure::EpisodeTitles)? {
                        let in_name = parse(i.kind, n);
                        if in_name.iter().any(|l| named(l) && first.contains(l)) {
                            return Err(Unsure::EpisodeTitle);
                        }
                    }
                }
            }
        }
        first
    };
    if !multi.is_empty() {
        if langs.is_empty() || langs == [UNKNOWN] {
            langs = multi.to_vec();
        } else {
            for l in multi {
                if !langs.contains(l) {
                    langs.push(l);
                }
            }
        }
    }
    if langs.is_empty() || langs == [UNKNOWN] {
        langs = vec![original()?];
    }
    if let Some(at) = langs.iter().position(|l| *l == ORIGINAL) {
        let original = original()?;
        langs.remove(at);
        langs.push(if langs.contains(&original) { UNKNOWN } else { original });
    }
    Ok(langs)
}

static SPECIAL_WORDS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(part|special|edition|christmas)\b\s?"));
static PUNCTUATION: LazyLock<Regex> = LazyLock::new(|| re(r"[^\w\s]"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s{2,}"));

/// Radarr's `Parser.NormalizeMovieTitle`.
fn normalize_movie_title(t: &str) -> String {
    let t = SPECIAL_WORDS.replace_all(t, "");
    let t = PUNCTUATION.replace_all(&t, " ");
    SPACES.replace_all(&t, " ").trim().to_lowercase()
}

fn same_set(a: &[Lang], b: &[Lang]) -> bool {
    a.len() == b.len() && a.iter().all(|l| b.contains(l))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_the_arr() {
        let s = |t| parse(MainKind::Sonarr, t);
        let r = |t| parse(MainKind::Radarr, t);
        assert_eq!(s("S01E01.German.DL.1080p.WEB.h264-GRP"), ["German", ORIGINAL]);
        assert_eq!(s(".German.ML.1080p"), ["German", ORIGINAL, "English"]);
        assert_eq!(s(".German.1080p.WEB-DL.x264"), ["German"], "WEB-DL is no dual-language tag");
        assert_eq!(s(".1080p.WEB.h264-GRP"), [UNKNOWN]);
        assert_eq!(s(".MULTi.VFF.1080p"), ["French"]);
        assert_eq!(s(".ITA.ENG.1080p"), ["Italian", "English"]);
        assert_eq!(s(".PL.CZ.1080p"), ["Polish"], "Sonarr reads the first case-sensitive match only");
        assert_eq!(r("A.Movie.1999.PL.CZ.1080p"), ["Polish", "Czech"]);
        assert_eq!(s(".Mandarin.Chinese.1080p"), ["Chinese"]);
        assert_eq!(s(".spa(Latino).1080p"), ["Spanish (Latino)"], "spa before (Latino) is no Spanish");
        assert_eq!(s(".SPA.1080p"), ["Spanish"]);
        assert_eq!(r("A.Movie.1999.1080p.BluRay.DTS-ES.x264"), [UNKNOWN], "DTS-ES is no Spanish");
        assert_eq!(r("A.Movie.1999.ES.1080p"), ["Spanish"]);
        assert_eq!(r("A.Movie.1999.VO.1080p"), ["French"]);
        assert_eq!(s(".VO.1080p"), [UNKNOWN]);
        assert_eq!(r("A.Movie.1999.SK.SUB.1080p"), [UNKNOWN], "a subtitle tag is no audio language");
    }

    /// Radarr before 5.27.5 and Sonarr before 4.0.10 read fewer languages (Sonarr 4.0.0 no `German.DL`).
    #[test]
    fn an_older_arr_leaves_the_languages_of_a_title_unsure() {
        let media = MediaFacts { title: "Name".into(), year: Some(2020), original: Some("English") };
        let of = |kind, v: &str, title, feed: &[Lang]| {
            decide_why(&Inputs {
                version: crate::filter::version(v),
                indexer: feed,
                ..inputs(kind, title, Some(&media))
            })
        };
        let (movie, show) = ("Name.2020.German.DL.1080p.WEB.h264-GRP", "Name.S01E01.German.DL.1080p.WEB.h264-GRP");
        let both = || Ok(vec!["German", "English"]);
        for (kind, title, old, new) in [
            (MainKind::Radarr, movie, "5.27.4.10176", "5.27.5.10184"),
            (MainKind::Sonarr, show, "4.0.10.2624", "4.0.10.2656"),
        ] {
            assert_eq!(of(kind, old, title, &[]), Err(Unsure::OldVersion));
            assert_eq!(of(kind, new, title, &[]), both());
            assert_eq!(of(kind, "9.0.0.1", title, &[]), both());
            assert_eq!(of(kind, old, title, &["French"]), Ok(vec!["French"]), "the feed names them");
        }
        let irish = "Name.2020.Irish.1080p.WEB.h264-GRP";
        assert_eq!(of(MainKind::Radarr, "6.4.4.10685", irish, &[]), Err(Unsure::OldVersion));
        assert_eq!(of(MainKind::Radarr, "7.0.3.10918", irish, &[]), Ok(vec!["Irish"]));
    }

    /// Radarr reads them behind the movie's name. A name without one of the words has none, wherever that
    /// ends; what Radarr cuts off the ends is no word's border.
    #[test]
    fn a_title_without_a_language_word_names_none() {
        let media = MediaFacts { title: "Name".into(), year: Some(2020), original: Some("Korean") };
        let of = |title| decide_why(&inputs(MainKind::Radarr, title, Some(&media)));
        for title in ["Movie.1080p.WEB.h264-GRP", "(Pack) Name 2020 1080p", "[Group][Second] Name (2020) [1080p]"] {
            assert_eq!(of(title), Ok(vec!["Korean"]), "{title}");
        }
        for title in ["(Pack) Name German 2020 1080p", "[Group][Second] Name 1080p FLAC-GER_"] {
            assert_eq!(of(title), Err(Unsure::NoText), "{title}");
        }
    }

    /// Radarr replaces the group everywhere before it reads languages, even inside a word.
    #[test]
    fn the_group_hides_a_language_in_radarr() {
        let media = MediaFacts { title: "Name".into(), year: Some(2020), original: Some("English") };
        let of = |title| decide_why(&inputs(MainKind::Radarr, title, Some(&media)));
        assert_eq!(of("Name 2020 PERSiAN 2160p DVD-R MPEG2"), Ok(vec!["English"]), "`PERlsGrpSiAN` is no language");
        assert_eq!(of("Name.2020.Catalan.1080p.WEB.h264-GRP"), Ok(vec!["Catalan"]));
        // `Tigole` is the group to some versions, `Catalan-VHSRip` to the others.
        assert_eq!(of("Name.2020-Catalan-VHSRip.Tigole"), Err(Unsure::Readings));
    }

    #[test]
    fn ids_and_names() {
        assert_eq!(by_id(MainKind::Sonarr, 33), Some("Portuguese (Brazil)"));
        assert_eq!(by_id(MainKind::Radarr, 30), Some("Portuguese (Brazil)"));
        assert_eq!(by_id(MainKind::Radarr, -1), Some(ANY));
        assert_eq!(by_id(MainKind::Sonarr, -1), None);
        assert_eq!(by_name(MainKind::Sonarr, "german"), Some("German"));
        assert_eq!(by_name(MainKind::Sonarr, "Original"), None);
        assert_eq!(from_attrs(MainKind::Sonarr, true, ["German,English", "English"].into_iter()), ["English"]);
        assert_eq!(from_attrs(MainKind::Sonarr, false, ["German,English"].into_iter()), ["German", "English"]);
        assert_eq!(from_attrs(MainKind::Radarr, true, ["Flemish", "de"].into_iter()), Vec::<Lang>::new());
    }

    fn inputs<'a>(kind: MainKind, title: &'a str, media: Option<&'a MediaFacts>) -> Inputs<'a> {
        Inputs { kind, version: None, title, indexer: &[], media, episode_titles: Some(&[]), multi: Some(&[]) }
    }

    #[test]
    fn decides_with_the_fallbacks() {
        let en = MediaFacts { title: "The Matrix".into(), year: Some(1999), original: Some("English") };
        let de = MediaFacts { title: "Das Boot".into(), year: Some(1981), original: Some("German") };
        let r = |t, m| decide(&inputs(MainKind::Radarr, t, m));
        // no language word: the original language, or unknown without the item
        assert_eq!(r("The.Matrix.1999.1080p.BluRay.x264-GRP", Some(&en)), Some(vec!["English"]));
        assert_eq!(r("The.Matrix.1999.1080p.BluRay.x264-GRP", None), None);
        // German DL: German and the original
        assert_eq!(r("The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP", Some(&en)), Some(vec!["German", "English"]));
        assert_eq!(r("Das.Boot.1981.German.DL.1080p.BluRay.x264-GRP", Some(&de)), Some(vec!["German", UNKNOWN]));
        // a sure language word needs no item
        assert_eq!(r("The.Matrix.1999.FRENCH.1080p.WEB.h264-GRP", None), Some(vec!["French"]));
        // a language word in the name: Radarr reads the simple title, without the name
        let fd = MediaFacts { title: "The French Dispatch".into(), year: Some(2021), original: Some("English") };
        assert_eq!(r("The.French.Dispatch.2021.1080p.WEB.h264-GRP", Some(&fd)), Some(vec!["English"]));
        assert_eq!(r("The.French.Dispatch.2021.FRENCH.1080p.WEB.h264-GRP", Some(&fd)), Some(vec!["French"]));
        // ... unless the name comes again after the year, where Radarr drops its language
        assert_eq!(r("The.French.Dispatch.2021.The.French.Dispatch.1080p.WEB.h264-GRP", Some(&fd)), None);
        // MULTi needs the indexer's setting
        let mut i = inputs(MainKind::Radarr, "The.Matrix.1999.MULTi.1080p.BluRay.x264-GRP", Some(&en));
        assert_eq!(decide(&i), Some(vec!["English"]));
        i.multi = Some(&["German"]);
        assert_eq!(decide(&i), Some(vec!["German"]));
        // the setting replaces what the title says (the probe's multi-fr case)
        i.title = "The.Matrix.1999.MULTi.FRENCH.1080p.BluRay.x264-GRP";
        assert_eq!(decide(&i), Some(vec!["German"]));
        i.multi = None;
        assert_eq!(decide(&i), None);
        // the indexer's languages win over the title
        let mut i = inputs(MainKind::Sonarr, "Breaking.Bad.S01E01.FRENCH.1080p.BluRay.x264-GRP", None);
        i.indexer = &["German"];
        assert_eq!(decide(&i), Some(vec!["German"]));
    }

    #[test]
    fn says_why_the_languages_are_unknown() {
        let why = |i: &Inputs<'_>| decide_why(i).err().map(Unsure::as_str);
        let mut i = inputs(MainKind::Sonarr, "Show.S01E01.MULTi.1080p.WEB.h264-GRP", None);
        i.multi = None;
        assert_eq!(why(&i), Some("multi_setting_unknown"));
        assert_eq!(why(&inputs(MainKind::Sonarr, "Show.Name.1080p.WEB.h264-GRP", None)), Some("no_text"));
        assert_eq!(why(&inputs(MainKind::Radarr, "Movie.German.1080p.WEB.h264-GRP", None)), Some("no_text"));
        assert_eq!(why(&inputs(MainKind::Sonarr, "Show.S01E01.1080p.WEB.h264-GRP", None)), Some("no_item"));
        let unknown = MediaFacts { title: "Show".into(), year: None, original: None };
        let i = inputs(MainKind::Sonarr, "Show.S01E01.1080p.WEB.h264-GRP", Some(&unknown));
        assert_eq!(why(&i), Some("original_unknown"));
        let fd = MediaFacts { title: "The French Dispatch".into(), year: Some(2021), original: Some("English") };
        let i = inputs(MainKind::Radarr, "The.French.Dispatch.2021.The.French.Dispatch.1080p.WEB.h264-GRP", Some(&fd));
        assert_eq!(why(&i), Some("movie_name_language"));
    }

    #[test]
    fn sonarr_readings_and_episode_titles() {
        let en = MediaFacts { title: "Breaking Bad".into(), year: Some(2008), original: Some("English") };
        let mut i = inputs(MainKind::Sonarr, "Breaking.Bad.S01E01.German.DL.1080p.WEB.h264-GRP", Some(&en));
        assert_eq!(decide(&i), Some(vec!["German", "English"]));
        let titles = vec!["The German".to_owned()];
        i.episode_titles = Some(&titles);
        assert_eq!(decide(&i), None, "an episode title that names the language may drop it");
        assert_eq!(decide_why(&i), Err(Unsure::EpisodeTitle));
        i.episode_titles = None;
        assert_eq!(decide_why(&i), Err(Unsure::EpisodeTitles));
        assert_eq!(episode_end("[SubsPlease] Frieren - 12 (1080p) [A1B2C3D4]"), Some(25));
        assert_eq!(episode_end("Show.Name.1080p"), None);
    }

    #[test]
    fn radarr_7_reads_irish_as_a_word() {
        // Radarr 7.0.3 (probe round 6): `irish` and `gaeilge` as words; not `GLE`, `Irishman` or a group.
        let en = MediaFacts { title: "Dune Part Two".into(), year: Some(2024), original: Some("English") };
        let r = |t| decide(&inputs(MainKind::Radarr, t, Some(&en)));
        assert_eq!(r("Dune.Part.Two.2024.Irish.1080p.WEB.h264-GRP"), Some(vec!["Irish"]));
        assert_eq!(r("Dune.Part.Two.2024.GAEILGE.1080p.WEB.h264-GRP"), Some(vec!["Irish"]));
        assert_eq!(r("Dune.Part.Two.2024.Irish-Gaelic.1080p.WEB.h264-GRP"), Some(vec!["Irish"]));
        assert_eq!(r("Dune.Part.Two.2024.Irish.German.1080p.WEB.h264-GRP"), Some(vec!["Irish", "German"]));
        assert_eq!(r("Dune.Part.Two.2024.Irishman.1080p.WEB.h264-GRP"), Some(vec!["English"]));
        assert_eq!(r("Dune.Part.Two.2024.GLE.1080p.WEB.h264-GRP"), Some(vec!["English"]));
        assert_eq!(by_name(MainKind::Radarr, "irish"), Some("Irish"));
        assert_eq!(by_name(MainKind::Sonarr, "Irish"), None, "Sonarr 4.0.20 has no Irish");
    }

    #[test]
    fn an_absolute_number_between_dots_or_underscores_is_an_episode() {
        // Sonarr 4.0.20 (probe round 6): `Show.-.05.German` reads German after the number, a language
        // word before it or between underscores is not read, and a single digit is no episode.
        let en = MediaFacts { title: "Show".into(), year: None, original: Some("English") };
        let s = |t| decide(&inputs(MainKind::Sonarr, t, Some(&en)));
        assert_eq!(s("Show.-.05.German.1080p.WEB.h264-GRP"), Some(vec!["German"]));
        assert_eq!(s("Show.-.05v2.German.1080p.WEB.h264-GRP"), Some(vec!["German"]));
        assert_eq!(s("Show.-.105.German.1080p.WEB.h264-GRP"), Some(vec!["German"]));
        assert_eq!(s("Show.-.05.-.German.1080p.WEB.h264-GRP"), Some(vec!["German"]));
        assert_eq!(s("[Group].Show.-.05.[German][1080p]"), Some(vec!["German"]));
        // the two readings (whole title, from the number) disagree about a word before it: unknown
        assert_eq!(s("Show.German.-.05.1080p.WEB.h264-GRP"), None);
        assert_eq!(s("Show_-_05_German_1080p_WEB_h264-GRP"), Some(vec!["English"]));
        assert_eq!(s("Show.-.5.German.1080p.WEB.h264-GRP"), None);
        assert_eq!(episode_end("Show.-.05.1920x1080.HEVC2.AAC"), Some(9));
    }

    #[test]
    fn a_title_names_its_languages_or_leaves_them_to_the_stand_in() {
        // The *arr lists the series' original language for a release that names none.
        let s = MainKind::Sonarr;
        let r = MainKind::Radarr;
        let dual = "Long.Ago.The.Snow.Fell.Upon.My.Rooftop.S01E09.1080p.CR.WEB-DL.DUAL.AAC2.0.H.264.MSubs-SomeTeam";
        assert_eq!(title_names_language(s, dual), Some(false));
        assert_eq!(title_names_language(s, "[SubsPlease] Kitchen the Animation - 05 (1080p) [F1C617EA]"), Some(false));
        let german = "Someone.in.the.Garden.S01E10.German.AC3D.DL.1080p.WebHD.x265-GrP";
        assert_eq!(title_names_language(s, german), Some(true));
        // Radarr reads its simple title: a language word in the movie's name doesn't count.
        assert_eq!(title_names_language(r, "Eng.Only.2020.1080p.BluRay.DUAL.x264-GRP"), Some(false));
        let dl = "Some.Will.Walk.Far.2026.German.EAC3D.DL.1080p.Hybrid.BluRay.x264-team";
        assert_eq!(title_names_language(r, dl), Some(true));
        // No episode number: Sonarr's cut is unknown.
        assert_eq!(title_names_language(s, "Show.Name.1080p"), None);
    }
}
