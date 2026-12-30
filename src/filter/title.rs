//! What Radarr and Sonarr make of a release title before their custom formats see it
//! (docs/specs/release-filter.md §5.4, §6.2): the name without a file extension, Radarr's
//! `simpleReleaseTitle` with the movie's name replaced, and the release group. This ports what
//! decides them in their `Parser` and `ReleaseGroupParser`; where the supported versions could
//! differ, or a name takes a way not followed here, the answer is `None`.
//!
//! The patterns and rules are those of Sonarr and Radarr, Copyright 2010-2025 their contributors,
//! GPL-3.0 (THIRD-PARTY.md).

use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::quality::{self, Unparsed};
use crate::arr::MainKind;

fn re(src: &str) -> Regex {
    Regex::new(src).expect("title pattern compiles")
}

/// The patterns are fixed and without lookarounds, so an error cannot come of a title.
fn is_match(r: &Regex, s: &str) -> bool {
    r.is_match(s).unwrap_or(false)
}

/// Why nothing is read from a title at all, if so.
pub fn unreadable(title: &str) -> Option<Unparsed> {
    // Names written backwards, which both *arr turn around first (each in its own way).
    static REVERSED: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|[-._ ])(?:p027|p0801|\d{2,3}E\d{2}S)[-._ ]"));
    // What .NET takes for another kind of character than Rust does: marks, joiners, digits of other
    // scripts, `²` and `½`, letters whose case is an ASCII one's (the long s, the Kelvin sign, the
    // Turkish i's; written as numbers, since an editor may turn the Kelvin sign into a `K`), wide ones
    // and those beyond the 16 bits .NET reads at a time.
    static ODD: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"[\p{M}\p{Cf}\p{Nl}\p{No}[\p{Nd}--0-9][\p{Pc}--_]\x{17F}\x{212A}\x{130}\x{131}[\p{L}&&[\x{FF00}-\x{FFEF}\x{10000}-\x{10FFFF}]]]",
        )
    });
    match title {
        _ if title.len() > quality::MAX_TITLE => Some(Unparsed::TooLong),
        _ if title.chars().any(char::is_control) => Some(Unparsed::ControlCharacter),
        _ if !title.is_ascii() && is_match(&ODD, title) => Some(Unparsed::OddCharacter),
        _ if is_match(&REVERSED, title) => Some(Unparsed::Reversed),
        _ => None,
    }
}

/// `RemoveFileExtension`. A scene name often ends in what both *arr take for the extension of a
/// video file: `.XviD`, `.AVC`, `.DV`.
pub fn without_extension(title: &str, kind: MainKind) -> &str {
    let Some((name, extension)) = title.rsplit_once('.') else { return title };
    let known = quality::by_extension(title, kind).is_some()
        || ["webm", "par2", "nzb"].iter().any(|e| extension.eq_ignore_ascii_case(e));
    if known && extension.len() <= 4 { name } else { title }
}

/// A website in front of the name (`www.site.org - Name`, `[site.org] Name`), which both *arr cut off.
/// It also takes a `Some.Name - …`.
static WEBSITE: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)^(?:[\[(]\s*)?(?:www\.)?[-a-z0-9]{1,256}\.(?:[a-z]{2,6}\.[a-z]{2,6}|xn--[a-z0-9-]{4,}|[a-z]{2,})\b",
        r"(?:\s*[\])]|[ -]{2,})[ -]*"
    ))
});

/// The name without a website in front, as both *arr read numbers and years in it.
pub fn without_website(name: &str) -> &str {
    match WEBSITE.find(name) {
        Ok(Some(site)) => &name[site.end()..],
        _ => name,
    }
}

/// The titles Sonarr's `ReleaseTitleSpecification` may see (its `ReleaseTitle`): the name without
/// its extension, and for a `[Group] Name [05]` also with the brackets around the name and the number
/// gone, as its substitutions for anime rewrite it. `None` for the ones that hold Chinese titles.
pub fn sonarr_titles(title: &str) -> Option<Vec<Cow<'_, str>>> {
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^\[([^\]]+)\]\[?([^\]]+?)\]?(?:\[\d{4}\])?\[([0-9]{1,4}(?:-[0-9]{1,4})?)(?: ?END| ?Fin)?\]")
    });
    let name = without_extension(title, MainKind::Sonarr);
    if name.contains(['【', '】']) || unreadable(title).is_some() {
        return None;
    }
    // `Name (2024/S01…`: a Spanish form, rewritten since 4.0.10.
    static SPANISH: LazyLock<Regex> = LazyLock::new(|| re(r"\(\d{4}/S"));
    if is_match(&SPANISH, name) {
        return None;
    }
    if !name.starts_with('[') {
        return Some(vec![Cow::Borrowed(name)]);
    }
    let group = name.split(']').next().unwrap_or_default();
    let own_form =
        ["LoliHouse", "ZERO", "Lilith-Raws", "Skymoon-Raws", "orion origin"].iter().any(|g| group.contains(g));
    if own_form || name.chars().any(|c| ('\u{4E00}'..='\u{9FCC}').contains(&c)) {
        return None;
    }
    let mut out = vec![Cow::Borrowed(name)];
    if let Ok(Some(c)) = NUMBERED.captures(name)
        && let (Some(all), Some(g), Some(n), Some(e)) = (c.get(0), c.get(1), c.get(2), c.get(3))
    {
        let rest = &name[all.end()..];
        out.push(Cow::Owned(format!("[{}] {} - {} {rest}", g.as_str(), n.as_str(), e.as_str())));
    }
    Some(out)
}

/// What Radarr's `SimpleTitleRegex` takes out before it looks for the name: in front of the year it moves
/// the place where the name ends.
static TECHNICAL: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)(?:480|540|576|720|1080|2160)[ip]|[xh][\W_]?26[456]|DD\W?5\W1|",
        r"\d{3,4}x(?:480|720|1080|2160)|(?:8|10)b|10-bit"
    ))
});

/// A title as Radarr reads it: where the movie's name ends, and its year.
struct Movie<'a> {
    /// The release title without its extension and the dashes and underscores at its ends.
    release: &'a str,
    name_end: usize,
    /// `None` when it is not sure which of two years it is.
    year: Option<i32>,
}

/// The name and year of `ReportMovieTitleRegex`, in the plain cases: a name, separators, a year.
fn movie(title: &str) -> Option<Movie<'_>> {
    // `Star.Wars[PassThePopcorn]`-like years of one letter.
    static LETTER_YEAR: LazyLock<Regex> = LazyLock::new(|| re(r"\[\w *\]"));
    if unreadable(title).is_some() {
        return None;
    }
    let release = without_extension(title, MainKind::Radarr).trim_matches(['-', '_']);
    // A group, website or bracket in front takes other patterns; the marks go before anything is read.
    if release.starts_with(['[', '(']) || release.starts_with(char::is_whitespace) {
        return None;
    }
    if release.contains(['<', '>', '?', '*', '|', ':', '\\', '【', '】']) || is_match(&WEBSITE, release) {
        return None;
    }
    let b = release.as_bytes();
    // The years that end with their four digits, and what follows them.
    let years = (1..b.len()).filter(|i| is_year(b, *i)).filter_map(|i| {
        let rest = &release[i + 4..];
        let next = rest.chars().next();
        next.is_none_or(|c| !c.is_alphanumeric()).then_some((i, rest, next))
    });
    let mut found = None;
    for (i, rest, next) in years.clone() {
        if next == Some(']') {
            continue;
        }
        // `Name.2049.2017`: the year is the last of a row. With more than one character between
        // two years, Radarr 7.1 reads on and older ones do not.
        let rest = TECHNICAL.replace_all(rest, "");
        let gap = rest.find(|c: char| c.is_alphanumeric() || c == '_').unwrap_or(rest.len());
        if gap > 0 && is_year(rest.as_bytes(), gap) {
            if gap == next.map_or(0, char::len_utf8) {
                continue;
            }
            return None;
        }
        found = Some((i, ")!["));
        break;
    }
    // Then a year in square brackets, unless a number follows the bracket.
    let bracketed = || {
        if is_match(&LETTER_YEAR, release) {
            return None;
        }
        let mut years = years;
        let (i, rest, next) = years.next()?;
        let plain = next == Some(']') && !rest[1..].starts_with(|c: char| c.is_ascii_digit());
        (plain && years.next().is_none()).then_some((i, ")!"))
    };
    let (at, not_between) = found.or_else(bracketed)?;
    let between = |c: char| (c == '_' || !c.is_alphanumeric()) && !not_between.contains(c);
    let name_end = release[..at].trim_end_matches(between).len();
    // An edition right in front of a year, even of a later one, ends the name (`Name.Special.Edition.2020`).
    let edition = || {
        let in_front_of_a_year = |name: &str| {
            EDITION.find_iter(name).flatten().any(|m| {
                let behind = name[m.end()..].char_indices().map(|(i, c)| m.end() + i + c.len_utf8());
                behind.take(3).any(|i| is_year(name.as_bytes(), i))
            })
        };
        has_edition_word(release)
            && (in_front_of_a_year(release) || in_front_of_a_year(&TECHNICAL.replace_all(release, "")))
    };
    if name_end == 0 || is_match(&TECHNICAL, &release[..at]) || language_ends_the_name(release, at) || edition() {
        return None;
    }
    // In a row joined by underscores (`Name_2049_2017`) a later year counts, though the name ends here.
    let rest = TECHNICAL.replace_all(&release[at + 4..], "");
    let row = rest.find(char::is_alphanumeric).is_some_and(|gap| gap > 0 && is_year(rest.as_bytes(), gap));
    let year = release[at..at + 4].parse().ok().filter(|_| !row);
    Some(Movie { release, name_end, year })
}

/// Whether a movie's name ends at a language in front of the year at `at` (`Name.German.2020`). A year
/// before 1900 does not keep one behind it from ending the name.
fn language_ends_the_name(name: &str, at: usize) -> bool {
    static LANGUAGE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[\W_](?:German|TrueFrench)"));
    is_match(&LANGUAGE, if name.as_bytes()[at..].starts_with(b"18") { name } else { &name[..at] })
}

/// Radarr's `EditionRegex`, with the words 7.1 added.
pub static EDITION: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?i)\(?\b(?<edition>(((Recut.|Extended.|Ultimate.)?(Director.?s|Collector.?s|Theatrical|Ultimate|Extended|Despecialized|",
        r"(Special|Rouge|Final|Assembly|Imperial|Diamond|Signature|Hunter|Rekall)(?=(.(Cut|Edition|Version)))|\d{2,3}(th)?.Anniversary)",
        r"(?:.(Cut|Edition|Version))?(.(Extended|Uncensored|Remastered|Unrated|Uncut|Open.?Matte|IMAX|Fan.?Edit))?|",
        r"((Uncensored|Remastered|Unrated|Uncut|Open?.Matte|IMAX|Fan.?Edit|Restored|Encore|Redux|((2|3|4)in1))))))\b\)?"
    ))
});

/// Whether [`EDITION`] can match at all: it has a lookahead (fancy-regex's slow engine), so it runs
/// only when one of the words its alternatives need is there.
pub fn has_edition_word(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    EDITION_WORDS.iter().any(|w| lower.contains(w))
}

const EDITION_WORDS: &[&str] = &[
    "director",
    "collector",
    "theatrical",
    "ultimate",
    "extended",
    "despecialized",
    "special",
    "rouge",
    "final",
    "assembly",
    "imperial",
    "diamond",
    "signature",
    "hunter",
    "rekall",
    "anniversary",
    "uncensored",
    "remastered",
    "unrated",
    "uncut",
    "matte",
    "imax",
    "fan",
    "restored",
    "encore",
    "redux",
    "in1",
];

/// Radarr's `simpleReleaseTitle`, which its title formats, languages, editions and groups are read
/// from: the release title with the movie's name replaced by `A Movie` (`A.Movie` for a name with a
/// dot). `None` when the name's end is not sure.
pub fn simple_title(title: &str) -> Option<String> {
    let m = movie(title)?;
    let (name, rest) = m.release.split_at(m.name_end);
    Some(format!("{}{rest}", if name.contains('.') { "A.Movie" } else { "A Movie" }))
}

/// The year Radarr reads from the title: `Some(None)` when there is none in it.
pub fn year(title: &str) -> Option<Option<i32>> {
    if let Some(m) = movie(title) {
        return m.year.map(Some);
    }
    if unreadable(title).is_some() {
        return None;
    }
    // Wherever the name starts and ends, the only year in it is the one, unless a language ends the name
    // in front of it.
    let apart = |c: char| !c.is_alphanumeric();
    let years: Vec<usize> =
        (0..title.len()).filter(|i| is_year(title.as_bytes(), *i) && !is_width(&title[*i..])).collect();
    match years[..] {
        [] => Some(None),
        [at] if title[..at].ends_with(apart)
            && title[at + 4..].chars().next().is_none_or(apart)
            && !language_ends_the_name(title, at) =>
        {
            Some(title[at..at + 4].parse().ok())
        }
        _ => None,
    }
}

/// Whether four digits at `i` are a year to Radarr (1800 to 2099).
fn is_year(b: &[u8], i: usize) -> bool {
    b.get(i..i + 4).is_some_and(|y| {
        matches!(y[..2], [b'1', b'8' | b'9'] | [b'2', b'0']) && y[2].is_ascii_digit() && y[3].is_ascii_digit()
    })
}

/// Whether the four digits a text starts with are the width of a picture: `1920x1080`, but not `1999x264`.
fn is_width(text: &str) -> bool {
    let Some(height) = text[4..].strip_prefix(['x', 'X']) else { return false };
    let height = &height[..height.bytes().take_while(u8::is_ascii_digit).count()];
    (3..=4).contains(&height.len()) && !matches!(height, "264" | "265" | "266")
}

/// Words a poster or an indexer adds after `-GROUP`, which both *arr drop (`CleanReleaseGroupRegex`).
/// Radarr alone also drops `Obfuscation`.
const POSTER_WORDS: &[&str] = &[
    "rp",
    "1",
    "nzbgeek",
    "obfuscated",
    "scrambled",
    "sample",
    "pre",
    "postbot",
    "xpost",
    "whiterev",
    "buymore",
    "asrequested",
    "alternativetorequested",
    "gerov",
    "z0ids3n",
    "chamele0n",
    "4p",
    "4planet",
    "altezachen",
    "repackpost",
];

/// The name without one poster's word at its end: `…-GRP-xpost` is `…-GRP`.
pub fn without_poster_word(name: &str) -> &str {
    let Some((head, word)) = name.rsplit_once('-') else { return name };
    let word = word.to_ascii_lowercase();
    let rakuv = word.strip_prefix("rakuv").is_some_and(|r| r.bytes().all(|b| b.is_ascii_alphanumeric()));
    if POSTER_WORDS.contains(&word.as_str()) || rakuv { head } else { name }
}

/// The release group as the *arr reads it: "" when it reads none, `None` when that is not sure.
pub fn group(title: &str, kind: MainKind) -> Option<String> {
    let mut groups = groups(title, kind)?;
    if groups.len() == 1 { groups.pop() } else { None }
}

/// At most this many texts are tried as a group.
const POSSIBLE_GROUPS_MAX: usize = 120;

/// Every text that can be the group a version of the *arr reads, "" for none: what [`groups`] says, and
/// where the name takes a way it does not follow, any word, any two joined by one dash and the groups
/// known by name. `None` for such a name with a bracket (an anime group is read in more ways) or a
/// character outside ASCII, and for one with more words than are worth trying.
pub fn possible_groups(title: &str, kind: MainKind) -> Option<Vec<String>> {
    if let Some(read) = groups(title, kind) {
        return Some(read);
    }
    if !title.is_ascii() || title.contains(['[', ']']) || unreadable(title).is_some() {
        return None;
    }
    let mut out = vec![""];
    let (some, every) = known_groups(title, kind);
    out.extend(some.into_iter().chain(every));
    out.dedup();
    let b = title.as_bytes();
    let word_end = |from: usize| from + b[from..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    let mut i = 0;
    while i < b.len() {
        let end = word_end(i);
        if end == i {
            i += 1;
            continue;
        }
        out.push(&title[i..end]);
        if b.get(end) == Some(&b'-') && b.get(end + 1).is_some_and(u8::is_ascii_alphanumeric) {
            out.push(&title[i..word_end(end + 1)]);
        }
        if out.len() > POSSIBLE_GROUPS_MAX {
            return None;
        }
        i = end;
    }
    Some(out.into_iter().map(str::to_owned).collect())
}

/// Every group one of the supported versions reads in the title, "" for none. `None` when they are not known.
pub fn groups(title: &str, kind: MainKind) -> Option<Vec<String>> {
    // Sonarr trims the title, Radarr does not.
    if title.starts_with(char::is_whitespace) || title.contains(['【', '】']) || unreadable(title).is_some() {
        return None;
    }
    let name = match kind {
        MainKind::Sonarr => without_extension(title, kind).trim(),
        MainKind::Radarr => without_extension(title, kind).trim_matches(['-', '_']).trim(),
    };
    if name.starts_with('[') {
        return bracket_group(name, kind).map(|g| vec![g]);
    }
    if kind == MainKind::Radarr {
        if let Some(simple) = simple_title(title) {
            return Some(dash_groups(clean(simple.trim(), kind)?, kind));
        }
        // The movie's name is not sure, but it ends with the year or the language at the latest.
        let name = clean(name, kind)?;
        let lower = name.to_ascii_lowercase();
        let year = (0..name.len()).rev().find(|i| is_year(name.as_bytes(), *i));
        let named = ["german", "truefrench"].iter().filter_map(|w| lower.rfind(w)).chain(year).max()?;
        if is_match(&TECHNICAL, &name[..named]) {
            return None;
        }
        // The group is behind it, and in no reach of a match that starts within the name.
        let sure = last_dash_group(name, kind, true).is_none_or(|at| {
            let front = name[..at.start].trim_end_matches(['-', '[']);
            let word = front.rsplit_once('-').map_or(" ", |(_, word)| word);
            at.start > named && word.contains(|c: char| !c.is_ascii_alphanumeric())
        });
        return sure.then(|| dash_groups(name, kind));
    }
    // Behind an absolute number a bracket names the group (`Name Episode 12 … [Group]`).
    static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| {
        re(concat!(
            r"(?i)(?:Episode[-_. ]+\d{2,3}|[-_. ]\d{3}\.\d{1,2}\D|\d{2}[-_. ]\(\d{4}\)|\d{4}[-_. ]).*\[|",
            r"\dE\d{2}(?:[-_. ]?E?\d{2})*[-_. (]+\d{3}\D.*\["
        ))
    });
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)[-._ ]S\d{1,2}E\d{2,3}[-._ ]\D"));
    if is_match(&ABSOLUTE, name) && !is_match(&PLAIN, name) {
        return None;
    }
    // Everything up to the episode number is cut off first.
    static EPISODE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^.*?[-._ ]S\d+E\d+[-._ ]"));
    let name = clean(name, kind)?;
    let from = EPISODE.find(name).ok().flatten().map_or(0, |m| m.end());
    Some(dash_groups(&name[from..], kind))
}

/// The name without the tags and words the *arr take off its end before they look for a group.
/// `None` when a website may be cut off its front.
fn clean(name: &str, kind: MainKind) -> Option<&str> {
    let mut name = without_extension(name, kind);
    if is_match(&WEBSITE, name) {
        return None;
    }
    // The torrent site's tag once, at the very end; then the words, which a tag behind them protects.
    for tag in ["[ettv]", "[rartv]", "[rarbg]", "[cttv]", "[publichd]"] {
        if let Some(cut) = name.len().checked_sub(tag.len()).filter(|at| name.is_char_boundary(*at))
            && name[cut..].eq_ignore_ascii_case(tag)
        {
            name = &name[..cut];
            break;
        }
    }
    loop {
        let shorter = match name.rsplit_once('-') {
            Some((head, word)) if kind == MainKind::Radarr && word.eq_ignore_ascii_case("obfuscation") => head,
            _ => without_poster_word(name),
        };
        if shorter.len() == name.len() {
            return Some(name);
        }
        name = shorter;
    }
}

/// Groups the *arr find anywhere in a name (`ExceptionReleaseGroupRegex`, `…Exact`): those of every
/// version, matched more loosely.
static EXCEPTIONS: [LazyLock<Regex>; 2] = [
    // Radarr
    LazyLock::new(|| {
        re(concat!(
            r"(?i)(KRaLiMaRKo|E\.N\.D|D-Z0N3|Koten_Gars|BluDragon|ZØNEHD|Tigole|HQMUX|VARYG|YIFY|YTS(?:.(?:MX|LT|AG))?|",
            r"\b(?:TMd|Eml HDTeam|LMain|DarQ|BEN THE M[AE]N|TAoE|QxR|126811)\b)|",
            r"(Silence|afm72|Panda|Ghost|MONOLITH|Joy|ImE|UTR|t3nzin|Anime Time|Project Angel|Hakata Ramen|HONE|GiLG|",
            r"Vyndros|SEV|Garshasp|Kappa|Natty|RCVR|SAMPA|YOGI|r00t|EDGE2020|RZeroX|FreetheFish|Anna|Bandi|Qman|",
            r"theincognito|HDO|DusIctv|DHD|CtrlHD|-ZR-|ADC|XZVN|RH|Kametsu|Celdra)[\])]"
        ))
    }),
    // Sonarr
    LazyLock::new(|| {
        re(concat!(
            r"(?i)(D-Z0N3|Fight-BB|VARYG|E\.N\.D|KRaLiMaRKo|BluDragon|DarQ|KCRT|BEN[_. ]THE[_. ]MEN)|",
            r"(Silence|afm72|Panda|Ghost|MONOLITH|Tigole|Joy|ImE|UTR|t3nzin|Anime Time|Project Angel|Hakata Ramen|",
            r"HONE|Vyndros|SEV|Garshasp|Kappa|Natty|RCVR|SAMPA|YOGI|r00t|EDGE2020|RZeroX)[\])]"
        ))
    }),
];

/// The [`EXCEPTIONS`] of every version, as strictly as any of them matches.
static ALWAYS: [LazyLock<Regex>; 2] = [
    LazyLock::new(|| {
        re(r"(?i)\b(?:KRaLiMaRKo|E\.N\.D|D-Z0N3|Koten_Gars|BluDragon|ZØNEHD|HQMUX|VARYG|YIFY|YTS(?:.(?:MX|LT|AG))?)\b")
    }),
    LazyLock::new(|| re(r"(?i)(?:D-Z0N3|Fight-BB|VARYG|E\.N\.D)\b")),
];

/// The groups known by name in `name`: those some version may find, and those every version finds.
/// `YTS.MX_` is `YTS` where a word has to end.
fn known_groups(name: &str, kind: MainKind) -> (Vec<&str>, Vec<&str>) {
    let of = usize::from(kind == MainKind::Sonarr);
    let some = EXCEPTIONS[of].captures_iter(name).flatten().filter_map(|c| c.get(1).or_else(|| c.get(2)));
    let every = ALWAYS[of].find_iter(name).flatten();
    (some.map(|m| m.as_str()).collect(), every.map(|m| m.as_str()).collect())
}

/// The groups the versions of the *arr read in a cleaned name: one of the [`EXCEPTIONS`], which goes
/// before anything else where a version has it, or the last `-GROUP`.
fn dash_groups(name: &str, kind: MainKind) -> Vec<String> {
    let (some, every) = known_groups(name, kind);
    if let Some(last) = every.last()
        && every == some
    {
        return vec![(*last).to_owned()];
    }
    let behind_a_dash = |words| {
        last_dash_group(name, kind, words)
            .map(|at| &name[at])
            // A number, a checksum and `S01` are no group.
            .filter(|g| g.parse::<i32>().is_err() && !is_crc(g))
            .filter(|g| {
                !(g.starts_with(['s', 'S', 'e', 'E']) && g.len() > 1 && g[1..].bytes().all(|b| b.is_ascii_digit()))
            })
            .unwrap_or_default()
    };
    // Radarr refuses a few language words since 5.28.
    let mut out = vec![behind_a_dash(true)];
    if kind == MainKind::Radarr {
        out.push(behind_a_dash(false));
    }
    out.extend(some.into_iter().chain(every));
    out.sort_unstable();
    out.dedup();
    out.into_iter().map(str::to_owned).collect()
}

/// The last match of the *arr's `ReleaseGroupRegex`: a word behind a dash, or two joined by one, that
/// is no tail of a known tag (`WEB-DL`, `DTS-HD`) and has no resolution behind it; or a `[word]` at the
/// end. `words`: refuse the language words of Radarr's later versions.
fn last_dash_group(name: &str, kind: MainKind, words: bool) -> Option<Range<usize>> {
    let lower = name.to_ascii_lowercase();
    let b = lower.as_bytes();
    let word_end = |from: usize| from + b[from..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
    // What may not end at `end`, `ReleaseGroupRegex`'s lookbehind.
    let tail_of_a_tag = |end: usize| {
        let s = &lower[..end];
        let digits = |s: &str| s.bytes().rev().take_while(u8::is_ascii_digit).count();
        let n = digits(s);
        const TAGS: &[&str] = &[
            "web-dl", "blu-ray", "480p", "576p", "720p", "1080p", "2160p", "dts-hd", "dts-x", "dts-ma", "dts-es",
            "-es", "-en", "-cat",
        ];
        TAGS.iter().any(|t| s.ends_with(t))
            // `-05`, and with it `2024-05`
            || (n == 2 && s[..end - 2].ends_with('-'))
            || (kind == MainKind::Radarr
                && (s.ends_with("web-rip")
                    || s.ends_with("-hdrip")
                    || s.strip_suffix("-bit").is_some_and(|s| digits(s) > 0)
                    || (n > 0 && ["tmdb-", "tmdbid-"].iter().any(|t| s[..end - n].ends_with(t)))
                    || ((7..=8).contains(&n) && s[..end - n].ends_with("tt"))
                    || (words && ["-eng", "-jap", "-ger", "-fra", "-fre", "-ita"].iter().any(|t| s.ends_with(t)))))
    };
    let resolution_behind = |end: usize| {
        let next = lower[end..].chars().next().map_or(0, char::len_utf8);
        ["480p", "576p", "720p", "1080p", "2160p"].iter().any(|r| lower[end + next..].contains(r))
    };
    let ends_word = |end: usize| lower[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
    let mut last = None;
    let mut i = 0;
    while i < b.len() {
        if !matches!(b[i], b'-' | b'.' | b'_' | b' ') {
            i += 1;
            continue;
        }
        if b[i] == b'-' {
            let start = i + 1;
            let one = word_end(start);
            let two = if b.get(one) == Some(&b'-') { word_end(one + 1) } else { 0 };
            let good = |end: usize, second: usize| {
                ends_word(end)
                    && !resolution_behind(end)
                    && !tail_of_a_tag(end)
                    && (second == 0 || !tail_of_a_tag(end - second))
            };
            let end = if one == start {
                None
            } else if two > one + 1 && good(two, two - one) {
                Some(two)
            } else {
                good(one, 0).then_some(one)
            };
            if let Some(end) = end {
                last = Some(start..end);
                // An underscore behind the group belongs to the match.
                i = if b.get(end) == Some(&b'_') { end + 1 } else { end };
                continue;
            }
        }
        if b.get(i + 1) == Some(&b'[') {
            let end = word_end(i + 2);
            if end > i + 2 && b.get(end) == Some(&b']') && end + 1 == b.len() {
                last = Some(i + 2..end);
                break;
            }
        }
        i += 1;
    }
    last
}

/// Eight hex digits: a checksum, no group.
fn is_crc(word: &str) -> bool {
    word.len() == 8 && word.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Words the two *arr read differently as the name of a `[group]`: they take a resolution or a
/// codec there as a group in Sonarr, not in Radarr.
fn is_technical(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let sized = w.split_once('x').is_some_and(|(a, b)| digits(a) && digits(b));
    let resolution = w.strip_suffix(['p', 'i']).is_some_and(digits);
    sized
        || resolution
        || matches!(
            w.as_str(),
            "x264"
                | "x265"
                | "h264"
                | "h265"
                | "hevc"
                | "avc"
                | "av1"
                | "aac"
                | "ac3"
                | "flac"
                | "opus"
                | "10bit"
                | "8bit"
                | "hdr"
                | "dv"
                | "bd"
                | "bdmv"
                | "iso"
                | "web"
                | "webdl"
                | "webrip"
                | "bluray"
                | "bdrip"
                | "hdtv"
                | "dvd"
                | "remux"
        )
}

/// A `[Group]` in front of the name (anime): the *arr's first group rule. Only the plain shape,
/// one bracket without a dot (a website prefix is dropped first), none behind it, a name that is
/// no quality word; the corpus shows both *arr agree there.
fn bracket_group(title: &str, kind: MainKind) -> Option<String> {
    let rest = title.strip_prefix('[')?;
    let (name, after) = rest.split_once(']')?;
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.contains(['[', '.'])
        && !name.chars().any(char::is_control)
        && !name.starts_with(char::is_whitespace)
        && !name.ends_with(char::is_whitespace)
        && !is_crc(name)
        && !name.split([' ', '-', '_']).any(is_technical);
    // `[Group][Second]` and `[Group] [Second]`: Sonarr takes both as the group, Radarr the first.
    let next = after.trim_start_matches([' ', '_', '-', '.']);
    // `[Group] 1917…`: without a name in front of the year Radarr takes the bracket for the name.
    let year_first = kind == MainKind::Radarr
        && next.trim_start_matches('(').as_bytes().first_chunk::<4>().is_some_and(|y| y.iter().all(u8::is_ascii_digit));
    // `[Group] Name S01-S02 […]`: some versions of Sonarr take all of it up to the last bracket.
    static SEASONS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)S\d+\W?-\W?S?\d"));
    let seasons = kind == MainKind::Sonarr && is_match(&SEASONS, after);
    (plain && !next.is_empty() && !next.starts_with('[') && !year_first && !seasons).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    use MainKind::{Radarr, Sonarr};

    /// What Radarr 5.0.3 to 7.1.2 and Sonarr 4.0.0 to 4.0.20 answered; `None` where they differ.
    #[test]
    fn groups_as_every_supported_version_reads_them() {
        #[rustfmt::skip]
        let table: &[(&str, Option<&str>, Option<&str>)] = &[
            ("1080p.BluRay.x264-SPARKS", Some("SPARKS"), Some("SPARKS")),
            ("1080p.WEB-DL.DD5.1.H.264-NTb", Some("NTb"), Some("NTb")),
            ("1080p.BluRay.x264-GRP[rartv]", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP[TGx].mkv", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP-xpost", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP-OBFUSCATED", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP-xpost-xpost", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP-Rakuvfinhia", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP-Obfuscation", Some("GRP"), Some("GRP-Obfuscation")),
            ("1080p.WEB.h264-GRP-postbot[TGx]", Some("GRP-postbot"), Some("GRP-postbot")),
            ("1080p.WEB.h264-GRP-postbot[rartv]", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP.mkv-xpost", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-GRP.part01.rar", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-Two-Part", Some("Two-Part"), Some("Two-Part")),
            ("2160p.WEB-DL-DV-GRP", Some("DV-GRP"), Some("DV-GRP")),
            ("1080p-HDR-GRP", Some("HDR-GRP"), Some("HDR-GRP")),
            ("1080p-GRP", Some("GRP"), Some("GRP")),
            ("1080p.WEB-DL", Some(""), Some("")),
            ("1080p.Blu-Ray", Some(""), Some("")),
            ("1080p.WEB-Rip", Some(""), Some("Rip")),
            ("1080p.DTS-HD.MA.5.1", Some(""), Some("")),
            ("1080p.x264.DTS-ES", Some(""), Some("")),
            ("1080p.x264-DTS-X", Some("DTS"), Some("DTS")),
            ("1080p.WEB.h264-GER", None, Some("GER")),
            ("1080p.WEB.h264-ES", Some(""), Some("")),
            ("1080p.WEB.h264-GRP-ES", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264-123", Some(""), Some("")),
            ("1080p.WEB.h264-F59F402D", Some(""), Some("")),
            ("1080p.WEB.h264-F59F402", Some("F59F402"), Some("F59F402")),
            ("1080p.WEB.h264-S01", Some(""), Some("")),
            ("1080p.WEB.h264.GRP", Some(""), Some("")),
            ("1080p.WEB.h264 [GRP]", Some("GRP"), Some("GRP")),
            ("1080p.WEB.h264[GRP]", Some(""), Some("")),
            ("-GRP.1080p.WEB.h264", Some(""), Some("")),
            ("1080p.x264-Goki-TAoE", None, Some("Goki-TAoE")),
            ("1080p.x264-TAoE", Some("TAoE"), Some("TAoE")),
            ("1080p.x264-YTS.MX", Some("YTS.MX"), Some("YTS")),
            ("1080p.x264-YIFY", Some("YIFY"), Some("YIFY")),
            ("1080p.x264.VARYG", Some("VARYG"), Some("VARYG")),
            ("1080p.x265.Tigole.[QxR]", None, Some("QxR")),
            ("1080p.x264-E.N.D", Some("E.N.D"), Some("E.N.D")),
            ("1080p.x264-D-Z0N3", Some("D-Z0N3"), Some("D-Z0N3")),
            ("1080p.x264-GRP_", Some("GRP"), Some("GRP")),
            ("1080p.x264-GRP-2024", Some("GRP-2024"), Some("GRP-2024")),
            ("1080p.10-bit.x265-GRP", Some("GRP"), Some("GRP")),
            ("tmdb-12345.1080p.x264", Some(""), Some("")),
            ("1080p.x264-tt1234567", Some(""), Some("tt1234567")),
        ];
        for (tail, radarr, sonarr) in table {
            for (kind, name, theirs) in [(Radarr, "Movie.2020", radarr), (Sonarr, "Show.S01E05", sonarr)] {
                let title = format!("{name}.{tail}");
                assert_eq!(group(&title, kind).as_deref(), *theirs, "{title} ({kind:?})");
            }
        }
        // Where the versions differ, the groups any of them reads are still known.
        let all = |t: &str| groups(t, Radarr).unwrap();
        assert_eq!(all("Movie.2020.1080p.WEB.h264-GER"), ["", "GER"]);
        assert_eq!(all("Movie.2020.1080p.x264-Goki-TAoE"), ["Goki-TAoE", "TAoE"]);
    }

    #[test]
    fn a_group_in_front() {
        for (title, group) in [
            // `[Group]` in front (anime): both *arr read it, behind a dash or not.
            ("[SubsPlease] Show - 12 (1080p) [A1B2C3D4]", Some("SubsPlease")),
            ("[Anime Time] Show - 09 [1080p][HEVC 10bit x265][AAC][Eng Sub]", Some("Anime Time")),
            ("[Another_Crew]_Show_-_17_[05-07_01-20-00]", Some("Another_Crew")),
            ("[Group]Show.S01E05.1080p.WEB.H264-GRP", Some("Group")),
            ("[Group] Show - 05 1080p WEB-DL x264-GRP", Some("Group")),
            ("[Group] Show - 05 [1080p].mkv-xpost", Some("Group")),
            ("[Dae-P9] Show - S01E09 (BDRip 1080p HEVC FLAC AAC) [549B8AA5]", Some("Dae-P9")),
            ("[Nep.Blanc] Show 01", None),
            ("[Group][Second] Show - 05", None),
            ("[Group] [Second] Show - 05", None),
            ("[1080p] Show - 05", None),
            ("[x264] Show - 05", None),
            ("[ Spaced ] Show - 05 [1080p]", None),
            (" [Group] Show - 05 [1080p]", None),
            ("[Group]", None),
        ] {
            for kind in [Radarr, Sonarr] {
                assert_eq!(super::group(title, kind).as_deref(), group, "{title} ({kind:?})");
            }
        }
        // Radarr takes the bracket for the movie's name when a year follows right away.
        assert_eq!(group("[Group] 1917 1080p", Radarr), None);
        // Behind an absolute number a bracket at the end names the group in Sonarr.
        assert_eq!(group("Show Episode 12 1080p [GRP]", Sonarr), None);
    }

    #[test]
    fn what_can_be_the_group_of_a_name_that_is_not_followed() {
        let possible = |t: &str, kind| possible_groups(t, kind).map(|g| g.join(" | "));
        // Without a year the name may end anywhere.
        assert_eq!(possible("Some.Thing-LQ-Raws", Radarr).unwrap(), " | Some | Thing | Thing-LQ | LQ | LQ-Raws | Raws");
        assert_eq!(possible("A.B-", Radarr).unwrap(), " | A | B");
        // Groups known by name have dots and spaces in them.
        assert!(possible("Some Thing E.N.D", Radarr).unwrap().starts_with(" | E.N.D | Some"));
        assert!(
            possible("www.site.org - Show S01E05 BEN THE MEN", Sonarr).unwrap().starts_with(" | BEN THE MEN | www")
        );
        // Where the versions differ, only what they read.
        assert_eq!(possible("Movie.2020.1080p.x264-Goki-TAoE", Radarr).unwrap(), "Goki-TAoE | TAoE");
        assert_eq!(possible("Show.S01E05.1080p.WEB.h264-GRP", Sonarr).unwrap(), "GRP");
        // Radarr reads `YTS` here, as no word ends behind `MX`.
        assert_eq!(possible("Movie.2020.1080p.x264.YTS.MX_[12345678]", Radarr).unwrap(), " | YTS | YTS.MX");
        // Brackets are read in more ways, .NET knows other letters, and a reversed name has its words reversed.
        for title in ["[Group][Second] Show - 05", "Amélie-GRP", "PRG-462x.yaRulB.p0801.0202.eivoM"] {
            assert_eq!(possible(title, Radarr), None, "{title}");
        }
        assert_eq!(possible(&format!("{}-GRP", "ab.".repeat(150)), Radarr), None, "too many words");
    }

    #[test]
    fn the_name_of_the_movie_gives_no_group() {
        assert_eq!(group("Spider-Man.2002.1080p.BluRay.x264", Radarr).as_deref(), Some(""));
        assert_eq!(group("WALL-E.2008.1080p.BluRay.x264-GRP", Radarr).as_deref(), Some("GRP"));
        assert_eq!(group("Spider-Man.S01E05.1080p.WEB.h264", Sonarr).as_deref(), Some(""));
        // Without a sure end of the name: only what no part of the name can reach.
        assert_eq!(group("(Pack) WALL-E.2008.1080p.BluRay.x264-GRP", Radarr).as_deref(), Some("GRP"));
        assert_eq!(group("(Pack) WALL-E.2008.x264.DTS-ES.GRP", Radarr), None);
        // This release name crashed the parser: a check at the end cut inside `ト`.
        let crash = "[BDMV] My Calm Sailboat The Movie: You're Here『僕のしずかなヨットの旅 THE MOVIE ユアーヒアー』 Blu-ray ザ・エクストラ版";
        assert_eq!((group(crash, Radarr), group(crash, Sonarr)), (None, None));
        assert_eq!(group("ユアーヒアー-NOGRP[rartv]", Sonarr).as_deref(), Some("NOGRP"));
    }

    /// `simpleReleaseTitle` and year as Radarr 5.0.3 to 7.1.2 answered.
    #[test]
    fn simple_titles_as_every_supported_radarr_reads_them() {
        for (title, simple, year) in [
            ("Dune.Part.Two.2024.1080p.BluRay", "A.Movie.2024.1080p.BluRay", Some(2024)),
            ("Dune Part Two 2024 1080p.BluRay", "A Movie 2024 1080p.BluRay", Some(2024)),
            ("Dune Part Two (2024) 1080p", "A Movie (2024) 1080p", Some(2024)),
            ("Dune.Part.Two.[2024].1080p", "A.Movie.[2024].1080p", Some(2024)),
            ("Dune(2024) 1080p", "A Movie(2024) 1080p", Some(2024)),
            // A dot in the name decides, not the one in front of the year.
            ("300.2006.1080p.BluRay", "A Movie.2006.1080p.BluRay", Some(2006)),
            ("Blade.Runner.2049.2017.1080p", "A.Movie.2017.1080p", Some(2017)),
            ("Blade_Runner_2049_2017_1080p", "A Movie_2049_2017_1080p", None), // the last of the two counts
            ("Blade_Runner_2017.1080p", "A Movie_2017.1080p", Some(2017)),
            ("2012.2009.1080p", "A Movie.2009.1080p", Some(2009)),
            ("2001.A.Space.Odyssey.1968.1080p", "A.Movie.1968.1080p", Some(1968)),
            ("Movie.2020-2021.1080p", "A.Movie-2021.1080p", Some(2021)),
            ("Area1951.2020.1080p", "A Movie.2020.1080p", Some(2020)),
            ("Movie『2019』1080p", "A Movie『2019』1080p", Some(2019)),
            ("Movie!.2020.1080p", "A Movie.2020.1080p", Some(2020)),
            ("Name.2020.German.1080p", "A Movie.2020.German.1080p", Some(2020)),
            ("Fantastic.Beasts.2016.1080p", "A.Movie.2016.1080p", Some(2016)),
            ("Final.Destination.2000.1080p", "A.Movie.2000.1080p", Some(2000)),
            // The extension of a file goes, and what looks like one.
            ("Name.2020.1080p.WEB.h264-GRP.mkv", "A Movie.2020.1080p.WEB.h264-GRP", Some(2020)),
            ("Name.2020.1080p.WEB.h264-GRP.zip", "A Movie.2020.1080p.WEB.h264-GRP.zip", Some(2020)),
            ("Name.2020.1080p.BluRay.XviD", "A Movie.2020.1080p.BluRay", Some(2020)),
            ("Name.2020.2160p.WEB-DL.DV", "A Movie.2020.2160p.WEB-DL", Some(2020)),
            ("-Dune.2024.1080p-", "A Movie.2024.1080p", Some(2024)),
        ] {
            assert_eq!(simple_title(title).as_deref(), Some(simple), "{title}");
            assert_eq!(super::year(title), year.map(Some), "{title}");
        }
        assert_eq!(super::year("Movie.1080p.BluRay"), Some(None), "no year at all");
        // The end of the name is open here, but there is one year only.
        for (title, year) in [
            ("[Group] Dune Part Two (2024) - 05 [1080p]", Some(2024)),
            ("[Group] Dune Part Two (2024) - 05 [1920x816]", Some(2024)),
            // Radarr takes the codec out first.
            ("Matrix1999x264-10bit-DL", None),
            ("[Group] Matrix 1999x264 1080p", None),
            ("(Pack) Dune Part Two 2024 1080p", Some(2024)),
            ("www.example.com - Dune Part Two 2024 1080p", Some(2024)),
            ("Name.Special.Edition.2020.1080p", Some(2020)),
            ("Name.German.2020.1080p", None),
            ("Name.1895.1080p.German", None),
            ("[Group] Blade Runner 2049 (2017) 1080p", None),
            ("[Group] 1917 1080p", Some(1917)),
            ("2012.1080p", None),
        ] {
            assert_eq!(super::year(title), year.map(Some), "{title}");
        }
        // Names that end elsewhere, or where the versions cut differently.
        for title in [
            "Name.German.2020.1080p",
            "The.German.Doctor.2013.1080p",
            "Name.Special.Edition.2020.1080p",
            "Name.2020.Extended.2021.1080p",
            "Name.1984.Director's.Cut.1080p.2009.BluRay",
            "Name.1080p.2020.BluRay",
            "Name: The Movie 2020 1080p",
            "Name.2020.*.1080p",
            "1999.1080p",
            "[Group] Dune Part Two (2024) 1080p",
            "www.example.com - Dune Part Two 2024 1080p",
            "(Pack) Dune Part Two 2024 1080p",
            "【Site】Dune 2024 1080p",
        ] {
            assert_eq!(simple_title(title), None, "{title}");
        }
    }

    #[test]
    fn what_a_sonarr_title_format_sees() {
        let seen = |t: &str| sonarr_titles(t).map(|v| v.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(seen("Show.S01E05.1080p.WEB.DV").unwrap(), ["Show.S01E05.1080p.WEB"], "an extension to Sonarr");
        assert_eq!(seen("Show.S01E05.1080p.WEB-GRP.zip").unwrap(), ["Show.S01E05.1080p.WEB-GRP.zip"]);
        // Its substitutions take the brackets off the name and the number.
        assert_eq!(
            seen("[Group] Show [05][1080p]").unwrap(),
            ["[Group] Show [05][1080p]", "[Group]  Show  - 05 [1080p]"]
        );
        assert_eq!(seen("[组] 名字 / Name - 05 [1080p]"), None);
        assert_eq!(seen("【Group】Show - 05"), None);
    }
}
