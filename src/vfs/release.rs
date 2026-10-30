//! From an NZB to one seekable media file (docs/specs/streaming.md §7.6): probe every file, tell
//! them apart by their first bytes, and open the media file directly, inside RAR volumes, or
//! across split pieces.

use std::sync::Arc;

use futures_util::future::join_all;

use super::article_file::{ArticleFile, Gaps};
use super::detect::{self, Kind};
use super::layout::FileLayout;
use super::rar::{self, RarError, Volume};
use super::read::{Composite, ReadAt};
use super::sevenz::{self, SevenZipError};
use crate::usenet::fetch::Fetcher;
use crate::usenet::nzb::{Nzb, NzbFile};
use crate::usenet::pool::{Dialer, Priority};

/// Files probed at once.
const PROBE_PARALLEL: usize = 16;
/// Files named like this cannot be media or archives, so their first article is not worth fetching
/// (docs/specs/streaming.md §16).
const SKIPPED_EXTENSIONS: &[&str] =
    &[".par2", ".nfo", ".sfv", ".srr", ".srs", ".txt", ".jpg", ".jpeg", ".png", ".diz", ".url", ".md5", ".sha1"];
/// Most files probed; a release with more is refused (each probe downloads an article).
const MAX_PROBED_FILES: usize = 2000;
/// Entries of a 7z archive looked into when searching for the film.
const MAX_7Z_PROBED: usize = 200;

fn skipped_by_name(f: &NzbFile) -> bool {
    f.name_from_subject()
        .map(str::to_ascii_lowercase)
        .is_some_and(|n| SKIPPED_EXTENSIONS.iter().any(|e| n.ends_with(e)))
}
/// Bytes of a file kept to recognise it.
const HEAD_LEN: usize = 1024;
/// Segments tried to learn a file's size and part size.
const PROBE_TRIES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseError {
    /// Nothing playable; lists what the release holds.
    #[error("no playable video found (found: {})", .0.join(", "))]
    NoMedia(Vec<String>),
    /// A container or option this streamer does not handle.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// Part of the release cannot be read from any provider.
    #[error("incomplete release: {0}")]
    Incomplete(String),
    #[error("corrupt release: {0}")]
    Corrupt(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub kind: Kind,
}

/// The playable media file of a release.
pub struct Release {
    pub name: String,
    pub kind: Kind,
    pub media: Arc<dyn ReadAt>,
    /// What could not be delivered, per posted file.
    pub gaps: Vec<Arc<Gaps>>,
    /// Every file of the NZB that could be probed.
    pub files: Vec<FileInfo>,
    /// The posted files the media bytes come from (the file itself, every RAR volume, every split
    /// piece), for the health check.
    pub media_files: Vec<MediaFile>,
}

/// A posted file that carries part of the media.
#[derive(Debug, Clone)]
pub struct MediaFile {
    pub name: String,
    pub layout: FileLayout,
}

/// An archive source and the posted files it is made of.
type ArchiveSet<'a, D> = (Arc<dyn ReadAt>, Vec<&'a Probed<D>>);

/// A split file: its name without the number, and its pieces by number.
type SplitSet<'a, D> = (String, Vec<(u64, &'a Probed<D>)>);

struct Probed<D: Dialer> {
    nzb_index: usize,
    /// Names the post gives: from the subject and from the yEnc header.
    names: Vec<String>,
    size: u64,
    kind: Kind,
    file: Arc<ArticleFile<D>>,
}

impl<D: Dialer> Probed<D> {
    fn name(&self) -> &str {
        self.names.first().map_or("(unnamed)", String::as_str)
    }

    fn rank(&self) -> Option<u64> {
        self.names.iter().find_map(|n| detect::rar_volume_rank(n))
    }
}

async fn probe<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
) -> Option<Probed<D>> {
    let mut size = None;
    let mut part_size = None;
    let mut head: Vec<u8> = Vec::new();
    let mut yenc_name = String::new();
    for seg in file.segments.iter().take(PROBE_TRIES) {
        let Ok(a) = fetcher.article(&seg.id, Priority::Blocking).await else { continue };
        size = Some(a.file_size);
        yenc_name.clone_from(&a.name);
        if a.begin == 0 {
            head = a.data.iter().take(HEAD_LEN).copied().collect();
        }
        let len = a.data.len() as u64;
        let is_last = a.begin.checked_add(len) == Some(a.file_size);
        if a.begin == 0 && is_last {
            part_size = Some(a.file_size); // a single-part file
        } else if !is_last {
            part_size = Some(len); // a full part
        }
        if part_size.is_some() && !head.is_empty() {
            break;
        }
    }
    let layout = FileLayout::new(size?, part_size?, &file.segments).ok()?;
    let size = layout.size();
    let mut names: Vec<String> = file.name_from_subject().map(str::to_owned).into_iter().collect();
    if !yenc_name.is_empty() && !names.contains(&yenc_name) {
        names.push(yenc_name);
    }
    Some(Probed {
        nzb_index: index,
        names,
        size,
        kind: detect::sniff(&head),
        file: Arc::new(ArticleFile::new(Arc::clone(fetcher), layout, readahead)),
    })
}

/// Finds the playable media file of `nzb`.
pub async fn assemble<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
) -> Result<Release, ReleaseError> {
    let (wanted, skipped): (Vec<_>, Vec<_>) = nzb.files.iter().enumerate().partition(|(_, f)| !skipped_by_name(f));
    let skipped_names: Vec<String> =
        skipped.iter().filter_map(|(_, f)| f.name_from_subject().map(str::to_owned)).collect();
    if wanted.len() > MAX_PROBED_FILES {
        return Err(ReleaseError::Unsupported(format!("the release has more than {MAX_PROBED_FILES} files")));
    }
    let mut probed: Vec<Probed<D>> = Vec::new();
    for chunk in wanted.chunks(PROBE_PARALLEL) {
        let results = join_all(chunk.iter().map(|(i, f)| probe(fetcher, *i, f, readahead))).await;
        probed.extend(results.into_iter().flatten());
    }
    if probed.is_empty() && !skipped_names.is_empty() && wanted.is_empty() {
        return Err(ReleaseError::NoMedia(skipped_names));
    }
    if probed.is_empty() {
        return Err(ReleaseError::Incomplete("no file of the release could be read from any provider".into()));
    }
    let files: Vec<FileInfo> =
        probed.iter().map(|p| FileInfo { name: p.name().to_owned(), size: p.size, kind: p.kind }).collect();
    let gaps: Vec<Arc<Gaps>> = probed.iter().map(|p| Arc::clone(&p.file.gaps)).collect();
    let done = |name: String, kind: Kind, media: Arc<dyn ReadAt>, media_files: Vec<MediaFile>| Release {
        name,
        kind,
        media,
        gaps: gaps.clone(),
        files: files.clone(),
        media_files,
    };
    let media_file = |p: &Probed<D>| MediaFile { name: p.name().to_owned(), layout: p.file.layout().clone() };

    let mut found: Vec<String> = Vec::new();

    // A RAR set holds the film; a plain media file next to it is a sample.
    let rars: Vec<&Probed<D>> = probed.iter().filter(|p| p.kind == Kind::Rar).collect();
    if !rars.is_empty() {
        match from_rar(&rars).await? {
            Ok((name, kind, media, volumes)) => {
                let media_files = volumes.iter().map(|p| media_file(p)).collect();
                return Ok(done(name, kind, media, media_files));
            }
            Err(inner) => found.extend(inner),
        }
    }

    // Split pieces of a media file: movie.mkv.001, .002, …
    let mut sets: Vec<SplitSet<D>> = Vec::new();
    for p in &probed {
        if let Some((stem, n)) = p.names.iter().find_map(|n| detect::split_part(n)) {
            match sets.iter_mut().find(|(s, _)| *s == stem) {
                Some((_, v)) => v.push((n, p)),
                None => sets.push((stem, vec![(n, p)])),
            }
        }
    }
    // A 7z archive (one file or split volumes) holds the film; it beats loose media next to it.
    let mut archives: Vec<ArchiveSet<D>> = Vec::new();
    for p in
        probed.iter().filter(|p| p.kind == Kind::SevenZip && !p.names.iter().any(|n| detect::split_part(n).is_some()))
    {
        archives.push((Arc::clone(&p.file) as Arc<dyn ReadAt>, vec![p]));
    }
    for (_, pieces) in &mut sets {
        pieces.sort_by_key(|(n, p)| (*n, p.nzb_index));
        if pieces.first().is_some_and(|(_, p)| p.kind == Kind::SevenZip) {
            let parts: Vec<Arc<dyn ReadAt>> =
                pieces.iter().map(|(_, p)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
            let joined = Composite::concat(parts).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
            archives.push((Arc::new(joined), pieces.iter().map(|(_, p)| *p).collect()));
        }
    }
    for (source, volumes) in &archives {
        match from_sevenz(source).await? {
            Ok((name, kind, media)) => {
                let media_files = volumes.iter().map(|p| media_file(p)).collect();
                return Ok(done(name, kind, media, media_files));
            }
            Err(inner) => found.extend(inner),
        }
    }

    let mut best: Option<(u64, Release)> = None;
    for (stem, mut pieces) in sets {
        pieces.sort_by_key(|(n, p)| (*n, p.nzb_index));
        if pieces.first().is_some_and(|(_, p)| p.kind.is_media()) {
            let kind = pieces.first().map_or(Kind::Other, |(_, p)| p.kind);
            let sources: Vec<Arc<dyn ReadAt>> =
                pieces.iter().map(|(_, p)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
            let joined = Composite::concat(sources).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
            let size = joined.len();
            if best.as_ref().is_none_or(|(s, _)| size > *s) {
                let media_files = pieces.iter().map(|(_, p)| media_file(p)).collect();
                best = Some((size, done(stem, kind, Arc::new(joined), media_files)));
            }
        }
    }

    // Plain media files.
    for p in probed.iter().filter(|p| p.kind.is_media()) {
        if best.as_ref().is_none_or(|(s, _)| p.size > *s) {
            best = Some((
                p.size,
                done(p.name().to_owned(), p.kind, Arc::clone(&p.file) as Arc<dyn ReadAt>, vec![media_file(p)]),
            ));
        }
    }
    if let Some((_, release)) = best {
        return Ok(release);
    }

    if let Some(what) = probed.iter().find_map(|p| p.kind.unsupported_name()) {
        return Err(ReleaseError::Unsupported(format!("the release is a {what}")));
    }
    found.extend(probed.iter().filter(|p| !matches!(p.kind, Kind::Par2 | Kind::Rar)).map(|p| p.name().to_owned()));
    found.extend(skipped_names);
    Err(ReleaseError::NoMedia(found))
}

/// The media file inside a 7z archive. The inner `Err` carries the names of what it holds when
/// none of it is playable.
async fn from_sevenz(
    source: &Arc<dyn ReadAt>,
) -> Result<Result<(String, Kind, Arc<dyn ReadAt>), Vec<String>>, ReleaseError> {
    let archive = sevenz::read_archive(source.as_ref()).await.map_err(|e| match e {
        SevenZipError::Unsupported(m) => ReleaseError::Unsupported(m.to_owned()),
        SevenZipError::Incomplete => ReleaseError::Incomplete("a 7z volume is missing".into()),
        other => ReleaseError::Corrupt(other.to_string()),
    })?;
    let mut names = Vec::new();
    let mut best: Option<(u64, String, Kind, Arc<dyn ReadAt>)> = None;
    let mut refusal: Option<ReleaseError> = None;
    // Each opened entry may cost a packed read: look at a bounded number only.
    for (i, e) in archive.entries.iter().enumerate().filter(|(_, e)| !e.is_dir).take(MAX_7Z_PROBED) {
        names.push(e.name.clone());
        let opened = match archive.open(i, source) {
            Ok(f) => f,
            Err(SevenZipError::Unsupported(m)) => {
                refusal.get_or_insert(ReleaseError::Unsupported(m.to_owned()));
                continue;
            }
            Err(SevenZipError::Incomplete) => return Err(ReleaseError::Incomplete("a 7z volume is missing".into())),
            Err(other) => return Err(ReleaseError::Corrupt(other.to_string())),
        };
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let kind = detect::sniff(head.get(..got).unwrap_or_default());
        if kind.is_media() && best.as_ref().is_none_or(|(s, ..)| e.size > *s) {
            best = Some((e.size, e.name.clone(), kind, opened));
        }
    }
    match (best, refusal) {
        (Some((_, name, kind, media)), _) => Ok(Ok((name, kind, media))),
        (None, Some(r)) => Err(r),
        (None, None) => Ok(Err(names)),
    }
}

/// The media file inside a set of RAR volumes. The inner `Err` carries the names of what the
/// archive holds when none of it is playable.
/// The volumes are returned too: they are the posted files the media comes from.
type RarMedia<'a, D> = (String, Kind, Arc<dyn ReadAt>, Vec<&'a Probed<D>>);

async fn from_rar<'a, D: Dialer>(rars: &[&'a Probed<D>]) -> Result<Result<RarMedia<'a, D>, Vec<String>>, ReleaseError> {
    let mut ordered: Vec<&Probed<D>> = rars.to_vec();
    ordered.sort_by_key(|p| (p.rank().unwrap_or(u64::MAX), p.nzb_index));

    let mut volumes: Vec<(&Probed<D>, Volume)> = Vec::with_capacity(ordered.len());
    for p in ordered {
        match rar::read_volume(p.file.as_ref()).await {
            Ok(v) => volumes.push((p, v)),
            Err(RarError::Unsupported(m)) => return Err(ReleaseError::Unsupported(m.to_owned())),
            Err(e) => return Err(ReleaseError::Incomplete(format!("RAR volume {} cannot be read ({e})", p.name()))),
        }
    }
    // RAR5 records volume numbers (the first volume has none): they beat any naming.
    if volumes.iter().any(|(_, v)| v.number.is_some()) {
        volumes.sort_by_key(|(p, v)| (v.number.unwrap_or(0), p.nzb_index));
    }
    let headers: Vec<Volume> = volumes.iter().map(|(_, v)| v.clone()).collect();
    let inner = rar::assemble(&headers).map_err(|e| match e {
        RarError::Unsupported(m) => ReleaseError::Unsupported(m.to_owned()),
        RarError::MissingVolume => ReleaseError::Incomplete("a RAR volume is missing".into()),
        other => ReleaseError::Corrupt(other.to_string()),
    })?;

    let sources: Vec<Arc<dyn ReadAt>> = volumes.iter().map(|(p, _)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
    let mut names = Vec::new();
    let mut best: Option<(u64, String, Kind, Arc<dyn ReadAt>)> = None;
    for file in inner {
        names.push(file.name.clone());
        let opened = file.open(&sources).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let kind = detect::sniff(head.get(..got).unwrap_or_default());
        if kind.is_media() && best.as_ref().is_none_or(|(s, ..)| file.size > *s) {
            best = Some((file.size, file.name.clone(), kind, opened));
        }
    }
    Ok(match best {
        Some((_, name, kind, media)) => Ok((name, kind, media, volumes.iter().map(|(p, _)| *p).collect())),
        None => Err(names),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::*;

    fn fetcher(s: &Arc<MockServer>) -> Arc<Fetcher<MockDialer>> {
        let slot = ProviderSlot {
            name: "p".into(),
            pool: Pool::new(
                MockDialer::new(s),
                PoolConfig { open_base: Duration::from_millis(50), ..PoolConfig::new(6) },
            ),
        };
        Fetcher::new(vec![slot], FetchConfig { attempts: 2, backoff: Duration::from_millis(10), cache_bytes: 8 << 20 })
    }

    async fn read_all(r: &Release) -> Vec<u8> {
        let mut b = vec![0u8; r.media.len() as usize];
        assert_eq!(r.media.read_at(0, &mut b).await.unwrap(), b.len());
        b
    }

    /// A film in `n` stored RAR5 volumes, posted under `names`.
    fn rar_release(s: &Arc<MockServer>, film: &[u8], names: &[&str], part: usize) -> Vec<NzbFile> {
        let n = names.len();
        let cut = film.len().div_ceil(n);
        let mut files = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let piece = &film[(i * cut).min(film.len())..((i + 1) * cut).min(film.len())];
            let p = piece5("Film.2020.mkv", film.len() as u64, piece, i > 0, i + 1 < n);
            let vol = volume5(if i == 0 { None } else { Some(i as u64) }, &[p], i + 1 < n);
            files.push(post_file(s, &format!("v{i}-"), name, &vol, part));
        }
        files
    }

    fn piece5<'a>(name: &'a str, unpacked: u64, data: &'a [u8], before: bool, after: bool) -> Piece5<'a> {
        piece(name, unpacked, data, before, after)
    }

    fn nzb(files: Vec<NzbFile>) -> Nzb {
        Nzb { files }
    }

    #[tokio::test]
    async fn a_plain_mkv_is_found_among_other_files() {
        let s = MockServer::new();
        let film = fake_mkv(5000);
        let nzb = nzb(vec![
            post_file(&s, "n-", "movie.nfo", b"just text, nothing to play here", 700),
            post_file(&s, "m-", "movie.mkv", &film, 700),
            post_file(&s, "p-", "movie.par2", b"PAR2\0PKT and so on....", 700),
        ]);
        let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
        assert_eq!((r.name.as_str(), r.kind), ("movie.mkv", Kind::Ebml));
        assert_eq!(r.files.len(), 1, "the nfo and the par2 are not probed");
        assert_eq!(
            s.stats.bodies.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "only the video's first article was fetched, not the nfo's or the par2's"
        );
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn a_release_of_thousands_of_files_is_refused_before_anything_is_downloaded() {
        let s = MockServer::new();
        let files: Vec<NzbFile> = (0..2001)
            .map(|i| NzbFile {
                subject: format!("\"part{i}.rar\" yEnc (1/1)"),
                poster: "p".into(),
                groups: vec![],
                segments: vec![crate::usenet::nzb::Segment { number: 1, bytes: 10, id: format!("x{i}@t") }],
            })
            .collect();
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::Unsupported("the release has more than 2000 files".into()));
        assert_eq!(s.stats.accepted.load(std::sync::atomic::Ordering::SeqCst), 0, "nothing was fetched");
    }

    #[tokio::test]
    async fn a_film_inside_stored_rar_volumes_is_found_and_read_back() {
        let s = MockServer::new();
        let film = fake_mkv(6000);
        let nzb = nzb(rar_release(&s, &film, &["Film.part1.rar", "Film.part2.rar", "Film.part3.rar"], 700));
        let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
        assert_eq!((r.name.as_str(), r.kind), ("Film.2020.mkv", Kind::Ebml));
        assert_eq!(read_all(&r).await, film);
        // And at random offsets.
        let mut b = vec![0u8; 900];
        r.media.read_at(2750, &mut b).await.unwrap();
        assert_eq!(b, film[2750..3650]);
    }

    #[tokio::test]
    async fn volumes_are_ordered_by_name_even_when_the_nzb_lists_them_shuffled() {
        let s = MockServer::new();
        let film = fake_mkv(4500);
        let mut files = rar_release(&s, &film, &["Film.part1.rar", "Film.part2.rar", "Film.part3.rar"], 700);
        files.reverse();
        let r = assemble(&nzb(files), &fetcher(&s), 0).await.unwrap();
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn obfuscated_rar5_volumes_are_ordered_by_their_recorded_numbers() {
        let s = MockServer::new();
        let film = fake_mkv(4500);
        let mut files = rar_release(&s, &film, &["a8f3k2", "q9z1x7", "m3n5b6"], 700);
        files.swap(0, 2);
        files.swap(0, 1);
        let r = assemble(&nzb(files), &fetcher(&s), 0).await.unwrap();
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn a_rar_set_wins_over_a_sample() {
        let s = MockServer::new();
        let film = fake_mkv(3000);
        let mut files = rar_release(&s, &film, &["Film.part1.rar", "Film.part2.rar"], 700);
        files.push(post_file(&s, "s-", "sample.mkv", &fake_mkv(5000), 700));
        let r = assemble(&nzb(files), &fetcher(&s), 0).await.unwrap();
        assert_eq!(r.name, "Film.2020.mkv");
    }

    #[tokio::test]
    async fn a_missing_volume_is_reported_as_incomplete() {
        let s = MockServer::new();
        let mut files = rar_release(&s, &fake_mkv(4500), &["Film.part1.rar", "Film.part2.rar", "Film.part3.rar"], 700);
        files.remove(2);
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert!(matches!(e, ReleaseError::Incomplete(_)), "{e}");
    }

    #[tokio::test]
    async fn encrypted_archives_are_refused_with_a_reason() {
        let s = MockServer::new();
        let data = fake_mkv(2000);
        let mut p = piece("Film.mkv", 2000, &data, false, false);
        p.encrypted = true;
        let files = vec![post_file(&s, "c-", "Film.rar", &volume5(None, &[p], false), 700)];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::Unsupported("encrypted files".into()));
    }

    #[tokio::test]
    async fn a_compressed_member_that_is_not_a_valid_stream_is_an_error_not_a_panic() {
        let s = MockServer::new();
        let data = fake_mkv(2000);
        let mut p = piece("Film.mkv", 2000, &data, false, false);
        p.method = 3;
        let files = vec![post_file(&s, "c-", "Film.rar", &volume5(None, &[p], false), 700)];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert!(matches!(e, ReleaseError::Corrupt(_)), "{e}");
    }

    #[tokio::test]
    async fn a_really_compressed_archive_is_unpacked_to_find_out_what_it_holds() {
        let s = MockServer::new();
        let rar = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/rar/compressed/test_read_format_rar5_compressed.rar"
        ))
        .unwrap();
        let files = vec![post_file(&s, "c-", "Docs.rar", &rar, 700)];
        // Its only member is not a video: the answer lists it, which needed the unpacked bytes.
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert!(matches!(&e, ReleaseError::NoMedia(n) if n.iter().any(|x| x == "test.bin")), "{e}");
    }

    #[tokio::test]
    async fn split_media_pieces_are_joined_in_order() {
        let s = MockServer::new();
        let film = fake_mkv(3500);
        let files = vec![
            post_file(&s, "b-", "Film.mkv.002", &film[1200..2400], 700),
            post_file(&s, "c-", "Film.mkv.003", &film[2400..], 700),
            post_file(&s, "a-", "Film.mkv.001", &film[..1200], 700),
        ];
        let r = assemble(&nzb(files), &fetcher(&s), 0).await.unwrap();
        assert_eq!(r.name, "film.mkv");
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn releases_without_playable_media_say_what_they_hold() {
        let s = MockServer::new();
        let files = vec![
            post_file(&s, "t-", "readme.txt", b"hello hello hello hello", 700),
            post_file(&s, "z-", "x.zip", b"PK\x03\x04 zipped....", 700),
        ];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::Unsupported("the release is a zip archive".into()));
        let files = vec![post_file(&s, "t2-", "readme.txt", b"hello hello hello hello", 700)];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::NoMedia(vec!["readme.txt".into()]));
    }

    #[tokio::test]
    async fn a_release_nobody_has_is_incomplete() {
        let s = MockServer::new();
        let file = post_file(&s, "g-", "movie.mkv", &fake_mkv(3000), 700);
        for seg in &file.segments {
            s.fault(&seg.id, Fault::Missing);
        }
        let e = assemble(&nzb(vec![file]), &fetcher(&s), 0).await.err().unwrap();
        assert!(matches!(e, ReleaseError::Incomplete(_)));
    }

    #[tokio::test]
    async fn a_media_file_with_a_gap_still_assembles_and_counts_it() {
        let s = MockServer::new();
        let film = fake_mkv(3500);
        let file = post_file(&s, "m-", "movie.mkv", &film, 700);
        s.fault("m-3@t", Fault::Missing);
        let r = assemble(&nzb(vec![file]), &fetcher(&s), 0).await.unwrap();
        let got = read_all(&r).await;
        assert_eq!(&got[..1400], &film[..1400]);
        assert!(got[1400..2100].iter().all(|&b| b == 0));
        assert_eq!(&got[2100..], &film[2100..]);
        assert_eq!(
            r.gaps.iter().map(|g| g.missing_articles.load(std::sync::atomic::Ordering::Relaxed)).sum::<u64>(),
            1
        );
    }

    #[tokio::test]
    async fn the_posted_files_behind_the_media_are_listed_for_the_health_check() {
        let s = MockServer::new();
        let film = fake_mkv(4500);
        let plain = assemble(
            &nzb(vec![
                post_file(&s, "m-", "movie.mkv", &film, 700),
                post_file(&s, "n-", "movie.nfo", b"text only here", 700),
            ]),
            &fetcher(&s),
            0,
        )
        .await
        .unwrap();
        assert_eq!(plain.media_files.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["movie.mkv"]);
        assert_eq!(plain.media_files[0].layout.size(), film.len() as u64);

        let rar = assemble(
            &nzb(rar_release(&s, &film, &["F.part1.rar", "F.part2.rar", "F.part3.rar"], 700)),
            &fetcher(&s),
            0,
        )
        .await
        .unwrap();
        assert_eq!(rar.media_files.len(), 3, "every volume carries part of the film");

        let split = assemble(
            &nzb(vec![
                post_file(&s, "a-", "F.mkv.001", &film[..2000], 700),
                post_file(&s, "b-", "F.mkv.002", &film[2000..], 700),
            ]),
            &fetcher(&s),
            0,
        )
        .await
        .unwrap();
        assert_eq!(split.media_files.len(), 2);
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/7z/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[tokio::test]
    async fn a_film_in_a_7z_archive_plays_stored_or_compressed() {
        let film = fixture("in/film.mkv");
        for archive in ["film_copy.7z", "film_lzma2.7z"] {
            let s = MockServer::new();
            let nzb = nzb(vec![
                post_file(&s, "n-", "movie.nfo", b"just text", 700),
                post_file(&s, "a-", "film.7z", &fixture(archive), 5000),
            ]);
            let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
            assert_eq!((r.name.as_str(), r.kind), ("film.mkv", Kind::Ebml), "{archive}");
            assert_eq!(read_all(&r).await, film, "{archive}");
            assert_eq!(r.media_files.len(), 1);
        }
    }

    #[tokio::test]
    async fn a_film_in_split_7z_volumes_plays() {
        let film = fixture("in/film.mkv");
        let s = MockServer::new();
        let nzb = nzb(["001", "002", "003"]
            .iter()
            .map(|n| {
                post_file(&s, &format!("v{n}-"), &format!("film.7z.{n}"), &fixture(&format!("film_split.7z.{n}")), 4000)
            })
            .collect());
        let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
        assert_eq!(r.name, "film.mkv");
        assert_eq!(read_all(&r).await, film);
        assert_eq!(r.media_files.len(), 3);
    }

    #[tokio::test]
    async fn unsupported_7z_archives_are_refused_by_name() {
        for (archive, what) in
            [("aes.7z", "encrypted"), ("ppmd.7z", "compression method"), ("solid.7z", "middle of a compressed block")]
        {
            let s = MockServer::new();
            let nzb = nzb(vec![post_file(&s, "a-", "x.7z", &fixture(archive), 5000)]);
            match assemble(&nzb, &fetcher(&s), 2).await {
                Err(ReleaseError::Unsupported(m)) => assert!(m.contains(what), "{archive}: {m}"),
                other => panic!("{archive}: {:?}", other.map(|r| r.name)),
            }
        }
    }
}
