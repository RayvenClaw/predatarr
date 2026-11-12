//! Upgrade loops: an item the *arr grabbed and imported again and again while it still violates its
//! target. After `loop_imports` such imports the hunt stops searching it (state `looping`) for
//! `loop_retry_after`, and the item says why, from the imports on record: what they still lacked,
//! which group and indexer they came from, and what to look at.

use serde::Serialize;
use utoipa::ToSchema;

use crate::db::outcomes::NoFix;
use crate::lang::Lang;
use crate::rules::kinds;

/// Imports listed with an item; the count covers them all.
pub const SHOWN: i64 = 20;

/// An item's imports without a fix, and whether they took it out of the hunt.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct UpgradeLoop {
    /// Imports without a fix that count towards a loop (since the finding opened, or the last
    /// retry or reset).
    pub imports: i64,
    /// The instance's `loop_imports`: this many make a loop (0 = loops are never flagged).
    pub threshold: u32,
    /// When the item was taken out of the hunt as a loop; `None` while it is not looping.
    pub looped_at: Option<i64>,
    /// When it is hunted again; `None` when it is not looping or `loop_retry_after` is 0 (never).
    pub retry_at: Option<i64>,
    /// What the imports have in common, in one sentence.
    pub summary: String,
    /// What to look at to end the loop, when the imports point at something.
    pub advice: Option<String>,
    /// The newest imports, newest first (at most 20).
    pub grabs: Vec<LoopImport>,
    /// Groups left out for the title because of this loop and still in force.
    pub blocked: Vec<BlockedGroup>,
}

/// A group left out for the title after the loop (indexer-proxy spec §5.10).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct BlockedGroup {
    pub id: i64,
    pub release_group: String,
    /// Unix seconds: when the group is let through again.
    pub expires_at: i64,
}

/// The group most of `grabs` came from, lower case, and how many: at least two imports and more than
/// half of them. `None` when the imports name no group that clearly.
pub fn blocked_group(grabs: &[NoFix]) -> Option<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for g in grabs.iter().filter_map(|g| g.release_group.as_deref()).map(str::trim) {
        if g.is_empty() || g.len() > 64 {
            continue;
        }
        let lc = g.to_lowercase();
        match counts.iter_mut().find(|(k, _)| *k == lc) {
            Some(e) => e.1 += 1,
            None => counts.push((lc, 1)),
        }
    }
    let (group, n) = counts.into_iter().max_by_key(|(_, n)| *n)?;
    (n >= 2 && n * 2 > grabs.len()).then_some((group, n))
}

/// How long an import without a fix keeps its release from being offered again (indexer-proxy §5.12).
pub const UNFIXING_SECS: i64 = 90 * 86_400;

/// How long a download removed as no upgrade keeps its release from being offered again (§5.12).
pub const REMOVED_SECS: i64 = 30 * 86_400;

/// A release name as two answers are compared by it: its letters and digits, lower case. `None`
/// for a name too short to stand for one release, or too long to be one.
pub fn release_key(name: &str) -> Option<String> {
    if name.len() > 512 {
        return None;
    }
    let key: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    (key.chars().count() >= 16).then_some(key)
}

/// Words that make a series release more than one episode, whatever else it says.
const PACK_WORDS: [&str; 8] = ["batch", "complete", "season", "seasons", "staffel", "saison", "collection", "boxset"];

/// The runs of at most four ASCII digits in `s`, as (start, end) byte offsets.
fn short_numbers(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i - start <= 4 {
                out.push((start, i));
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_sep(c: u8) -> bool {
    matches!(c, b' ' | b'.' | b'_')
}

/// A range of numbers (`01-12`, `01 ~ 24`): a first number that does not hang on a word or a
/// version (`AAC2.0-12`), a dash or tilde, and a higher number that ends there.
fn has_number_range(s: &str) -> bool {
    let b = s.as_bytes();
    short_numbers(s).windows(2).any(|w| {
        let (a, z) = (w[0], w[1]);
        let between = s[a.1..z.0].trim_matches(' ');
        (between == "-" || between == "~")
            && (a.0 == 0 || !(b[a.0 - 1].is_ascii_alphanumeric() || b[a.0 - 1] == b'.'))
            && (z.1 == b.len() || !b[z.1].is_ascii_alphanumeric())
            && s[a.0..a.1].parse::<u32>().ok() < s[z.0..z.1].parse::<u32>().ok()
    })
}

/// Where a release's title stands: behind its leading `[group]` and `(…)` tags, up to the next one.
fn title_span(s: &str) -> (usize, usize) {
    let mut head = 0;
    loop {
        let rest = &s[head..];
        let trimmed = rest.trim_start_matches([' ', '.', '_', '-']);
        let close = match trimmed.chars().next() {
            Some('[') => ']',
            Some('(') => ')',
            _ => break,
        };
        match trimmed.find(close) {
            Some(end) => head += rest.len() - trimmed.len() + end + 1,
            None => break,
        }
    }
    (head, s[head..].find(['[', '(']).map_or(s.len(), |i| head + i))
}

/// An anime-style episode number: a number of its own in the title, not a year, that closes it
/// before the first tag (`Title 05 [1080p]`, `Title-21.[BD]`, `Title S4 - 02 (1080p)`,
/// `- 07v2 [720p]`) or stands behind a free dash (`Title - 348 - Episode name`).
fn has_episode_number(s: &str) -> bool {
    let b = s.as_bytes();
    let (head, tail) = title_span(s);
    short_numbers(s).into_iter().filter(|r| r.0 >= head && r.0 < tail).any(|(start, mut end)| {
        let digits = &s[start..end];
        if digits.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")) {
            return false;
        }
        // A second version of the episode.
        if end + 1 < b.len() && b[end] == b'v' && b[end + 1].is_ascii_digit() {
            end += 2;
        }
        if end < b.len() && !is_sep(b[end]) && !matches!(b[end], b'[' | b'(') {
            return false;
        }
        let mut before = start;
        while before > head && is_sep(b[before - 1]) {
            before -= 1;
        }
        let dash = before > head && b[before - 1] == b'-';
        // Glued to a word (`x264`, `S4`), or the title's first word.
        if (before == start && !dash) || before == head {
            return false;
        }
        let mut after = end;
        while after < b.len() && is_sep(b[after]) {
            after += 1;
        }
        let closes_title = after >= tail;
        let free_dash = dash && before >= 2 && (is_sep(b[before - 2]) || matches!(b[before - 2], b']' | b')'));
        closes_title || (free_dash && is_sep(b[end]))
    })
}

/// Whether a series release is for one episode, read leniently. Nothing may say season, batch or
/// a range of numbers; then the filter's own reader decides where it is sure of an episode, and
/// else the manual search's reader or an anime-style number must find one.
fn one_episode(release: &str) -> bool {
    let lower = release.to_lowercase();
    if lower.split(|c: char| !c.is_alphanumeric()).any(|w| PACK_WORDS.contains(&w)) || has_number_range(release) {
        return false;
    }
    match crate::filter::facts::episodes(release) {
        Some(e) if !e.full_season => e.numbers.len() == 1,
        // `Title S4 - 02 (1080p)` reads as a season to it.
        Some(_) => has_episode_number(release),
        None => {
            let read = crate::indexers::relinfo::parse(release);
            has_episode_number(release) || read.episode.is_some() && !read.season_pack
        }
    }
}

/// The key of a release that an import without a fix rules out: a movie's always, a series' only
/// when the name is for one episode. A season pack, several episodes or a name without an episode
/// to read may still bring other episodes, so it is never left out.
pub fn unfixing_key(item_kind: &str, release: &str) -> Option<String> {
    (item_kind == "movie" || one_episode(release)).then(|| release_key(release)).flatten()
}

/// Whether a release name reads as a whole disc rather than a video file: it says so (`BDMV`,
/// `ISO`, `BD50`, `COMPLETE` beside Blu-ray), or it names a Blu-ray with the disc's own codec
/// (`AVC`, `VC-1`, `MPEG-2`, `HEVC`, `MVC`) and nothing that makes it an encode or a remux. The
/// *arr reads such names as an ordinary Blu-ray quality when they also say German, and then finds
/// no file it could import in the download.
pub fn names_a_disc(release: &str) -> bool {
    let lower = release.to_lowercase();
    let compact: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let word = |w: &str| words.contains(&w);
    let pair = |a: &str, b: &str| words.windows(2).any(|w| w[0] == a && w[1] == b);
    let bluray = word("bluray") || pair("blu", "ray") || word("hddvd") || pair("hd", "dvd");
    if word("bdmv") || word("iso") || ["bd25", "bd50", "bd66", "bd100"].iter().any(|w| word(w)) {
        return true;
    }
    if !bluray {
        return false;
    }
    if word("complete") {
        return true;
    }
    let made = ["remux", "x264", "x265", "h264", "h265", "bdrip", "brrip", "xvid", "divx", "av1"];
    let disc_codec = word("avc")
        || word("hevc")
        || word("mvc")
        || word("vc1")
        || pair("vc", "1")
        || word("mpeg2")
        || pair("mpeg", "2");
    disc_codec && !made.iter().any(|m| compact.contains(m)) && !word("mkv")
}

/// One import that did not fix the item.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct LoopImport {
    pub release: Option<String>,
    pub release_group: Option<String>,
    pub indexer: String,
    pub grabbed_at: i64,
    pub imported_at: i64,
    /// What the item still lacked after it: `missing`, `quality`, `audio`, `subtitle`.
    pub kinds: Vec<&'static str>,
    /// Audio languages of the imported file (ISO 639-2); `None` when the *arr had no mediaInfo.
    pub audio: Option<Vec<String>>,
}

impl From<&NoFix> for LoopImport {
    fn from(g: &NoFix) -> Self {
        Self {
            release: g.release.clone(),
            release_group: g.release_group.clone(),
            indexer: g.indexer.clone(),
            grabbed_at: g.grabbed_at,
            imported_at: g.finished_at,
            kinds: g.kinds.map_or_else(Vec::new, |k| kinds::names(k as u8)),
            audio: g.audio.as_deref().map(|a| a.split(',').filter(|c| !c.is_empty()).map(str::to_owned).collect()),
        }
    }
}

/// What the target wants, to name it: audio and subtitle languages.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub audio: Vec<Lang>,
    pub subtitles: Vec<Lang>,
}

/// "German", "German or English".
fn either(langs: &[Lang]) -> Option<String> {
    let names: Vec<&str> = langs.iter().map(Lang::name).collect();
    match names.as_slice() {
        [] => None,
        [one] => Some((*one).to_owned()),
        [init @ .., last] => Some(format!("{} or {last}", init.join(", "))),
    }
}

/// Language names of a stored code list ("eng,jpn" → "English + Japanese").
fn audio_names(codes: &str) -> String {
    let names: Vec<&str> =
        codes.split(',').filter(|c| !c.is_empty()).map(|c| Lang::parse(c).map_or(c, |l| l.name())).collect();
    if names.is_empty() { "no tagged language".to_owned() } else { names.join(" + ") }
}

/// What a violation kind lacked, for "still lacked …".
fn lacked(kind: u8, wanted: &Wanted) -> String {
    match kind {
        kinds::AUDIO => either(&wanted.audio).map_or_else(|| "the wanted audio".to_owned(), |l| format!("{l} audio")),
        kinds::SUBTITLE => {
            either(&wanted.subtitles).map_or_else(|| "the wanted subtitles".to_owned(), |l| format!("{l} subtitles"))
        }
        kinds::QUALITY => "the wanted quality".to_owned(),
        _ => "a file".to_owned(),
    }
}

const ORDER: [u8; 4] = [kinds::AUDIO, kinds::SUBTITLE, kinds::QUALITY, kinds::MISSING];

/// The value most of `values` share and how many share it; ties go to the newest.
fn most_common<'a>(values: impl Iterator<Item = &'a str>) -> Option<(&'a str, usize)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for v in values {
        match counts.iter_mut().find(|(k, _)| *k == v) {
            Some((_, n)) => *n += 1,
            None => counts.push((v, 1)),
        }
    }
    counts.into_iter().rev().max_by_key(|&(_, n)| n)
}

/// "all from the group X" (every import), "2 from the group X" (more than one), or nothing.
fn shared(values: Vec<Option<&str>>, complete: bool, what: &str) -> Option<String> {
    let total = values.len();
    let (value, n) = most_common(values.into_iter().flatten())?;
    if n < 2 {
        None
    } else if n == total && complete {
        Some(format!("all {what} {value}"))
    } else {
        Some(format!("{n} {what} {value}"))
    }
}

/// One sentence on what `grabs` (the newest of `total` imports) have in common, and what to look
/// at to end the loop.
pub fn explain(grabs: &[NoFix], total: i64, wanted: &Wanted) -> (String, Option<String>) {
    // Name only the wanted audio languages none of the imported files had: a French file of a target
    // that takes German audio, or French audio with German subtitles, lacked German audio.
    let had: Vec<Lang> =
        grabs.iter().filter_map(|g| g.audio.as_deref()).flat_map(|a| a.split(',')).filter_map(Lang::parse).collect();
    let narrowed = Wanted {
        audio: wanted.audio.iter().copied().filter(|l| !had.contains(l)).collect(),
        subtitles: wanted.subtitles.clone(),
    };
    let wanted = if narrowed.audio.is_empty() { wanted } else { &narrowed };
    let head =
        if total == 1 { "1 import did not fix it".to_owned() } else { format!("{total} imports did not fix it") };
    if grabs.is_empty() {
        return (format!("{head}."), None);
    }
    let complete = grabs.len() as i64 == total;
    let known: Vec<u8> = grabs.iter().filter_map(|g| g.kinds).map(|k| k as u8).collect();
    let common = if known.is_empty() || !complete { 0 } else { known.iter().fold(0xff, |acc, k| acc & k) };
    let mut parts: Vec<String> = Vec::new();

    if common != 0 {
        let each = if grabs.len() == 1 { "it" } else { "each" };
        let what: Vec<String> = ORDER.iter().filter(|&&k| common & k != 0).map(|&k| lacked(k, wanted)).collect();
        let mut clause = format!("{each} still lacked {}", what.join(" and "));
        let audios: Vec<&str> = grabs.iter().filter_map(|g| g.audio.as_deref()).collect();
        if common & kinds::AUDIO != 0 && !audios.is_empty() {
            let mut sets: Vec<String> = audios.iter().map(|a| audio_names(a)).collect();
            sets.dedup();
            let noun = if audios.len() == 1 { "the file had" } else { "the files had" };
            clause.push_str(&format!(" ({noun} {} audio)", sets.join("; ")));
        }
        parts.push(clause);
    } else if !known.is_empty() {
        let counted: Vec<String> = ORDER
            .iter()
            .filter_map(|&k| {
                let n = known.iter().filter(|&&g| g & k != 0).count();
                (n > 0).then(|| format!("{n} lacked {}", lacked(k, wanted)))
            })
            .collect();
        parts.push(counted.join(", "));
    }
    let group = shared(grabs.iter().map(|g| g.release_group.as_deref()).collect(), complete, "from the group");
    parts.extend(group.clone());
    parts.extend(shared(grabs.iter().map(|g| Some(g.indexer.as_str())).collect(), complete, "via"));
    let summary = format!("{head}: {}.", parts.join(", "));

    let lang = either(&wanted.audio).unwrap_or_else(|| "the wanted".to_owned());
    let top_group = most_common(grabs.iter().filter_map(|g| g.release_group.as_deref())).filter(|&(_, n)| n >= 2);
    let advice = if let (Some((g, _)), true) = (top_group, common & kinds::AUDIO != 0) {
        Some(format!(
            "Releases from {g} keep arriving without {lang} audio: give the group a negative score with a custom \
             format in the *arr, or check how its releases are named."
        ))
    } else if common & kinds::AUDIO != 0 {
        Some(format!(
            "The *arr keeps taking releases that lack {lang} audio: check that a custom format scores {lang} audio \
             in the item's quality profile and that no other format outscores it (Instance → Settings → Language \
             formats can do this)."
        ))
    } else if common & kinds::SUBTITLE != 0 {
        Some(
            "Imports keep lacking the wanted subtitles: let Bazarr fetch them instead of searching for a new file \
             (Instance → Settings → Subtitle fixes)."
                .to_owned(),
        )
    } else if common & kinds::QUALITY != 0 {
        Some(
            "Imports keep missing the wanted quality: compare the quality profile's cutoff with the target's \
             minimum resolution."
                .to_owned(),
        )
    } else {
        None
    };
    (summary, advice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grab(group: Option<&str>, indexer: &str, kinds: Option<u8>, audio: Option<&str>) -> NoFix {
        NoFix {
            release: group.map(|g| format!("Movie.2020.German.DL.1080p.WEB.x264-{g}")),
            release_group: group.map(str::to_owned),
            indexer: indexer.to_owned(),
            grabbed_at: 1,
            finished_at: 2,
            kinds: kinds.map(i64::from),
            audio: audio.map(str::to_owned),
        }
    }

    #[test]
    fn a_release_is_ruled_out_by_name_only_when_it_is_for_one_item() {
        let key = |n: &str| unfixing_key("episode", n);
        // The shapes of names that may be imported again and again for the same episode.
        for name in [
            "Nightferry.S01E01.Eng.Ger.Sub.AAC.1080p.WebDL.h264-grp",
            "SOME SHOW NAME S01E02 1080p AMZN WEB-DL DDP2.0 H.264 (English-Sub)",
            "[SomeGroup]12moons.-.05.[1280x720.BD.H264].[A608697F]",
            "Long Voyage - 348 - Out of the Sky! The Man Who Hums! [1080p][x264][AAC][Eng-Sub]-grp1",
            "[Some-raws] 16bit-Story Another Layer - 13 END [1080p] [ENG]",
            "[Group] Some Long Anime Title - 07v2 [720p]",
            "[SomeSubs] Aru Hi no Monogatari no Hanashi - 12 (1080p) [4B7CB114]",
            "[SomeSubs] Aru Hi no Monogatari Tabi S4 - 02 (1080p) [6271634C]",
            "[Some-raws].Aru.Hi.no.Monogatari.S3.-.07.[1080p.CR.WEBRip.HEVC.AAC][MultiSub][A658EBBB]",
            "[Somebody] Arumonogatari 03  [1080p][AV1 10 bit][Eng Sub][Opus]",
            "My Neighbour, My Writer 01 (BDRip 1920x1080 HEVC FLAC Rus + Jap + Eng)",
            "[Some-raws].Long.Voyage-1161.[1080p.CR.WEB-DL.AVC.AAC][2013AF1C]",
            "[some-rips] Isekai Story Magician 05 [ENG] (BDRip 1920x1080 10bit HEVC FLAC)[0F4C6036]",
        ] {
            assert!(key(name).is_some(), "{name}");
        }
        // Punctuation and case do not make another release; a PROPER does.
        assert_eq!(
            key("Nightferry.S01E01.Eng.Ger.Sub.AAC.1080p.WebDL.h264-grp"),
            key("nightferry s01e01 eng ger sub aac 1080p webdl h264 grp")
        );
        assert_ne!(key("Nightferry.S01E01.1080p.WebDL.h264-grp"), key("Nightferry.S01E01.PROPER.1080p.WebDL.h264-grp"));
        // A pack or several episodes may bring others; a name without an episode is not judged.
        for name in [
            "Nightferry.S01.German.DL.1080p.WebDL.h264-grp",
            "Nightferry.S01E01E02.German.DL.1080p.WebDL.h264-grp",
            "Nightferry German 1080p WebDL h264",
            "Nightferry.2024.German.1080p.WebDL.h264-grp",
            "[Grp] Aru Hi no Monogatari no Hanashi wa Nagai (Season 01) [BD 1080p][HEVC x265 10bit]",
            "[SomeSubs].Aru.Hi.no.-.The.Story.S5.[01-12].[1080p].[Batch]-xpost",
            "[Some-raws].Paper.Wing-Kite.Girls.Story.Season.2-16.[1080p].[ENG]",
            "[Group] Some Long Anime Title - 01-12 [1080p]",
            "[Group] Some Long Anime Title - 01 ~ 24 [BD 1080p]",
            "[abc].Aru.Hi.no.Hanashi.S2.[BD.1080p.FLAC]",
            "[abc] Aru Hi no Hanashi (2024) S01 (BD 1080p H265 10-bit Opus) [Japanese]",
            "Some.Show.Name.S02.UNCENSORED.English.Hardsub.1080p.WEB.x264.AAC.-.ABC-Group.[Some]-xpost",
            "Some.Daily.Show.2026-11-11.1080p.WEB.h264-GRP",
        ] {
            assert_eq!(key(name), None, "{name}");
        }
        // A movie's release is one item's by nature; a name too short or too long stands for nothing.
        assert!(unfixing_key("movie", "The.Godfather.1972.German.DL.1080p.BluRay.x264-GRP").is_some());
        assert_eq!(unfixing_key("movie", "Dark.2017"), None);
        assert_eq!(unfixing_key("movie", &"a".repeat(513)), None);
        assert_eq!(release_key("Übermäßig.Schöner.Film.2020"), Some("übermäßigschönerfilm2020".to_owned()));
    }

    #[test]
    fn a_whole_disc_is_told_from_a_video_file_by_its_name() {
        // The shapes of downloads the *arr found no file to import in.
        for name in [
            "Some.Film.2004.German.DL.1080p.BluRay.AVC-GRP",
            "Some.Film.2022.German.DL.2160p.UHD.BluRay.HEVC-GRP",
            "Some.Film.2005.German.DL.1080p.BluRay.MPEG2-GRP",
            "Some.Film.1986.German.DL.1080p.Blu-ray.VC-1-GRP",
            "Some.Film.2010.COMPLETE.BLURAY-GRP",
            "Some.Film.2010.1080p.BDMV.DTS-HD-GRP",
            "Some Film 2010 BD50 ISO",
        ] {
            assert!(names_a_disc(name), "{name}");
        }
        for name in [
            "Some.Film.2011.German.DTS-HD.DL.1080p.BluRay.AVC.REMUX-GRP",
            "Some.Film.2004.German.DL.1080p.BluRay.x264-GRP",
            "Some.Film.2004.German.DL.1080p.BluRay.H.264-GRP",
            "Some.Film.2022.2160p.UHD.BluRay.x265.HEVC-GRP",
            "Some.Show.S01E01.1080p.WEB.H264-GRP",
            "Some.Show.S01E01.German.1080p.WEB.AVC-GRP",
            "Some.Film.2004.German.DL.1080p.BluRay-GRP",
            "Some.Film.The.Complete.Story.2004.1080p.WEB.x264-GRP",
        ] {
            assert!(!names_a_disc(name), "{name}");
        }
    }

    #[test]
    fn the_blocked_group_is_the_one_most_imports_share() {
        let g = |group: Option<&str>| grab(group, "NZBdemo", Some(kinds::AUDIO), None);
        let flux = vec![g(Some("FLUX")), g(Some("flux")), g(Some(" FLUX "))];
        assert_eq!(blocked_group(&flux), Some(("flux".to_owned(), 3)), "case and spaces do not matter");
        // Two of three, still more than half.
        assert_eq!(blocked_group(&[g(Some("FLUX")), g(Some("FLUX")), g(Some("OTHER"))]), Some(("flux".to_owned(), 2)));
        // Two of four is not more than half; one is not a pattern; unnamed imports name nothing.
        assert_eq!(blocked_group(&[g(Some("A")), g(Some("A")), g(Some("B")), g(Some("C"))]), None);
        assert_eq!(blocked_group(&[g(Some("A"))]), None);
        assert_eq!(blocked_group(&[g(None), g(None)]), None);
        assert_eq!(
            blocked_group(&[g(Some(&"x".repeat(65))), g(Some(&"x".repeat(65)))]),
            None,
            "an absurd group is no group"
        );
        assert_eq!(blocked_group(&[]), None);
    }

    fn german() -> Wanted {
        Wanted { audio: vec![Lang::parse("deu").unwrap()], subtitles: vec![] }
    }

    #[test]
    fn three_imports_of_one_group_without_german_audio() {
        let grabs: Vec<NoFix> =
            (0..3).map(|_| grab(Some("FLUX"), "NZBdemo", Some(kinds::AUDIO), Some("eng"))).collect();
        let (summary, advice) = explain(&grabs, 3, &german());
        assert_eq!(
            summary,
            "3 imports did not fix it: each still lacked German audio (the files had English audio), \
             all from the group FLUX, all via NZBdemo."
        );
        assert!(advice.unwrap().starts_with("Releases from FLUX keep arriving without German audio"));
    }

    #[test]
    fn mixed_imports_are_counted_per_kind() {
        let grabs = vec![
            grab(Some("A"), "x", Some(kinds::AUDIO), Some("eng,jpn")),
            grab(Some("B"), "y", Some(kinds::QUALITY), Some("deu")),
            grab(None, "x", Some(kinds::AUDIO | kinds::QUALITY), None),
        ];
        let (summary, advice) = explain(&grabs, 3, &german());
        assert_eq!(summary, "3 imports did not fix it: 2 lacked German audio, 2 lacked the wanted quality, 2 via x.");
        assert_eq!(advice, None);
    }

    #[test]
    fn a_common_language_problem_without_a_shared_group_points_at_the_formats() {
        let grabs = vec![
            grab(Some("A"), "x", Some(kinds::AUDIO), Some("eng")),
            grab(Some("B"), "y", Some(kinds::AUDIO), Some("eng,jpn")),
        ];
        let (summary, advice) = explain(&grabs, 2, &german());
        assert_eq!(
            summary,
            "2 imports did not fix it: each still lacked German audio (the files had English; English + Japanese audio)."
        );
        assert!(advice.unwrap().contains("custom format scores German audio"));
    }

    #[test]
    fn only_the_wanted_languages_the_files_lacked_are_named() {
        let wanted =
            Wanted { audio: vec![Lang::parse("deu").unwrap(), Lang::parse("fra").unwrap()], subtitles: vec![] };
        let grabs = vec![grab(None, "x", Some(kinds::AUDIO), Some("fre"))];
        assert_eq!(
            explain(&grabs, 1, &wanted).0,
            "1 import did not fix it: it still lacked German audio (the file had French audio)."
        );
        let unknown = vec![grab(None, "x", Some(kinds::AUDIO), None)];
        assert_eq!(explain(&unknown, 1, &wanted).0, "1 import did not fix it: it still lacked German or French audio.");
    }

    #[test]
    fn older_imports_beyond_the_list_keep_claims_partial() {
        let grabs: Vec<NoFix> = (0..2).map(|_| grab(Some("G"), "x", Some(kinds::AUDIO), None)).collect();
        let (summary, _) = explain(&grabs, 5, &german());
        assert_eq!(summary, "5 imports did not fix it: 2 lacked German audio, 2 from the group G, 2 via x.");
        assert_eq!(explain(&[], 1, &german()).0, "1 import did not fix it.");
    }
}
