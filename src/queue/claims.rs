//! Quality claims (docs/specs/queue-automation.md §10): what a release name made the *arr expect
//! when it grabbed the release, against what the *arr then read from the downloaded file.
//!
//! Sonarr grabs `….German.HR.WS.PDTV.XviD-…` as HDTV-720p, then refuses the file as SDTV; each
//! time a search, a download and an indexer grab are spent for nothing. A release-filter rule could
//! drop such names before the *arr sees them, but only where it is sure (release-filter spec §3). These records are the evidence for that: every
//! listed file, agreeing or not, so a marker's share of over-claiming names can be told. Nothing
//! is filtered on them. Pure: the engine and the API do the I/O.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use utoipa::ToSchema;

use super::classify::Group;
use crate::arr::ArrKind;
use crate::arr::models::{ManualImportFile, QualityDef, QualityModel, QueueRecord};
use crate::filter::quality;

/// Longest text kept per field.
const TEXT_MAX: usize = 300;
/// Longest marker kept; longer tokens are names, hashes or junk.
const MARKER_MAX: usize = 16;
/// Markers per release.
const MARKERS_MAX: usize = 24;

/// One file's claim, ready to store.
#[derive(Debug, Clone)]
pub struct NewClaim {
    pub download_id: String,
    pub file_name: String,
    pub release_title: String,
    pub indexer: Option<String>,
    pub protocol: Option<String>,
    pub release_group: Option<String>,
    pub item_kind: &'static str,
    pub arr_item_id: Option<i64>,
    pub claimed: QualityDef,
    pub parsed_quality: Option<&'static str>,
    pub file: QualityDef,
    pub verdict: &'static str,
    pub rejections: Vec<String>,
    pub arr_block: Option<&'static str>,
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(TEXT_MAX).collect::<String>().trim().to_owned()
}

fn clean(s: Option<&str>) -> Option<String> {
    s.map(clip).filter(|s| !s.is_empty())
}

fn quality_of(v: &serde_json::Value) -> Option<QualityDef> {
    let q = serde_json::from_value::<QualityModel>(v.clone()).ok()?.quality;
    let ok = !q.name.is_empty() && q.name.len() <= 64 && q.source.len() <= 64 && (0..=10_000).contains(&q.resolution);
    ok.then_some(q)
}

/// How the file compares with the name's claim. `Unknown` qualities never get here.
pub fn verdict(claimed: &QualityDef, file: &QualityDef) -> &'static str {
    use std::cmp::Ordering::*;
    match file.resolution.cmp(&claimed.resolution) {
        Less => "lower",
        Greater => "higher",
        Equal if file.name.eq_ignore_ascii_case(&claimed.name) => "agrees",
        Equal => "differs",
    }
}

/// The queue entry a listed file belongs to: the one grabbed for its movie or episode, else the
/// download's first.
fn record_for<'a>(g: &'a Group, file: &ManualImportFile) -> Option<&'a QueueRecord> {
    let movie = file.movie.as_ref().map(|m| m.id);
    let episodes: HashSet<i64> = file.episodes.iter().map(|e| e.id).collect();
    g.records
        .iter()
        .find(|r| r.movie_id.is_some_and(|m| Some(m) == movie) || r.episode_id.is_some_and(|e| episodes.contains(&e)))
        .or_else(|| g.records.first())
}

/// The claim of one listed file of download `g`, or `None` when either side has no quality the
/// *arr named (the claim and the file must both be known to compare).
pub fn claim(kind: ArrKind, g: &Group, file: &ManualImportFile, arr_block: Option<&'static str>) -> Option<NewClaim> {
    let rec = record_for(g, file)?;
    let download_id = clean(g.download_id())?;
    let release_title = clean(rec.title.as_deref())?;
    let claimed = quality_of(&rec.quality)?;
    let file_quality = quality_of(&file.quality)?;
    let file_name = clip(file.path.rsplit(['/', '\\']).next().unwrap_or(&file.path));
    if file_name.is_empty() {
        return None;
    }
    let reads = kind.main()?;
    let parsed = quality::parse(&release_title, reads);
    let (item_kind, arr_item_id) = if kind.movies() {
        ("movie", file.movie.as_ref().map(|m| m.id).or(rec.movie_id))
    } else {
        ("episode", file.episodes.first().map(|e| e.id).or(rec.episode_id))
    };
    Some(NewClaim {
        download_id,
        file_name,
        indexer: clean(rec.indexer.as_deref()),
        protocol: clean(rec.protocol.as_deref()),
        release_group: clean(file.release_group.as_deref()).or_else(|| clean(parsed.group.as_deref())),
        item_kind,
        arr_item_id: arr_item_id.filter(|id| *id > 0),
        parsed_quality: parsed.quality.map(|q| q.name(reads)),
        verdict: verdict(&claimed, &file_quality),
        claimed,
        file: file_quality,
        rejections: file.rejections.iter().take(5).map(|r| clip(&r.reason)).filter(|r| !r.is_empty()).collect(),
        arr_block,
        release_title,
    })
}

/// Is `t` (upper-cased) where a scene name's title ends: `S01E02`, `S01`, `1x02`, a year or a
/// resolution?
fn anchor(t: &str) -> bool {
    let b = t.as_bytes();
    let digits = |s: &[u8]| !s.is_empty() && s.iter().all(u8::is_ascii_digit);
    let season = b.first() == Some(&b'S') && {
        let rest = &b[1..];
        let split = rest.iter().position(|c| *c == b'E').unwrap_or(rest.len());
        digits(&rest[..split]) && (split == rest.len() || digits(&rest[split + 1..]))
    };
    let cross = t.split_once('X').is_some_and(|(a, e)| digits(a.as_bytes()) && digits(e.as_bytes()));
    let year = b.len() == 4 && digits(b) && (b"19".as_slice() == &b[..2] || b"20".as_slice() == &b[..2]);
    let resolution = matches!(t, "480P" | "576P" | "720P" | "1080P" | "1080I" | "2160P" | "4K");
    season || cross || year || resolution
}

/// The technical words of a release name: the upper-cased tokens after its title (after the
/// first episode, year or resolution token; the resolution counts as a marker itself). A name
/// without such an anchor gives none, so a show's own words never count as markers.
pub fn markers(release: &str) -> Vec<String> {
    let tokens: Vec<String> = release
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    let Some(start) = tokens.iter().position(|t| anchor(t)) else { return vec![] };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, t) in tokens.into_iter().enumerate().skip(start) {
        let episode_or_year =
            i == start && !matches!(t.as_str(), "480P" | "576P" | "720P" | "1080P" | "1080I" | "2160P" | "4K");
        if episode_or_year || t.len() > MARKER_MAX || (t.len() > 2 && t.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        if seen.insert(t.clone()) {
            out.push(t);
        }
        if out.len() == MARKERS_MAX {
            break;
        }
    }
    out
}

/// A stored claim, as the summary needs it.
#[derive(Debug, Clone)]
pub struct ClaimFacts {
    pub download_id: String,
    pub release_title: String,
    pub release_group: Option<String>,
    pub indexer: Option<String>,
    pub claimed_quality: String,
    pub file_quality: String,
    pub parsed_quality: Option<String>,
    pub verdict: String,
}

/// Files and downloads per verdict for one key (a marker, group, indexer or quality pair).
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct ClaimCount {
    pub key: String,
    /// Listed files with this key.
    pub files: u64,
    /// Distinct downloads among them.
    pub downloads: u64,
    pub agrees: u64,
    /// The file is below the resolution the name claimed: the case a filter rule would target.
    pub lower: u64,
    pub higher: u64,
    pub differs: u64,
}

impl ClaimCount {
    fn add(&mut self, verdict: &str) {
        self.files += 1;
        match verdict {
            "agrees" => self.agrees += 1,
            "lower" => self.lower += 1,
            "higher" => self.higher += 1,
            _ => self.differs += 1,
        }
    }
}

/// What the stored claims say, grouped the ways a filter rule could key on.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct ClaimSummary {
    pub total: ClaimCount,
    /// `claimed → file` qualities, e.g. `HDTV-720p → SDTV`.
    pub pairs: Vec<ClaimCount>,
    /// Release-name markers (see `markers`), most `lower` first.
    pub markers: Vec<ClaimCount>,
    pub groups: Vec<ClaimCount>,
    pub indexers: Vec<ClaimCount>,
    /// Where predatarr's own parse of the release title disagrees with the *arr's grab-time
    /// parse (`parsed → claimed`): its parser, not the name, would be wrong there.
    pub parser_disagrees: Vec<ClaimCount>,
}

/// Group `rows` by every key a rule could use. Each list keeps its `limit` largest entries, the
/// ones with the most `lower` files first, then the most files.
pub fn summarize(rows: &[ClaimFacts], limit: usize) -> ClaimSummary {
    type Tally = BTreeMap<String, (ClaimCount, HashSet<String>)>;
    fn bump(t: &mut Tally, key: String, row: &ClaimFacts) {
        let e = t.entry(key.clone()).or_insert_with(|| (ClaimCount { key, ..Default::default() }, HashSet::new()));
        e.0.add(&row.verdict);
        e.1.insert(row.download_id.clone());
    }
    fn top(t: Tally, limit: usize) -> Vec<ClaimCount> {
        let mut v: Vec<ClaimCount> = t
            .into_values()
            .map(|(mut c, d)| {
                c.downloads = d.len() as u64;
                c
            })
            .collect();
        v.sort_by(|a, b| b.lower.cmp(&a.lower).then(b.files.cmp(&a.files)).then(a.key.cmp(&b.key)));
        v.truncate(limit);
        v
    }
    let (mut total, mut pairs, mut marks, mut groups, mut indexers, mut parser) =
        (Tally::new(), Tally::new(), Tally::new(), Tally::new(), Tally::new(), Tally::new());
    for r in rows {
        bump(&mut total, "all".into(), r);
        bump(&mut pairs, format!("{} → {}", r.claimed_quality, r.file_quality), r);
        for m in markers(&r.release_title) {
            bump(&mut marks, m, r);
        }
        if let Some(g) = &r.release_group {
            bump(&mut groups, g.clone(), r);
        }
        if let Some(i) = &r.indexer {
            bump(&mut indexers, i.clone(), r);
        }
        match &r.parsed_quality {
            Some(p) if !p.eq_ignore_ascii_case(&r.claimed_quality) => {
                bump(&mut parser, format!("{p} → {}", r.claimed_quality), r)
            }
            _ => {}
        }
    }
    ClaimSummary {
        total: top(total, 1).pop().unwrap_or_else(|| ClaimCount { key: "all".into(), ..Default::default() }),
        pairs: top(pairs, limit),
        markers: top(marks, limit),
        groups: top(groups, limit),
        indexers: top(indexers, limit),
        parser_disagrees: top(parser, limit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(name: &str, resolution: i64) -> QualityDef {
        QualityDef { id: 0, name: name.into(), source: String::new(), resolution }
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict(&q("HDTV-720p", 720), &q("SDTV", 480)), "lower");
        assert_eq!(verdict(&q("WEBDL-720p", 720), &q("WEBDL-720p", 720)), "agrees");
        assert_eq!(verdict(&q("WEBDL-720p", 720), &q("HDTV-720p", 720)), "differs");
        assert_eq!(verdict(&q("SDTV", 480), &q("HDTV-720p", 720)), "higher");
    }

    #[test]
    fn markers_are_the_words_after_the_title() {
        assert_eq!(
            markers("Little.Harbour.S02E01.German.HR.WS.PDTV.XviD-TGRP"),
            ["GERMAN", "HR", "WS", "PDTV", "XVID", "TGRP"]
        );
        assert_eq!(
            markers("Der.Pate.1972.German.DL.1080p.BluRay.x264-GRP"),
            ["GERMAN", "DL", "1080P", "BLURAY", "X264", "GRP"]
        );
        // A resolution anchors too, and counts; a season pack's `S02` anchors.
        assert_eq!(markers("Show.720p.HDTV.x264"), ["720P", "HDTV", "X264"]);
        assert_eq!(markers("Show.S02.German.DL.1080p.WEB.h264-GRP")[..2], ["GERMAN", "DL"]);
        assert_eq!(markers("Show.2x05.German.PDTV"), ["GERMAN", "PDTV"]);
        // No anchor: the show's own words never count.
        assert!(markers("Some Show German PDTV").is_empty());
        assert!(markers("").is_empty());
        // Long digit runs (CRCs, sizes) and very long tokens are dropped; repeats count once.
        assert_eq!(markers("Show.S01E01.German.12345.German.ABCDEFGHIJKLMNOPQR.PDTV"), ["GERMAN", "PDTV"]);
    }

    fn fact(dl: &str, title: &str, claimed: &str, file: &str, verdict: &str) -> ClaimFacts {
        ClaimFacts {
            download_id: dl.into(),
            release_title: title.into(),
            release_group: Some("TGRP".into()),
            indexer: Some("Usenet".into()),
            claimed_quality: claimed.into(),
            file_quality: file.into(),
            parsed_quality: Some("SDTV".into()),
            verdict: verdict.into(),
        }
    }

    #[test]
    fn summary_counts_files_and_downloads_per_key() {
        let rows = vec![
            fact("a", "Show.S01E01.German.HR.WS.PDTV.XviD-TGRP", "HDTV-720p", "SDTV", "lower"),
            fact("a", "Show.S01E01.German.HR.WS.PDTV.XviD-TGRP", "HDTV-720p", "SDTV", "lower"),
            fact("b", "Show.S01E02.German.WS.PDTV.XviD-TGRP", "SDTV", "SDTV", "agrees"),
            fact("c", "Show.S01E03.German.DL.720p.WEB.h264-X", "WEBDL-720p", "WEBDL-480p", "lower"),
        ];
        let s = summarize(&rows, 10);
        assert_eq!((s.total.files, s.total.downloads, s.total.lower, s.total.agrees), (4, 3, 3, 1));
        let get = |list: &[ClaimCount], k: &str| list.iter().find(|c| c.key == k).cloned().unwrap();
        let hr = get(&s.markers, "HR");
        assert_eq!((hr.files, hr.downloads, hr.lower, hr.agrees), (2, 1, 2, 0));
        let pdtv = get(&s.markers, "PDTV");
        assert_eq!((pdtv.files, pdtv.downloads, pdtv.lower, pdtv.agrees), (3, 2, 2, 1));
        assert_eq!(s.markers[0].key, "GERMAN", "most lower first");
        assert_eq!(get(&s.pairs, "HDTV-720p → SDTV").downloads, 1);
        assert_eq!(get(&s.groups, "TGRP").files, 4);
        // predatarr read SDTV where the *arr read HDTV-720p (and WEBDL-720p).
        assert_eq!(get(&s.parser_disagrees, "SDTV → HDTV-720p").files, 2);
        assert_eq!(summarize(&rows, 1).markers.len(), 1);
        assert_eq!(summarize(&[], 5).total.files, 0);
    }
}
