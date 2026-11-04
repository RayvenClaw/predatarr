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
