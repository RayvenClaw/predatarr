//! Which audio languages a Usenet release really holds, before the *arr gets it (indexer-proxy spec
//! §5.8.1): the first bytes of its video are read from Usenet and the languages its audio tracks
//! declare are listed.
//!
//! Only what is certain counts. A container other than Matroska and MP4, an archive that is
//! compressed, encrypted or not RAR, an article that cannot be had, a track without a language: the
//! answer is "not known" and the release goes through. Nothing here takes a release's name.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::lang::{Lang, Track, parse_track_list};
use crate::remux::{mkv, mp4};
use crate::usenet::fetch::Fetcher;
use crate::usenet::nzb::{Nzb, NzbFile};
use crate::usenet::pool::Dialer;
use crate::vfs::detect::{self, Kind};
use crate::vfs::rar;
use crate::vfs::read::{Composite, Extent, ReadAt};
use crate::vfs::release::{PostedHead, open_posted, skipped_by_name};

/// The *arr waits on the HTTP answer, after the completeness check: what is not read by then is not
/// known, and the release goes through.
pub const BUDGET: Duration = Duration::from_secs(10);
/// Videos of a pack that are read.
const PACK_FILES: usize = 3;
/// Files tried when no name says which one the video starts in.
const BLIND_TRIES: usize = 4;
/// How long what a release holds is remembered. It never changes, but its link does.
const REMEMBER_SECS: i64 = 24 * 3600;
const REMEMBER_MAX: usize = 5_000;

/// The audio tracks of each video that was read.
pub type Heard = Vec<Vec<Track>>;

fn is_video_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [".mkv", ".mp4", ".m4v", ".webm"].iter().any(|e| n.ends_with(e))
}

/// The posted files the videos start in, by their names, and how many of them have to be read. Files
/// named as a sample are left out: they say nothing about the release.
fn starts(nzb: &Nzb, pack: bool) -> (Vec<&NzbFile>, usize) {
    let named = |f: &NzbFile| f.name_from_subject().unwrap_or_default().to_ascii_lowercase();
    let files: Vec<&NzbFile> =
        nzb.files.iter().filter(|f| !skipped_by_name(f) && !named(f).contains("sample")).collect();
    let mut videos: Vec<&NzbFile> = files.iter().copied().filter(|f| is_video_name(&named(f))).collect();
    if videos.is_empty() {
        // The first volume of each RAR set: `x.rar`, or `x.part01.rar`.
        let rank = |f: &NzbFile| detect::rar_volume_rank(&named(f));
        if let Some(first) = files.iter().filter_map(|f| rank(f)).min() {
            videos = files.iter().copied().filter(|f| rank(f) == Some(first)).collect();
        }
    }
    if videos.is_empty() && pack {
        // Which files the episodes start in cannot be told.
        return (Vec::new(), 1);
    }
    if videos.is_empty() {
        // Names that say nothing: the first files are tried until one starts a video.
        return (files.into_iter().take(BLIND_TRIES).collect(), 1);
    }
    if !pack {
        videos.sort_by_key(|f| std::cmp::Reverse(f.encoded_bytes()));
        videos.truncate(1);
        return (videos, 1);
    }
    videos.sort_by_key(|f| named(f));
    let last = videos.len().saturating_sub(1);
    let steps = PACK_FILES.saturating_sub(1);
    let mut picked: Vec<usize> = (0..PACK_FILES).filter_map(|i| i.saturating_mul(last).checked_div(steps)).collect();
    picked.dedup();
    let chosen: Vec<&NzbFile> = picked.into_iter().filter_map(|i| videos.get(i).copied()).collect();
    let need = chosen.len();
    (chosen, need)
}

/// The video that starts in this posted file: the file itself, or the largest stored file of a first
/// RAR volume, as far as that volume holds it.
async fn video_of(p: &PostedHead) -> Option<(Kind, Arc<dyn ReadAt>)> {
    match p.kind {
        Kind::Ebml | Kind::Mp4 => Some((p.kind, Arc::clone(&p.file))),
        Kind::Rar => {
            let volume = rar::read_volume(p.file.as_ref()).await.ok()?;
            let inner = volume.files.iter().max_by_key(|f| f.unpacked)?;
            if !inner.stored || inner.encrypted || inner.split_before {
                return None;
            }
            let piece = Extent { source: Arc::clone(&p.file), start: inner.data_off, len: inner.data_len };
            let file: Arc<dyn ReadAt> = Arc::new(Composite::new(vec![piece]).ok()?);
            let mut head = [0u8; 1024];
            let got = file.read_at(0, &mut head).await.ok()?;
            let kind = detect::sniff(head.get(..got).unwrap_or_default());
            matches!(kind, Kind::Ebml | Kind::Mp4).then_some((kind, file))
        }
        _ => None,
    }
}

/// The audio tracks of a video, or `None` unless every one of them declares its language. A track
/// whose name says another language than its tag counts as both: which one is wrong cannot be told.
async fn tracks_of(kind: Kind, src: &dyn ReadAt) -> Option<Vec<Track>> {
    let declared: Vec<(Option<String>, String)> = match kind {
        Kind::Ebml => mkv::audio_languages(src).await.ok()?,
        Kind::Mp4 => {
            let file = mp4::open(src).await.ok()?;
            let audio = file.tracks.into_iter().filter(|t| &t.handler == b"soun");
            audio.map(|t| (Some(t.language), String::new())).collect()
        }
        _ => return None,
    };
    let mut out = Vec::new();
    for (tag, name) in declared {
        let tracks = parse_track_list(&tag?.replace('/', " "));
        if tracks.iter().any(|t| t.lang.is_none()) {
            return None;
        }
        out.extend(tracks);
        let words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3);
        out.extend(words.filter(|w| Lang::parse(w).is_some()).flat_map(parse_track_list));
    }
    (!out.is_empty()).then_some(out)
}

/// What the videos of `nzb` hold, read within `budget`; `None` when it cannot be told for sure.
/// `pack`: the release is several episodes, so a few of its videos are read, and all have to be
/// readable.
pub async fn listen<D: Dialer>(fetcher: &Arc<Fetcher<D>>, nzb: &Nzb, pack: bool, budget: Duration) -> Option<Heard> {
    let work = async {
        let (files, need) = starts(nzb, pack);
        let mut heard = Heard::new();
        for f in files {
            let Some(posted) = open_posted(fetcher, f).await else { continue };
            let Some((kind, video)) = video_of(&posted).await else { continue };
            let tracks = tracks_of(kind, video.as_ref()).await;
            // A lost article reads as zeros, which could hide a track or a language.
            if posted.gaps.bytes.load(Ordering::Relaxed) > 0 {
                return None;
            }
            heard.push(tracks?);
            if heard.len() >= need {
                return Some(heard);
            }
        }
        None
    };
    tokio::time::timeout(budget, work).await.ok().flatten()
}

/// What releases were found to hold, by release file (the file cache's key).
#[derive(Default)]
pub struct Memory {
    map: Mutex<HashMap<[u8; 32], (i64, Heard)>>,
}

impl Memory {
    pub fn get(&self, key: &[u8; 32], now: i64) -> Option<Heard> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        map.get(key).filter(|(until, _)| *until > now).map(|(_, h)| h.clone())
    }

    pub fn put(&self, key: [u8; 32], heard: Heard, now: i64) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= REMEMBER_MAX {
            map.retain(|_, (until, _)| *until > now);
            // Still full: start over. A release looked at again costs a few articles.
            if map.len() >= REMEMBER_MAX {
                map.clear();
            }
        }
        map.insert(key, (now.saturating_add(REMEMBER_SECS), heard));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::remux::fixtures::H264;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::{Piece5, piece, post_file, volume5};

    const PART: usize = 4096;

    fn fetcher(s: &Arc<MockServer>) -> Arc<Fetcher<MockDialer>> {
        let pool = Pool::new(MockDialer::new(s), PoolConfig::new(4));
        let cfg = FetchConfig {
            attempts: 1,
            backoff: Duration::from_millis(5),
            wait: Duration::from_millis(50),
            cache_bytes: 8 << 20,
        };
        Fetcher::new(vec![ProviderSlot { name: "p".into(), pool }], cfg)
    }

    /// The fixture film (audio `eng` and `deu`) with its `deu` tag replaced.
    fn film(second: &[u8; 3]) -> Vec<u8> {
        let mut b = H264.to_vec();
        let at = b.windows(3).position(|w| w == b"deu").unwrap();
        b[at..at + 3].copy_from_slice(second);
        b
    }

    fn langs(h: &Heard) -> Vec<Vec<String>> {
        h.iter().map(|v| v.iter().filter_map(|t| t.lang).map(|l| l.to_string()).collect()).collect()
    }

    async fn hear(s: &Arc<MockServer>, files: Vec<NzbFile>, pack: bool) -> Option<Heard> {
        listen(&fetcher(s), &Nzb::new(files), pack, Duration::from_secs(20)).await
    }

    #[tokio::test]
    async fn a_posted_film_says_its_languages_from_its_first_articles() {
        let s = MockServer::new();
        let mut files = vec![post_file(&s, "a", "film.mkv", H264, PART)];
        files.push(post_file(&s, "b", "sample.mkv", &film(b"jpn"), PART));
        let h = hear(&s, files, false).await.unwrap();
        assert_eq!(langs(&h), [["eng", "deu"]]);
    }

    #[tokio::test]
    async fn a_stored_rar_needs_its_first_volume_only() {
        let s = MockServer::new();
        let data = film(b"jpn");
        let cut = data.len() / 2;
        let first = volume5(None, &[piece("f.mkv", data.len() as u64, &data[..cut], false, true)], true);
        let mut files = vec![
            post_file(&s, "b", "x.part02.rar", b"not even an archive", PART),
            post_file(&s, "a", "x.part01.rar", &first, PART),
        ];
        assert_eq!(langs(&hear(&s, files.clone(), false).await.unwrap()), [["eng", "jpn"]]);
        // Names that say nothing: the volume the film starts in is found by looking.
        for (i, f) in files.iter_mut().enumerate() {
            f.subject = format!("\"0a{i}f\" yEnc (1/9)");
        }
        assert_eq!(langs(&hear(&s, files, false).await.unwrap()), [["eng", "jpn"]]);
        // Compressed or encrypted: not known.
        let whole = |p: Piece5| volume5(None, &[p], false);
        let c = whole(Piece5 { method: 3, ..piece("f.mkv", 9_999_999, &data, false, false) });
        assert!(hear(&s, vec![post_file(&s, "c", "c.rar", &c, PART)], false).await.is_none());
        let e = whole(Piece5 { encrypted: true, ..piece("f.mkv", data.len() as u64, &data, false, false) });
        assert!(hear(&s, vec![post_file(&s, "e", "e.rar", &e, PART)], false).await.is_none());
    }

    #[tokio::test]
    async fn what_is_not_certain_is_not_known() {
        let s = MockServer::new();
        // An undetermined track may be any language.
        let und = post_file(&s, "u", "film.mkv", &film(b"und"), PART);
        assert!(hear(&s, vec![und], false).await.is_none());
        // A lost article.
        let f = post_file(&s, "g", "film.mkv", H264, 512);
        s.fault("g2@t", Fault::Missing);
        assert!(hear(&s, vec![f], false).await.is_none());
        // Another container, and nothing at all.
        let avi = post_file(&s, "v", "film.avi", b"RIFF\x10\0\0\0AVI LIST and so on", PART);
        assert!(hear(&s, vec![avi], false).await.is_none());
        assert!(hear(&s, vec![], false).await.is_none());
    }

    #[tokio::test]
    async fn a_pack_is_judged_by_three_of_its_episodes_and_all_must_be_readable() {
        let s = MockServer::new();
        let ep = |n: usize, b: &[u8]| post_file(&s, &format!("p{n}-"), &format!("Show.S01E{n:02}.mkv"), b, PART);
        let files: Vec<NzbFile> = (1..=7).map(|n| ep(n, &film(if n == 4 { b"deu" } else { b"jpn" }))).collect();
        let h = hear(&s, files.clone(), true).await.unwrap();
        assert_eq!(langs(&h), [["eng", "jpn"], ["eng", "deu"], ["eng", "jpn"]], "the first, middle and last");
        let mut broken = files;
        broken[6] = ep(17, b"nothing to see");
        assert!(hear(&s, broken, true).await.is_none());
    }

    #[test]
    fn what_was_heard_is_remembered_for_a_day() {
        let m = Memory::default();
        m.put([1; 32], vec![parse_track_list("eng")], 100);
        assert_eq!(m.get(&[1; 32], 100 + REMEMBER_SECS - 1).map(|h| langs(&h)), Some(vec![vec!["eng".to_owned()]]));
        assert_eq!(m.get(&[1; 32], 100 + REMEMBER_SECS), None);
        for i in 0..(REMEMBER_MAX as u64 + 5) {
            let mut k = [0u8; 32];
            k[..8].copy_from_slice(&i.to_be_bytes());
            m.put(k, vec![], 100);
        }
        assert!(m.map.lock().unwrap().len() <= REMEMBER_MAX);
    }
}
