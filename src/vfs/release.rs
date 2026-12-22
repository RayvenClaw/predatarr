//! From an NZB to one seekable media file (docs/specs/streaming.md §7.6): probe every file, tell
//! them apart by their first bytes, and open the media file directly, inside RAR volumes, or
//! across split pieces.

use std::sync::Arc;

use std::collections::HashSet;

use futures_util::future::{BoxFuture, join_all};

use super::article_file::{ArticleFile, Gaps};
use super::contents::{Class, Contents, Entry, Posted, PostedFile, Source, classify, classify_by_name};
use super::detect::{self, Kind};
use super::layout::FileLayout;
use super::progress::{Progress, Stage};
use super::rar::{self, RarError, Volume};
use super::rarcrypt::KeyRing;
use super::read::{Composite, ReadAt};
use super::recall::{FILE_LIMIT, KnownFile, Recall, Tape};
use super::sevenz::{self, SevenZipError};
use super::sevenzcrypt::AesInfo;
use super::zip::{Zip, ZipError};
use crate::usenet::fetch::{FetchError, Fetcher};
use crate::usenet::nzb::{Nzb, NzbFile, Password};
use crate::usenet::pool::{Dialer, Priority};

/// Files probed at once, and archive volumes whose headers are read at once.
const PROBE_PARALLEL: usize = 32;
/// Files named like this cannot be media or archives, so their first article is not worth fetching
/// (docs/specs/streaming.md §16).
const SKIPPED_EXTENSIONS: &[&str] =
    &[".par2", ".nfo", ".sfv", ".srr", ".srs", ".txt", ".jpg", ".jpeg", ".png", ".diz", ".url", ".md5", ".sha1"];
/// Most files probed; a release with more is refused (each probe downloads an article).
const MAX_PROBED_FILES: usize = 2000;
/// Entries of a 7z archive looked into when searching for the film.
const MAX_7Z_PROBED: usize = 200;
/// File headers of a whole RAR release. A volume holds thousands, and a release can name the same
/// small article as every one of its volumes.
const MAX_RAR_FILES: usize = 100_000;
/// Files of a RAR release looked into, the largest first. Each costs a read.
const MAX_RAR_PROBED: usize = 2000;
/// ZIP files of a release opened, and their entries looked into (the largest first): each costs reads.
const MAX_ZIPS: usize = 8;
const MAX_ZIP_PROBED: usize = 64;

pub fn skipped_by_name(f: &NzbFile) -> bool {
    f.name_from_subject()
        .map(str::to_ascii_lowercase)
        .is_some_and(|n| SKIPPED_EXTENSIONS.iter().any(|e| n.ends_with(e)))
}
/// The longest file name shown.
const MAX_NAME_SHOWN: usize = 1024;
/// Bytes of a file kept to recognise it.
const HEAD_LEN: usize = 1024;
/// Segments tried to learn a file's size and part size.
const PROBE_TRIES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseError {
    /// Nothing playable; how many other files the release holds. A count, not their names: this
    /// text reaches the log, and a stream's release stays anonymous there.
    #[error("no playable video found ({0} other files)")]
    NoMedia(usize),
    /// A container or option this streamer does not handle.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// Part of the release cannot be read from any provider.
    #[error("incomplete release: {0}")]
    Incomplete(String),
    #[error("corrupt release: {0}")]
    Corrupt(String),
    /// The release may well be whole, but a provider could not be asked (down, limiting
    /// connections, refusing the login) even after waiting: trying again later can work.
    #[error("usenet provider unavailable: {0}")]
    Unavailable(String),
    /// The archive is encrypted and the indexer offered no password (docs/specs/streaming.md §18.3).
    #[error("the archive is encrypted and no password was offered")]
    NeedsPassword,
    /// The archive is encrypted and none of the offered passwords opens it.
    #[error("none of the offered passwords opens the encrypted archive")]
    WrongPassword,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    pub size: u64,
    pub kind: Kind,
}

/// How the media file is posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packing {
    File,
    Split,
    Rar,
    SevenZip,
    Zip,
}

impl Packing {
    pub fn name(self) -> &'static str {
        match self {
            Packing::File => "file",
            Packing::Split => "split",
            Packing::Rar => "rar",
            Packing::SevenZip => "7z",
            Packing::Zip => "zip",
        }
    }
}

/// How the media file gets from the posted files to the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packed {
    pub packing: Packing,
    /// Unpacked in sequence, so a seek has to read its way there.
    pub compressed: bool,
    pub encrypted: bool,
}

impl Packed {
    const fn plain(packing: Packing) -> Self {
        Packed { packing, compressed: false, encrypted: false }
    }
}

/// The playable media file of a release.
pub struct Release {
    pub name: String,
    pub kind: Kind,
    pub packed: Packed,
    pub media: Arc<dyn ReadAt>,
    /// What could not be delivered, per posted file.
    pub gaps: Vec<Arc<Gaps>>,
    /// Every file of the NZB that could be probed.
    pub files: Vec<FileInfo>,
    /// The posted files the media bytes come from (the file itself, every RAR volume, every split
    /// piece), for the health check.
    pub media_files: Vec<MediaFile>,
    /// Every file of the release, for the file browser (docs/specs/streaming.md §22).
    pub contents: Arc<Contents>,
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
    /// The picture format its first bytes show.
    image: Option<detect::Image>,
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

async fn probe_counted<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
    progress: &Progress,
    recall: &Recall,
) -> Result<Probed<D>, Unprobed> {
    let known = recall.file(index).and_then(|k| probed_from(fetcher, index, file, readahead, k));
    let probed = match known {
        Some(p) => Ok(p),
        None => probe(fetcher, index, file, readahead, recall).await,
    };
    progress.advance();
    probed
}

/// Why a file of the release could not be looked into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unprobed {
    /// No provider has the articles that say what the file is.
    Missing,
    /// A provider could not be asked, so nothing is known about the file.
    Unavailable,
}

/// What the post calls the file: its subject, and the yEnc header if that says something else.
fn names_of(file: &NzbFile, yenc_name: &str) -> Vec<String> {
    let mut names: Vec<String> = file.name_from_subject().map(str::to_owned).into_iter().collect();
    if !yenc_name.is_empty() && !names.iter().any(|n| n == yenc_name) {
        names.push(yenc_name.to_owned());
    }
    names
}

/// A file as an earlier start saw it, without asking Usenet.
fn probed_from<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
    known: KnownFile,
) -> Option<Probed<D>> {
    let layout = FileLayout::new(known.size, known.part_size, &file.segments).ok()?;
    Some(Probed {
        nzb_index: index,
        names: names_of(file, &known.yenc_name),
        size: layout.size(),
        kind: detect::sniff(&known.tape.head(HEAD_LEN)),
        image: detect::sniff_image(&known.tape.head(HEAD_LEN)),
        file: Arc::new(ArticleFile::new(Arc::clone(fetcher), layout, readahead).with_tape(known.tape)),
    })
}

async fn probe<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
    recall: &Recall,
) -> Result<Probed<D>, Unprobed> {
    let mut size = None;
    let mut part_size = None;
    let mut head: Vec<u8> = Vec::new();
    let mut yenc_name = String::new();
    let mut unavailable = false;
    for seg in file.segments.iter().take(PROBE_TRIES) {
        let a = match fetcher.article(&seg.id, Priority::Blocking).await {
            Ok(a) => a,
            Err(e) => {
                unavailable |= e == FetchError::Unavailable;
                continue;
            }
        };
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
    // What the file is stays unknown when its first articles could not be read: say whether that
    // was because nobody has them or because nobody could be asked.
    let why = if unavailable { Unprobed::Unavailable } else { Unprobed::Missing };
    let (Some(size), Some(part_size)) = (size, part_size) else { return Err(why) };
    let layout = FileLayout::new(size, part_size, &file.segments).map_err(|_| why)?;
    let size = layout.size();
    let tape = Arc::new(Tape::new(FILE_LIMIT));
    // Without its first bytes the file is not known: the next start looks at it again.
    if !head.is_empty() {
        tape.keep(0, &head);
        let part_size = layout.part_size();
        recall.add_file(index, KnownFile { size, part_size, yenc_name: yenc_name.clone(), tape: Arc::clone(&tape) });
    }
    Ok(Probed {
        nzb_index: index,
        names: names_of(file, &yenc_name),
        size,
        kind: detect::sniff(&head),
        image: detect::sniff_image(&head),
        file: Arc::new(ArticleFile::new(Arc::clone(fetcher), layout, readahead).with_tape(tape)),
    })
}

/// One posted file by itself: what it is and a reader over it, without the rest of the release
/// (docs/specs/indexer-proxy.md §5.8.1).
pub struct PostedHead {
    pub kind: Kind,
    pub file: Arc<dyn ReadAt>,
    /// What could not be delivered of the bytes read so far.
    pub gaps: Arc<Gaps>,
}

/// Opens one posted file from its first article; `None` when that cannot be had.
pub async fn open_posted<D: Dialer>(fetcher: &Arc<Fetcher<D>>, file: &NzbFile) -> Option<PostedHead> {
    let p = probe(fetcher, 0, file, 0, &Recall::default()).await.ok()?;
    Some(PostedHead { kind: p.kind, gaps: Arc::clone(&p.file.gaps), file: p.file })
}

/// What reading a release came to.
pub enum Outcome {
    /// A video the player can open, picked for the user.
    Playable(Release),
    /// No video: the files of the release, for the user to look at (docs/specs/streaming.md §22).
    Browse(Arc<Contents>),
}

/// Finds the playable media file of `nzb`.
pub async fn assemble<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
) -> Result<Release, ReleaseError> {
    assemble_with(nzb, fetcher, readahead, &Progress::default()).await
}

/// [`assemble`], reporting how far it has come.
pub async fn assemble_with<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    progress: &Progress,
) -> Result<Release, ReleaseError> {
    assemble_recalled(nzb, fetcher, readahead, progress, &Recall::default()).await
}

/// [`assemble_with`], using what `recall` knows and adding what it learns. A release without a
/// video is an error here, as it was before the file browser; the stream session asks
/// [`assemble_outcome`] instead.
pub async fn assemble_recalled<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    progress: &Progress,
    recall: &Recall,
) -> Result<Release, ReleaseError> {
    match assemble_outcome(nzb, fetcher, readahead, progress, recall).await? {
        Outcome::Playable(release) => Ok(release),
        Outcome::Browse(contents) => {
            if let Some(what) = contents.entries.iter().find_map(|e| e.kind.unsupported_name()) {
                return Err(ReleaseError::Unsupported(format!("the release is a {what}")));
            }
            Err(ReleaseError::NoMedia(contents.entries.iter().filter(|e| e.kind != Kind::Par2).count()))
        }
    }
}

/// Opens the files that were not looked into while the release was read.
struct PostedFiles<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    readahead: u32,
    /// Only the files worth opening: the ones named like a picture.
    files: std::collections::HashMap<usize, NzbFile>,
}

impl<D: Dialer> Posted for PostedFiles<D> {
    fn open(&self, index: usize) -> BoxFuture<'_, Option<PostedFile>> {
        Box::pin(async move {
            let file = self.files.get(&index)?;
            let probed = probe(&self.fetcher, index, file, self.readahead, &Recall::default()).await.ok()?;
            let gaps = Arc::clone(&probed.file.gaps);
            Some((probed.file as Arc<dyn ReadAt>, gaps))
        })
    }
}

/// The name of a file as the page shows it: `/` between folders, nothing leading, no control or
/// direction-changing characters (one can make `gnp.exe` read as `exe.png`), bounded.
fn shown_name(name: &str) -> String {
    let n = name.replace('\\', "/");
    let plain = |c: &char| {
        !c.is_control() && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    n.trim_start_matches('/').chars().filter(plain).take(MAX_NAME_SHOWN).collect()
}

fn entry_of(
    name: &str,
    size: u64,
    (kind, image): (Kind, Option<detect::Image>),
    packed: Packed,
    parts: usize,
    reader: Arc<dyn ReadAt>,
    files: &Arc<Vec<MediaFile>>,
) -> Entry {
    let name = shown_name(name);
    let class = classify(&name, kind, image);
    Entry {
        name,
        size,
        exact: true,
        class,
        kind,
        packed,
        parts,
        source: Source::Open { reader, files: Arc::clone(files) },
    }
}

/// A file nobody looked into; its size is the size of its articles.
fn unread_entry(index: usize, file: &NzbFile) -> Entry {
    let name = shown_name(file.name_from_subject().unwrap_or("(unnamed)"));
    Entry {
        class: classify_by_name(&name),
        name,
        size: file.encoded_bytes(),
        exact: false,
        kind: Kind::Other,
        packed: Packed::plain(Packing::File),
        parts: 1,
        source: Source::Posted(index),
    }
}

/// The video of most bytes.
fn best_video(entries: &[Entry]) -> Option<&Entry> {
    let mut best: Option<&Entry> = None;
    for e in entries.iter().filter(|e| e.class == Class::Video) {
        if best.is_none_or(|b| e.size > b.size) {
            best = Some(e);
        }
    }
    best
}

/// A release made of an entry that can be played.
fn release_of(
    entry: &Entry,
    gaps: &[Arc<Gaps>],
    files: &[FileInfo],
    contents: &Arc<Contents>,
) -> Result<Release, ReleaseError> {
    let media = entry.reader().ok_or_else(|| ReleaseError::Corrupt("the file was not opened".into()))?;
    Ok(Release {
        name: entry.name.clone(),
        kind: entry.kind,
        packed: entry.packed,
        media,
        gaps: gaps.to_vec(),
        files: files.to_vec(),
        media_files: entry.media_files().to_vec(),
        contents: Arc::clone(contents),
    })
}

/// The release for playing the video `id` of `contents`, when that is a video that was opened.
pub fn playable(contents: &Arc<Contents>, id: usize) -> Option<Release> {
    let entry = contents.get(id).filter(|e| e.class == Class::Video)?;
    let files: Vec<FileInfo> =
        contents.entries.iter().map(|e| FileInfo { name: e.name.clone(), size: e.size, kind: e.kind }).collect();
    release_of(entry, contents.gaps(), &files, contents).ok()
}

/// [`assemble_recalled`], and a release without video is a list of its files instead of an error.
pub async fn assemble_outcome<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    progress: &Progress,
    recall: &Recall,
) -> Result<Outcome, ReleaseError> {
    let (wanted, skipped): (Vec<_>, Vec<_>) = nzb.files.iter().enumerate().partition(|(_, f)| !skipped_by_name(f));
    if wanted.len() > MAX_PROBED_FILES {
        return Err(ReleaseError::Unsupported(format!("the release has more than {MAX_PROBED_FILES} files")));
    }
    progress.enter(Stage::Files, wanted.len());
    let mut probed: Vec<Probed<D>> = Vec::new();
    let mut unavailable = false;
    for chunk in wanted.chunks(PROBE_PARALLEL) {
        let results =
            join_all(chunk.iter().map(|(i, f)| probe_counted(fetcher, *i, f, readahead, progress, recall))).await;
        for result in results {
            match result {
                Ok(p) => probed.push(p),
                Err(why) => unavailable |= why == Unprobed::Unavailable,
            }
        }
    }
    if probed.is_empty() && !(wanted.is_empty() && !skipped.is_empty()) {
        // Nothing to say about the release when a provider could not be asked: it is not "incomplete".
        return Err(if unavailable {
            ReleaseError::Unavailable("no file of the release could be read: a provider could not be asked".into())
        } else {
            ReleaseError::Incomplete("no file of the release could be read from any provider".into())
        });
    }
    let files: Vec<FileInfo> =
        probed.iter().map(|p| FileInfo { name: p.name().to_owned(), size: p.size, kind: p.kind }).collect();
    let gaps: Vec<Arc<Gaps>> = probed.iter().map(|p| Arc::clone(&p.file.gaps)).collect();
    let media_file = |p: &Probed<D>| MediaFile { name: p.name().to_owned(), layout: p.file.layout().clone() };

    // Files nobody looked into: the ones skipped by name, and the ones no provider could show.
    let probed_at: HashSet<usize> = probed.iter().map(|p| p.nzb_index).collect();
    let unread: Vec<Entry> =
        nzb.files.iter().enumerate().filter(|(i, _)| !probed_at.contains(i)).map(|(i, f)| unread_entry(i, f)).collect();
    let posted: Arc<dyn Posted> = Arc::new(PostedFiles {
        fetcher: Arc::clone(fetcher),
        readahead,
        files: nzb
            .files
            .iter()
            .enumerate()
            .filter(|(i, f)| !probed_at.contains(i) && f.name_from_subject().is_some_and(detect::image_by_name))
            .map(|(i, f)| (i, f.clone()))
            .collect(),
    });

    // Split pieces of a file: movie.mkv.001, .002, …
    let mut sets: Vec<SplitSet<D>> = Vec::new();
    for p in &probed {
        if let Some((stem, n)) = p.names.iter().find_map(|n| detect::split_part(n)) {
            match sets.iter_mut().find(|(s, _)| *s == stem) {
                Some((_, v)) => v.push((n, p)),
                None => sets.push((stem, vec![(n, p)])),
            }
        }
    }
    for (_, pieces) in &mut sets {
        pieces.sort_by_key(|(n, p)| (*n, p.nzb_index));
    }
    let mut consumed: HashSet<usize> = HashSet::new();
    let mut joined_sets: Vec<Entry> = Vec::new();
    for (stem, pieces) in &sets {
        let first = pieces.first().map(|(_, p)| *p);
        // The pieces of an archive are read as the archive.
        if first.is_some_and(|p| matches!(p.kind, Kind::Rar | Kind::SevenZip)) {
            continue;
        }
        consumed.extend(pieces.iter().map(|(_, p)| p.nzb_index));
        let sources: Vec<Arc<dyn ReadAt>> =
            pieces.iter().map(|(_, p)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
        let joined = Composite::concat(sources).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let files: Arc<Vec<MediaFile>> = Arc::new(pieces.iter().map(|(_, p)| media_file(p)).collect());
        let (kind, image) = first.map_or((Kind::Other, None), |p| (p.kind, p.image));
        let size = joined.len();
        joined_sets.push(entry_of(
            stem,
            size,
            (kind, image),
            Packed::plain(Packing::Split),
            pieces.len(),
            Arc::new(joined),
            &files,
        ));
    }

    // Every file of the release, for the browser: what the archives hold, the files as posted that
    // are not part of something else, the joined pieces and the files nobody looked into.
    let catalog = |archived: &[Entry], consumed: &HashSet<usize>, truncated: bool| -> Arc<Contents> {
        let mut entries: Vec<Entry> = archived.to_vec();
        entries.extend(joined_sets.iter().cloned());
        entries.extend(unread.iter().cloned());
        for p in probed.iter().filter(|p| !consumed.contains(&p.nzb_index)) {
            let files = Arc::new(vec![media_file(p)]);
            entries.push(entry_of(
                p.name(),
                p.size,
                (p.kind, p.image),
                Packed::plain(Packing::File),
                1,
                Arc::clone(&p.file) as Arc<dyn ReadAt>,
                &files,
            ));
        }
        Arc::new(Contents::new(entries, truncated, gaps.clone(), Arc::clone(&posted)))
    };

    let mut archived: Vec<Entry> = Vec::new();
    let mut truncated = false;

    // A RAR set holds the film; a plain media file next to it is a sample.
    let rars: Vec<&Probed<D>> = probed.iter().filter(|p| p.kind == Kind::Rar).collect();
    if !rars.is_empty() {
        let unpacked = from_rar(&rars, &nzb.passwords, progress).await?;
        consumed.extend(unpacked.volumes.iter().map(|p| p.nzb_index));
        truncated |= unpacked.truncated;
        archived.extend(unpacked.members);
        if let Some(best) = best_video(&archived) {
            let contents = catalog(&archived, &consumed, truncated);
            return Ok(Outcome::Playable(release_of(best, &gaps, &files, &contents)?));
        }
    }

    // A 7z archive (one file or split volumes) holds the film; it beats loose media next to it.
    let mut sevenz_sets: Vec<ArchiveSet<D>> = Vec::new();
    for p in
        probed.iter().filter(|p| p.kind == Kind::SevenZip && !p.names.iter().any(|n| detect::split_part(n).is_some()))
    {
        sevenz_sets.push((Arc::clone(&p.file) as Arc<dyn ReadAt>, vec![p]));
    }
    for (_, pieces) in &sets {
        if pieces.first().is_some_and(|(_, p)| p.kind == Kind::SevenZip) {
            let parts: Vec<Arc<dyn ReadAt>> =
                pieces.iter().map(|(_, p)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
            let joined = Composite::concat(parts).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
            sevenz_sets.push((Arc::new(joined), pieces.iter().map(|(_, p)| *p).collect()));
        }
    }
    for (source, volumes) in &sevenz_sets {
        let volume_files: Arc<Vec<MediaFile>> = Arc::new(volumes.iter().map(|p| media_file(p)).collect());
        let unpacked = from_sevenz(source, &nzb.passwords, progress, &volume_files, volumes.len()).await?;
        consumed.extend(volumes.iter().map(|p| p.nzb_index));
        truncated |= unpacked.truncated;
        archived.extend(unpacked.members);
        if let Some(best) = best_video(&archived) {
            let contents = catalog(&archived, &consumed, truncated);
            return Ok(Outcome::Playable(release_of(best, &gaps, &files, &contents)?));
        }
    }

    // A ZIP file holds the film: stored, so it seeks as the posted file does, or deflated. A .epub is a
    // ZIP too but is a book, left for the browser; a ZIP that cannot be read does not end the search.
    let mut zip_refusal: Option<ReleaseError> = None;
    let zips = probed.iter().filter(|p| {
        p.kind == Kind::Zip && !p.names.iter().any(|n| detect::split_part(n).is_some() || detect::epub_by_name(n))
    });
    for p in zips.take(MAX_ZIPS) {
        let volume: Arc<Vec<MediaFile>> = Arc::new(vec![media_file(p)]);
        match from_zip(&(Arc::clone(&p.file) as Arc<dyn ReadAt>), progress, &volume).await {
            Ok(Some(unpacked)) => {
                consumed.insert(p.nzb_index);
                truncated |= unpacked.truncated;
                archived.extend(unpacked.members);
                if let Some(best) = best_video(&archived) {
                    let contents = catalog(&archived, &consumed, truncated);
                    return Ok(Outcome::Playable(release_of(best, &gaps, &files, &contents)?));
                }
            }
            Ok(None) => {}
            Err(why) => {
                zip_refusal.get_or_insert(why);
            }
        }
    }

    let contents = catalog(&archived, &consumed, truncated);
    if let Some(best) = best_video(&contents.entries) {
        return Ok(Outcome::Playable(release_of(best, &gaps, &files, &contents)?));
    }
    // Nothing played: a ZIP that was refused (encrypted, an unsupported method) is the reason worth giving.
    if let Some(why) = zip_refusal {
        return Err(why);
    }
    Ok(Outcome::Browse(contents))
}

/// What an archive holds: a row for each member that was looked into.
struct Listed {
    members: Vec<Entry>,
    /// The archive holds more files than were looked into.
    truncated: bool,
}

/// The members of a 7z archive. A video among them ends the search, as it did; without one the
/// members are the answer, unless some of them could not be opened at all.
async fn from_sevenz(
    source: &Arc<dyn ReadAt>,
    passwords: &[Password],
    progress: &Progress,
    files: &Arc<Vec<MediaFile>>,
    parts: usize,
) -> Result<Listed, ReleaseError> {
    progress.enter(Stage::Password, 0);
    let archive = sevenz::read_archive(source.as_ref(), passwords).await.map_err(seven_error)?;
    let candidates = archive.entries.iter().filter(|e| !e.is_dir).count();
    progress.enter(Stage::Contents, candidates.min(MAX_7Z_PROBED));
    let mut members: Vec<Entry> = Vec::new();
    let mut refusal: Option<ReleaseError> = None;
    // The password that worked so far (the one that opened an encrypted header, else the first to
    // open a file): tried first on the next encrypted file.
    let mut winner: Option<usize> = archive.header_password();
    // An encrypted file none of the passwords could be confirmed on.
    let mut unconfirmed = false;
    // Each opened entry may cost a packed read: look at a bounded number only.
    for (i, e) in archive.entries.iter().enumerate().filter(|(_, e)| !e.is_dir).take(MAX_7Z_PROBED) {
        progress.advance();
        let opened = if let Some(aes) = archive.aes_of(i) {
            if passwords.is_empty() {
                return Err(ReleaseError::NeedsPassword);
            }
            match open_encrypted(&archive, i, source, aes, passwords, &mut winner).await {
                Ok(Some(f)) => f,
                Ok(None) => {
                    unconfirmed = true;
                    continue;
                }
                Err(SevenZipError::Unsupported(m)) => {
                    refusal.get_or_insert(ReleaseError::Unsupported(m.to_owned()));
                    continue;
                }
                Err(other) => return Err(seven_error(other)),
            }
        } else {
            match archive.open(i, source, None) {
                Ok(f) => f,
                Err(SevenZipError::Unsupported(m)) => {
                    refusal.get_or_insert(ReleaseError::Unsupported(m.to_owned()));
                    continue;
                }
                Err(other) => return Err(seven_error(other)),
            }
        };
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let head = head.get(..got).unwrap_or_default();
        let packed = Packed {
            packing: Packing::SevenZip,
            compressed: archive.is_compressed(i),
            encrypted: archive.aes_of(i).is_some(),
        };
        members.push(entry_of(
            &e.name,
            e.size,
            (detect::sniff(head), detect::sniff_image(head)),
            packed,
            parts,
            opened,
            files,
        ));
    }
    let listed = Listed { members, truncated: candidates > MAX_7Z_PROBED };
    match (listed.members.iter().any(|m| m.class == Class::Video), refusal) {
        (true, _) => Ok(listed),
        (false, Some(r)) => Err(r),
        (false, None) if unconfirmed => Err(ReleaseError::WrongPassword),
        (false, None) => Ok(listed),
    }
}

/// What a ZIP file holds, for a release that posts its film in one. `Ok(None)`: the bytes are no ZIP
/// at all, so the file stays what it was (a plain file). The film is usually stored, not deflated
/// (video does not compress), which keeps every seek as cheap as in the posted file; a deflated one
/// is decoded front to back like a compressed RAR member.
async fn from_zip(
    source: &Arc<dyn ReadAt>,
    progress: &Progress,
    files: &Arc<Vec<MediaFile>>,
) -> Result<Option<Listed>, ReleaseError> {
    let zip = match Zip::open(Arc::clone(source)).await {
        Ok(z) => z,
        Err(ZipError::NotZip) => return Ok(None),
        Err(e) => return Err(zip_error(e)),
    };
    let mut candidates: Vec<&super::zip::ZipEntry> = zip.entries.iter().filter(|e| !e.is_dir()).collect();
    let truncated = candidates.len() > MAX_ZIP_PROBED;
    largest_first(&mut candidates, MAX_ZIP_PROBED, |e| e.size);
    progress.enter(Stage::Contents, candidates.len());
    let mut members: Vec<Entry> = Vec::new();
    let mut refusal: Option<ReleaseError> = None;
    for e in candidates {
        progress.advance();
        let opened = match zip.open_entry(e).await {
            Ok(f) => f,
            Err(ZipError::Unsupported(m)) => {
                refusal.get_or_insert(ReleaseError::Unsupported(format!("ZIP: {m}")));
                continue;
            }
            Err(other) => return Err(zip_error(other)),
        };
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let head = head.get(..got).unwrap_or_default();
        let packed = Packed { packing: Packing::Zip, compressed: e.is_compressed(), encrypted: false };
        members.push(entry_of(
            &e.name,
            e.size,
            (detect::sniff(head), detect::sniff_image(head)),
            packed,
            1,
            opened,
            files,
        ));
    }
    let listed = Listed { members, truncated };
    match (listed.members.iter().any(|m| m.class == Class::Video), refusal) {
        (false, Some(r)) => Err(r),
        _ => Ok(Some(listed)),
    }
}

fn zip_error(e: ZipError) -> ReleaseError {
    match e {
        // Said plainly: encryption is the one thing in a ZIP that cannot be read.
        ZipError::Unsupported("encryption") => ReleaseError::Unsupported("an encrypted ZIP archive".into()),
        ZipError::Unsupported(m) => ReleaseError::Unsupported(format!("ZIP: {m}")),
        ZipError::NotZip | ZipError::Read => ReleaseError::Corrupt("a ZIP file cannot be read".into()),
        other => ReleaseError::Corrupt(other.to_string()),
    }
}

fn seven_error(e: SevenZipError) -> ReleaseError {
    match e {
        SevenZipError::Unsupported(m) => ReleaseError::Unsupported(m.to_owned()),
        SevenZipError::Incomplete => ReleaseError::Incomplete("a 7z volume is missing".into()),
        SevenZipError::NeedsPassword => ReleaseError::NeedsPassword,
        SevenZipError::WrongPassword => ReleaseError::WrongPassword,
        other => ReleaseError::Corrupt(other.to_string()),
    }
}

/// Opens the encrypted file `index` with the first password under which its start is recognised as a
/// known file type (7z stores no check value for the key: a wrong one decrypts to noise). `None` when
/// none of the passwords is confirmed. `winner` is updated.
async fn open_encrypted(
    archive: &sevenz::Archive,
    index: usize,
    source: &Arc<dyn ReadAt>,
    aes: &AesInfo,
    passwords: &[Password],
    winner: &mut Option<usize>,
) -> Result<Option<Arc<dyn ReadAt>>, SevenZipError> {
    let order: Vec<usize> =
        winner.iter().copied().chain((0..passwords.len()).filter(|n| Some(*n) != *winner)).collect();
    for n in order {
        let Some(pw) = passwords.get(n) else { continue };
        let key = archive.key(n, aes, pw).await?;
        let Ok(file) = archive.open(index, source, Some(&key)) else { continue };
        if key_fits(archive.entries.get(index), &file).await {
            *winner = Some(n);
            return Ok(Some(file));
        }
    }
    Ok(None)
}

/// Largest 7z member read whole to check a key by its checksum.
const KEY_CHECK_BYTES: u64 = 1 << 20;

/// Whether `file`, decrypted with a key, shows the key is right. A small member with a checksum is
/// read whole and must match it, whatever it holds (a picture, a book, text). A larger one must start
/// like a container or a picture, since a wrong key reads as noise. A wrong key makes a compressed
/// stream fail to decode: that is a wrong key, not a broken archive.
async fn key_fits(entry: Option<&sevenz::Entry>, file: &Arc<dyn ReadAt>) -> bool {
    if let Some(crc) = entry.and_then(|e| e.crc)
        && file.len() <= KEY_CHECK_BYTES
        && let Ok(len) = usize::try_from(file.len())
    {
        let mut all = vec![0u8; len];
        return file.read_at(0, &mut all).await.is_ok_and(|got| got == len) && crate::usenet::crc32::crc32(&all) == crc;
    }
    let mut head = [0u8; HEAD_LEN];
    let Ok(got) = file.read_at(0, &mut head).await else { return false };
    let head = head.get(..got).unwrap_or_default();
    detect::sniff(head) != Kind::Other || detect::sniff_image(head).is_some_and(|i| i != detect::Image::Svg)
}

/// What a set of RAR volumes holds, and the volumes: they are the posted files the media comes from.
struct Unpacked<'a, D: Dialer> {
    members: Vec<Entry>,
    volumes: Vec<&'a Probed<D>>,
    truncated: bool,
}

/// What a RAR failure means for the release: the password outcomes are the player's own messages.
fn rar_error(e: RarError) -> ReleaseError {
    match e {
        RarError::Unsupported(m) => ReleaseError::Unsupported(m.to_owned()),
        RarError::MissingVolume => ReleaseError::Incomplete("a RAR volume is missing".into()),
        RarError::NeedsPassword => ReleaseError::NeedsPassword,
        RarError::WrongPassword => ReleaseError::WrongPassword,
        other => ReleaseError::Corrupt(other.to_string()),
    }
}

/// Cuts a list longer than `keep` down to its `keep` largest entries. A shorter one stays in order.
fn largest_first<T>(list: &mut Vec<T>, keep: usize, size: impl Fn(&T) -> u64) {
    if list.len() > keep {
        list.sort_by_key(|t| std::cmp::Reverse(size(t)));
        list.truncate(keep);
    }
}

async fn from_rar<'a, D: Dialer>(
    rars: &[&'a Probed<D>],
    passwords: &[Password],
    progress: &Progress,
) -> Result<Unpacked<'a, D>, ReleaseError> {
    let mut ordered: Vec<&Probed<D>> = rars.to_vec();
    ordered.sort_by_key(|p| (p.rank().unwrap_or(u64::MAX), p.nzb_index));
    progress.enter(Stage::Volumes, ordered.len());

    // The indexer's passwords, the one that fits is found once and used for every volume.
    let ring = KeyRing::new(passwords);
    let mut volumes: Vec<(&Probed<D>, Volume)> = Vec::with_capacity(ordered.len());
    let mut files = 0usize;
    // The first volume alone: it settles the password, and an archive that cannot be opened is
    // refused for the price of one. The others at once: each one's last block is in its last
    // article, so one after another they would cost a round trip and an article's time each.
    let (first, rest) = ordered.split_at(ordered.len().min(1));
    for p in std::iter::once(first).chain(rest.chunks(PROBE_PARALLEL)) {
        let read = join_all(p.iter().map(|p| read_counted(p, &ring, progress))).await;
        volumes_of(p, read, &mut volumes, &mut files)?;
    }
    // RAR5 records volume numbers (the first volume has none): they beat any naming.
    if volumes.iter().any(|(_, v)| v.number.is_some()) {
        volumes.sort_by_key(|(p, v)| (v.number.unwrap_or(0), p.nzb_index));
    }
    unpacked_of(volumes, ring, progress).await
}

/// The headers of volume `p`, counted as one step.
async fn read_counted<D: Dialer>(p: &Probed<D>, ring: &Arc<KeyRing>, progress: &Progress) -> Result<Volume, RarError> {
    let read = rar::read_volume_with(p.file.as_ref(), ring).await;
    progress.advance();
    read
}

/// Adds the volumes that were `read` of `probed`, or says why the release cannot be opened.
fn volumes_of<'a, D: Dialer>(
    probed: &[&'a Probed<D>],
    read: Vec<Result<Volume, RarError>>,
    volumes: &mut Vec<(&'a Probed<D>, Volume)>,
    files: &mut usize,
) -> Result<(), ReleaseError> {
    for (p, read) in probed.iter().zip(read) {
        match read {
            Ok(v) => {
                *files = files.saturating_add(v.files.len());
                if *files > MAX_RAR_FILES {
                    return Err(ReleaseError::Unsupported("a RAR release with this many files".into()));
                }
                volumes.push((p, v));
            }
            Err(e @ (RarError::Unsupported(_) | RarError::NeedsPassword | RarError::WrongPassword)) => {
                return Err(rar_error(e));
            }
            // Zeros stand in for articles a provider could not deliver, and they read as a corrupt
            // header: if any were zero-filled for that reason, the archive is not known to be bad.
            Err(_) if p.file.gaps.unavailable_articles.load(std::sync::atomic::Ordering::Relaxed) > 0 => {
                return Err(ReleaseError::Unavailable(
                    "a RAR volume could not be read: a provider could not be asked".into(),
                ));
            }
            Err(e) => return Err(ReleaseError::Incomplete(format!("a RAR volume cannot be read ({e})"))),
        }
    }
    Ok(())
}

/// What the volumes of a set, in order, hold together.
async fn unpacked_of<'a, D: Dialer>(
    volumes: Vec<(&'a Probed<D>, Volume)>,
    ring: Arc<KeyRing>,
    progress: &Progress,
) -> Result<Unpacked<'a, D>, ReleaseError> {
    let headers: Vec<Volume> = volumes.iter().map(|(_, v)| v.clone()).collect();
    let mut inner = rar::assemble(&headers).map_err(rar_error)?;
    let truncated = inner.len() > MAX_RAR_PROBED;
    largest_first(&mut inner, MAX_RAR_PROBED, |f| f.size);

    let sources: Vec<Arc<dyn ReadAt>> = volumes.iter().map(|(p, _)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
    // Encrypted files: settle which password opens them before anything is read.
    progress.enter(Stage::Password, 0);
    rar::choose_password(&inner, &sources, &ring).await.map_err(rar_error)?;
    progress.enter(Stage::Contents, inner.len());
    let media_files: Arc<Vec<MediaFile>> = Arc::new(
        volumes.iter().map(|(p, _)| MediaFile { name: p.name().to_owned(), layout: p.file.layout().clone() }).collect(),
    );
    let mut members = Vec::with_capacity(inner.len());
    for file in inner {
        progress.advance();
        let opened = file.open(&sources, &ring).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let head = head.get(..got).unwrap_or_default();
        let packed = Packed {
            packing: Packing::Rar,
            compressed: file.comp.is_some(),
            encrypted: file.pieces.iter().any(|p| p.crypt.is_some()),
        };
        members.push(entry_of(
            &file.name,
            file.size,
            (detect::sniff(head), detect::sniff_image(head)),
            packed,
            volumes.len(),
            opened,
            &media_files,
        ));
    }
    Ok(Unpacked { members, volumes: volumes.iter().map(|(p, _)| *p).collect(), truncated })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_shown_name_has_folders_and_no_controls() {
        assert_eq!(shown_name("\\Dir\\sub/file.txt"), "Dir/sub/file.txt");
        assert_eq!(shown_name("/a\u{202e}b\0c\n.txt"), "abc.txt");
        assert_eq!(shown_name(&"x".repeat(5000)).len(), MAX_NAME_SHOWN);
    }

    /// Read one after another, the volumes took nearly all of a start's time.
    #[tokio::test]
    async fn volumes_are_read_at_once_and_only_as_far_as_they_say_something() {
        let s = MockServer::new();
        let film = fake_mkv(90_000);
        let names: Vec<String> = (1..=9).map(|n| format!("f.part{n}.rar")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        // Five articles in each volume.
        let files = rar_release(&s, &film, &names, 2100);
        let bodies = || s.stats.bodies.load(std::sync::atomic::Ordering::SeqCst);
        let r = assemble(&Nzb::new(files), &fetcher(&s), 8).await.unwrap();
        assert_eq!(bodies(), 10, "the first article of each volume, and the end block of the last");
        assert_eq!((r.media_files.len(), read_all(&r).await == film), (9, true));
    }

    #[test]
    fn only_a_long_list_is_cut_and_the_largest_stay() {
        let mut short = vec![1u64, 3, 2];
        largest_first(&mut short, 3, |n| *n);
        assert_eq!(short, [1, 3, 2]);
        let mut long = vec![1u64, 4, 2, 3];
        largest_first(&mut long, 2, |n| *n);
        assert_eq!(long, [4, 3]);
    }
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::*;

    fn fetcher(s: &Arc<MockServer>) -> Arc<Fetcher<MockDialer>> {
        let slot = ProviderSlot {
            name: "p".into(),
            pool: Pool::new(
                MockDialer::new(s),
                PoolConfig {
                    open_base: Duration::from_millis(50),
                    busy_base: Duration::from_millis(50),
                    ..PoolConfig::new(6)
                },
            ),
        };
        Fetcher::new(
            vec![slot],
            FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 8 << 20,
            },
        )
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
        Nzb::new(files)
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
        let seen = Progress::default();
        let r = assemble_with(&nzb, &fetcher(&s), 2, &seen).await.unwrap();
        assert_eq!((r.name.as_str(), r.kind), ("Film.2020.mkv", Kind::Ebml));
        assert_eq!(r.packed, Packed { packing: Packing::Rar, compressed: false, encrypted: false });
        let last = seen.work().unwrap();
        assert_eq!((last.what, last.done, last.total), ("contents", 1, 1), "volumes, then what they hold");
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
    async fn an_encrypted_archive_without_an_offered_password_says_so() {
        let s = MockServer::new();
        let data = fake_mkv(2000);
        let mut p = piece("Film.mkv", 2000, &data, false, false);
        p.encrypted = true;
        let files = vec![post_file(&s, "c-", "Film.rar", &volume5(None, &[p], false), 700)];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::NeedsPassword);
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
        // Its only member is not a video: the answer counts it, which needed the unpacked bytes.
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::NoMedia(1));
        assert!(!e.to_string().contains("test.bin"), "{e}");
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
        assert_eq!(e, ReleaseError::NoMedia(1));
        assert!(!e.to_string().contains("readme"), "{e}");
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
    async fn a_provider_that_cannot_be_asked_is_not_an_incomplete_release() {
        let s = MockServer::new();
        let file = post_file(&s, "u-", "movie.mkv", &fake_mkv(3000), 700);
        // The provider turns every request away, for longer than a read is willing to wait.
        s.limit_next(10_000, 502);
        let e = assemble(&nzb(vec![file]), &fetcher(&s), 0).await.err().unwrap();
        assert!(matches!(e, ReleaseError::Unavailable(_)), "{e}");
        // The log line and the failure shown say so without a release name, and the code is its own.
        let shown = crate::stream::session::StreamFailure::from(&e);
        assert_eq!(shown.code, "usenet_unavailable");
        assert!(shown.message.contains("try again"), "{}", shown.message);
        assert!(!e.to_string().contains("incomplete"), "{e}");
    }

    #[tokio::test]
    async fn a_release_that_a_limit_only_delays_is_read_whole() {
        let s = MockServer::new();
        let film = fake_mkv(3000);
        let file = post_file(&s, "d-", "movie.mkv", &film, 700);
        s.limit_next(3, 502);
        let slot = ProviderSlot {
            name: "p".into(),
            pool: Pool::new(
                MockDialer::new(&s),
                PoolConfig {
                    open_base: Duration::from_millis(50),
                    busy_base: Duration::from_millis(50),
                    ..PoolConfig::new(6)
                },
            ),
        };
        let patient = Fetcher::new(
            vec![slot],
            FetchConfig { wait: Duration::from_secs(5), cache_bytes: 8 << 20, ..FetchConfig::default() },
        );
        let r = assemble(&nzb(vec![file]), &patient, 0).await.unwrap();
        assert_eq!(read_all(&r).await, film);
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
        for (archive, compressed) in [("film_copy.7z", false), ("film_lzma2.7z", true)] {
            let s = MockServer::new();
            let nzb = nzb(vec![
                post_file(&s, "n-", "movie.nfo", b"just text", 700),
                post_file(&s, "a-", "film.7z", &fixture(archive), 5000),
            ]);
            let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
            assert_eq!((r.name.as_str(), r.kind), ("film.mkv", Kind::Ebml), "{archive}");
            assert_eq!(r.packed, Packed { packing: Packing::SevenZip, compressed, encrypted: false }, "{archive}");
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
        for (archive, what) in [("ppmd.7z", "compression method"), ("solid.7z", "middle of a compressed block")] {
            let s = MockServer::new();
            let nzb = nzb(vec![post_file(&s, "a-", "x.7z", &fixture(archive), 5000)]);
            match assemble(&nzb, &fetcher(&s), 2).await {
                Err(ReleaseError::Unsupported(m)) => assert!(m.contains(what), "{archive}: {m}"),
                other => panic!("{archive}: {:?}", other.map(|r| r.name)),
            }
        }
    }

    // ---- encrypted 7z archives (docs/specs/streaming.md §18) ---------------------------------------

    fn enc_fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/7z-enc/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn the_film() -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/mkv/h264_aac_ac3_srt.mkv", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// An NZB of one archive (named `name`) that offers these passwords.
    fn encrypted_release(s: &Arc<MockServer>, archive: &str, passwords: &[&str]) -> Nzb {
        let mut n = nzb(vec![
            post_file(s, "n-", "movie.nfo", b"just text", 700),
            post_file(s, "a-", "film.7z", &enc_fixture(archive), 5000),
        ]);
        n.passwords = passwords.iter().map(|p| Password::new(p).unwrap()).collect();
        n
    }

    #[tokio::test]
    async fn an_encrypted_film_plays_with_the_password_the_indexer_offered() {
        // (archive, its password); the data is encrypted in all of them and the header in some.
        for (archive, pw) in
            [("film_copy_aes.7z", "s3cret-ü"), ("film_lzma2_aes.7z", "s3cret-ü"), ("film_hdr_aes.7z", "second")]
        {
            let s = MockServer::new();
            let r = assemble(&encrypted_release(&s, archive, &[pw]), &fetcher(&s), 2).await.unwrap();
            assert_eq!((r.name.as_str(), r.kind), ("Film.mkv", Kind::Ebml), "{archive}");
            assert!(read_all(&r).await == the_film(), "{archive}");
            // Several candidates, the right one last.
            let s = MockServer::new();
            let r = assemble(&encrypted_release(&s, archive, &["nope", "also no", pw]), &fetcher(&s), 2).await.unwrap();
            assert!(read_all(&r).await == the_film(), "{archive}");
        }
    }

    /// An encrypted 7z (7-Zip, AES, encrypted header, LZMA2, not solid) of two pictures and a text and
    /// no film: the right key is confirmed by each member's checksum, so the release is browsed. It used
    /// to be refused as `WrongPassword`, because only a film or an archive inside confirmed a key.
    #[tokio::test]
    async fn an_encrypted_7z_without_a_film_is_browsed_with_the_right_password() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let data = std::fs::read(format!("{fixtures}/release-pictures/pics_aes.7z")).unwrap();
        for passwords in [&["s7-pics"][..], &["nope", "s7-pics"]] {
            let s = MockServer::new();
            let mut n = nzb(vec![post_file(&s, "a-", "Pics.7z", &data, 700)]);
            n.passwords = passwords.iter().map(|p| Password::new(p).unwrap()).collect();
            let got = assemble_outcome(&n, &fetcher(&s), 2, &Progress::default(), &Recall::default()).await;
            let Ok(Outcome::Browse(c)) = got else { panic!("{passwords:?}: not browsed") };
            let names: Vec<(&str, Class)> = c.entries.iter().map(|e| (e.name.as_str(), e.class)).collect();
            assert_eq!(
                names,
                [("cover.webp", Class::Image), ("notes.txt", Class::Other), ("poster.gif", Class::Image)],
                "{passwords:?}"
            );
            let opened = c.open(0).await.unwrap();
            let mut webp = vec![0u8; usize::try_from(opened.reader.len()).unwrap()];
            opened.reader.read_at(0, &mut webp).await.unwrap();
            assert!(webp == std::fs::read(format!("{fixtures}/images/sample.webp")).unwrap());
        }
        // The header opens with no other key, so a wrong one is still refused.
        let s = MockServer::new();
        let mut n = nzb(vec![post_file(&s, "a-", "Pics.7z", &data, 700)]);
        n.passwords = vec![Password::new("nope").unwrap()];
        let got = assemble_outcome(&n, &fetcher(&s), 2, &Progress::default(), &Recall::default()).await;
        assert!(matches!(got, Err(ReleaseError::WrongPassword)));
    }

    #[tokio::test]
    async fn an_encrypted_film_in_split_volumes_plays() {
        let s = MockServer::new();
        let mut n = nzb((1..=5)
            .map(|k| {
                post_file(
                    &s,
                    &format!("v{k}-"),
                    &format!("film.7z.00{k}"),
                    &enc_fixture(&format!("film_copy_split.7z.00{k}")),
                    4000,
                )
            })
            .collect());
        n.passwords = vec![Password::new("s3cret-ü").unwrap()];
        let r = assemble(&n, &fetcher(&s), 2).await.unwrap();
        assert!(read_all(&r).await == the_film());
        assert_eq!(r.media_files.len(), 5);
    }

    #[tokio::test]
    async fn without_a_password_an_encrypted_release_asks_for_one_and_a_wrong_one_is_refused() {
        for archive in ["film_copy_aes.7z", "film_lzma2_aes.7z", "film_hdr_aes.7z"] {
            let s = MockServer::new();
            let e = assemble(&encrypted_release(&s, archive, &[]), &fetcher(&s), 2).await.err().unwrap();
            assert_eq!(e, ReleaseError::NeedsPassword, "{archive}");
            let s = MockServer::new();
            let e =
                assemble(&encrypted_release(&s, archive, &["wrong", "worse"]), &fetcher(&s), 2).await.err().unwrap();
            assert_eq!(e, ReleaseError::WrongPassword, "{archive}");
            // The secrets are in no message.
            let text = format!("{e:?} {e}");
            assert!(!text.contains("wrong") && !text.contains("worse"), "{text}");
        }
    }

    // ---- encrypted archives (docs/specs/streaming.md §18) -----------------------------------------

    const ENC_FILM: &[u8] = include_bytes!("../../tests/fixtures/rar-enc/film.mkv");

    macro_rules! enc {
        ($name:literal) => {
            include_bytes!(concat!("../../tests/fixtures/rar-enc/", $name)) as &[u8]
        };
    }

    /// An NZB of these (name, bytes) files that offers `passwords`.
    fn enc_nzb(s: &Arc<MockServer>, volumes: &[(&str, &[u8])], passwords: &[&str]) -> Nzb {
        let files = volumes
            .iter()
            .enumerate()
            .map(|(i, (name, bytes))| post_file(s, &format!("e{i}-"), name, bytes, 20_000))
            .collect();
        Nzb { files, passwords: passwords.iter().map(|p| Password::new(p).unwrap()).collect() }
    }

    #[tokio::test]
    async fn an_encrypted_release_plays_with_the_password_the_indexer_offered() {
        for (what, volumes, pw) in [
            ("RAR5 stored", vec![("Film.rar", enc!("rar5_p_m0.rar"))], "correct-horse-1"),
            ("RAR5 compressed, headers encrypted", vec![("Film.rar", enc!("rar5_hp_m3.rar"))], "Pässwört-ß1"),
            ("RAR4 compressed", vec![("Film.rar", enc!("rar4_p_m3.rar"))], "Pässwört-ß1"),
            ("RAR4 headers encrypted", vec![("Film.rar", enc!("rar4_hp_m0.rar"))], "correct-horse-1"),
        ] {
            let s = MockServer::new();
            // The right one is the last of several the NZB offers.
            let r = assemble(&enc_nzb(&s, &volumes, &["nope", "also-nope", pw]), &fetcher(&s), 2)
                .await
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((r.name.as_str(), r.kind), ("film.mkv", Kind::Ebml), "{what}");
            assert!(read_all(&r).await == ENC_FILM, "{what}: the film's bytes");
        }
    }

    #[tokio::test]
    async fn a_split_encrypted_release_plays_whatever_order_the_nzb_lists_it_in() {
        let s = MockServer::new();
        let vols = [
            ("Film.part3.rar", enc!("rar5_split_m0.part3.rar")),
            ("Film.part1.rar", enc!("rar5_split_m0.part1.rar")),
            ("Film.part2.rar", enc!("rar5_split_m0.part2.rar")),
        ];
        let r = assemble(&enc_nzb(&s, &vols, &["correct-horse-1"]), &fetcher(&s), 2).await.unwrap();
        assert!(read_all(&r).await == ENC_FILM);
    }

    #[tokio::test]
    async fn an_encrypted_release_says_whether_a_password_is_missing_or_does_not_fit() {
        for (what, volumes) in [
            ("RAR5", vec![("Film.rar", enc!("rar5_p_m0.rar"))]),
            ("RAR5 headers", vec![("Film.rar", enc!("rar5_hp_m0.rar"))]),
            ("RAR4", vec![("Film.rar", enc!("rar4_p_m0.rar"))]),
            ("RAR4 headers", vec![("Film.rar", enc!("rar4_hp_m0.rar"))]),
        ] {
            let s = MockServer::new();
            let none = assemble(&enc_nzb(&s, &volumes, &[]), &fetcher(&s), 0).await.err().unwrap();
            assert_eq!(none, ReleaseError::NeedsPassword, "{what}");
            let wrong = assemble(&enc_nzb(&s, &volumes, &["wrong-1", "wrong-2"]), &fetcher(&s), 0).await.err().unwrap();
            assert_eq!(wrong, ReleaseError::WrongPassword, "{what}");
        }
    }

    #[tokio::test]
    async fn a_password_is_never_in_an_error_or_a_debug_print() {
        let s = MockServer::new();
        let nzb = enc_nzb(&s, &[("Film.rar", enc!("rar5_p_m0.rar"))], &["very-secret-1"]);
        assert!(!format!("{nzb:?}").contains("very-secret-1"));
        let e = assemble(&nzb, &fetcher(&s), 0).await.err().unwrap();
        assert!(!format!("{e:?} {e}").contains("very-secret-1"));
    }

    // ---- a film in a ZIP file (docs/specs/streaming.md, ZIP) --------------------------------------

    use crate::vfs::zip::tests::{build, build64};

    #[tokio::test]
    async fn a_film_stored_in_a_zip_plays_and_seeks_in_the_posted_file() {
        let s = MockServer::new();
        let film = fake_mkv(40_000);
        let zip = build(&[("Film/readme.txt", b"read me read me read me", true), ("Film/film.mkv", &film, false)]);
        let nzb = nzb(vec![
            post_file(&s, "n-", "movie.nfo", b"just text, nothing to play here", 700),
            post_file(&s, "z-", "film.zip", &zip, 5000),
        ]);
        let r = assemble(&nzb, &fetcher(&s), 2).await.unwrap();
        assert_eq!((r.name.as_str(), r.kind), ("Film/film.mkv", Kind::Ebml));
        assert_eq!(r.packed, Packed { packing: Packing::Zip, compressed: false, encrypted: false });
        assert_eq!(read_all(&r).await, film);
        assert_eq!(r.media_files.len(), 1, "the zip is the posted file the media comes from");
        let mut b = [0u8; 50];
        r.media.read_at(30_000, &mut b).await.unwrap();
        assert_eq!(b[..], film[30_000..30_050]);
    }

    #[tokio::test]
    async fn a_film_deflated_in_a_zip_plays_front_to_back() {
        let s = MockServer::new();
        let film = fake_mkv(30_000);
        let zip = build(&[("film.mkv", &film, true)]);
        let r = assemble(&nzb(vec![post_file(&s, "z-", "film.zip", &zip, 5000)]), &fetcher(&s), 2).await.unwrap();
        assert_eq!(r.packed, Packed { packing: Packing::Zip, compressed: true, encrypted: false });
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn a_zip64_film_plays() {
        let s = MockServer::new();
        let film = fake_mkv(20_000);
        let zip = build64(&[("film.mkv", &film, false)]);
        let r = assemble(&nzb(vec![post_file(&s, "z-", "film.zip", &zip, 5000)]), &fetcher(&s), 2).await.unwrap();
        assert_eq!(read_all(&r).await, film);
    }

    #[tokio::test]
    async fn an_encrypted_zip_is_refused_in_plain_words() {
        let s = MockServer::new();
        let mut zip = build(&[("film.mkv", &fake_mkv(10_000), false)]);
        let dir = zip.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        zip[dir + 8] |= 1;
        let e = assemble(&nzb(vec![post_file(&s, "z-", "film.zip", &zip, 5000)]), &fetcher(&s), 2).await.err().unwrap();
        assert_eq!(e, ReleaseError::Unsupported("an encrypted ZIP archive".into()));
    }

    #[tokio::test]
    async fn a_zip_of_documents_is_listed_not_played_and_an_epub_is_left_alone() {
        let s = MockServer::new();
        let zip = build(&[("notes/a.txt", b"aaaaaaaaaaaaaaaa", true), ("notes/b.txt", b"bbbbbbbbbbbbbbbbbbb", false)]);
        let nzb = nzb(vec![post_file(&s, "z-", "notes.zip", &zip, 5000), post_file(&s, "e-", "book.epub", &zip, 5000)]);
        match assemble_outcome(&nzb, &fetcher(&s), 2, &Progress::default(), &Recall::default()).await.unwrap() {
            Outcome::Browse(c) => {
                let names: Vec<&str> = c.entries.iter().map(|e| e.name.as_str()).collect();
                assert!(names.contains(&"notes/a.txt") && names.contains(&"notes/b.txt"), "{names:?}");
                assert!(names.contains(&"book.epub"), "the epub stays a book: {names:?}");
                assert!(!names.contains(&"notes.zip"), "the opened zip is its members");
            }
            Outcome::Playable(_) => panic!("no video here"),
        }
    }

    #[tokio::test]
    async fn bytes_that_are_no_zip_stay_a_plain_file() {
        let s = MockServer::new();
        let files = vec![post_file(&s, "z-", "x.zip", b"PK\x03\x04 not really a zip at all.........", 700)];
        let e = assemble(&nzb(files), &fetcher(&s), 0).await.err().unwrap();
        assert_eq!(e, ReleaseError::Unsupported("the release is a zip archive".into()));
    }
}
