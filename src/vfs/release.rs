//! From an NZB to one seekable media file (docs/specs/streaming.md §7.6): probe every file, tell
//! them apart by their first bytes, and open the media file directly, inside RAR volumes, or
//! across split pieces.

use std::sync::Arc;

use futures_util::future::join_all;

use super::article_file::{ArticleFile, Gaps};
use super::detect::{self, Kind};
use super::layout::FileLayout;
use super::progress::{Progress, Stage};
use super::rar::{self, RarError, Volume};
use super::rarcrypt::KeyRing;
use super::read::{Composite, ReadAt};
use super::recall::{FILE_LIMIT, KnownFile, Recall, Tape};
use super::sevenz::{self, SevenZipError};
use super::sevenzcrypt::AesInfo;
use crate::usenet::fetch::Fetcher;
use crate::usenet::nzb::{Nzb, NzbFile, Password};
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
/// File headers of a whole RAR release. A volume holds thousands, and a release can name the same
/// small article as every one of its volumes.
const MAX_RAR_FILES: usize = 100_000;
/// Files of a RAR release looked into, the largest first. Each costs a read.
const MAX_RAR_PROBED: usize = 2000;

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
}

impl Packing {
    pub fn name(self) -> &'static str {
        match self {
            Packing::File => "file",
            Packing::Split => "split",
            Packing::Rar => "rar",
            Packing::SevenZip => "7z",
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
}

/// A posted file that carries part of the media.
#[derive(Debug, Clone)]
pub struct MediaFile {
    pub name: String,
    pub layout: FileLayout,
}

/// An archive source and the posted files it is made of.
type ArchiveSet<'a, D> = (Arc<dyn ReadAt>, Vec<&'a Probed<D>>);

/// The best media member of an archive so far.
type Member = (u64, String, Kind, Arc<dyn ReadAt>, Packed);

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

async fn probe_counted<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
    progress: &Progress,
    recall: &Recall,
) -> Option<Probed<D>> {
    let known = recall.file(index).and_then(|k| probed_from(fetcher, index, file, readahead, k));
    let probed = match known {
        Some(p) => Some(p),
        None => probe(fetcher, index, file, readahead, recall).await,
    };
    progress.advance();
    probed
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
        file: Arc::new(ArticleFile::new(Arc::clone(fetcher), layout, readahead).with_tape(known.tape)),
    })
}

async fn probe<D: Dialer>(
    fetcher: &Arc<Fetcher<D>>,
    index: usize,
    file: &NzbFile,
    readahead: u32,
    recall: &Recall,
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
    let tape = Arc::new(Tape::new(FILE_LIMIT));
    // Without its first bytes the file is not known: the next start looks at it again.
    if !head.is_empty() {
        tape.keep(0, &head);
        let part_size = layout.part_size();
        recall.add_file(index, KnownFile { size, part_size, yenc_name: yenc_name.clone(), tape: Arc::clone(&tape) });
    }
    Some(Probed {
        nzb_index: index,
        names: names_of(file, &yenc_name),
        size,
        kind: detect::sniff(&head),
        file: Arc::new(ArticleFile::new(Arc::clone(fetcher), layout, readahead).with_tape(tape)),
    })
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

/// [`assemble_with`], using what `recall` knows and adding what it learns.
pub async fn assemble_recalled<D: Dialer>(
    nzb: &Nzb,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    progress: &Progress,
    recall: &Recall,
) -> Result<Release, ReleaseError> {
    let (wanted, skipped): (Vec<_>, Vec<_>) = nzb.files.iter().enumerate().partition(|(_, f)| !skipped_by_name(f));
    let skipped_names: Vec<String> =
        skipped.iter().filter_map(|(_, f)| f.name_from_subject().map(str::to_owned)).collect();
    if wanted.len() > MAX_PROBED_FILES {
        return Err(ReleaseError::Unsupported(format!("the release has more than {MAX_PROBED_FILES} files")));
    }
    progress.enter(Stage::Files, wanted.len());
    let mut probed: Vec<Probed<D>> = Vec::new();
    for chunk in wanted.chunks(PROBE_PARALLEL) {
        let results =
            join_all(chunk.iter().map(|(i, f)| probe_counted(fetcher, *i, f, readahead, progress, recall))).await;
        probed.extend(results.into_iter().flatten());
    }
    if probed.is_empty() && !skipped_names.is_empty() && wanted.is_empty() {
        return Err(ReleaseError::NoMedia(skipped_names.len()));
    }
    if probed.is_empty() {
        return Err(ReleaseError::Incomplete("no file of the release could be read from any provider".into()));
    }
    let files: Vec<FileInfo> =
        probed.iter().map(|p| FileInfo { name: p.name().to_owned(), size: p.size, kind: p.kind }).collect();
    let gaps: Vec<Arc<Gaps>> = probed.iter().map(|p| Arc::clone(&p.file.gaps)).collect();
    let done = |name: String, kind: Kind, packed: Packed, media: Arc<dyn ReadAt>, media_files: Vec<MediaFile>| {
        Release { name, kind, packed, media, gaps: gaps.clone(), files: files.clone(), media_files }
    };
    let media_file = |p: &Probed<D>| MediaFile { name: p.name().to_owned(), layout: p.file.layout().clone() };

    let mut found: Vec<String> = Vec::new();

    // A RAR set holds the film; a plain media file next to it is a sample.
    let rars: Vec<&Probed<D>> = probed.iter().filter(|p| p.kind == Kind::Rar).collect();
    if !rars.is_empty() {
        match from_rar(&rars, &nzb.passwords, progress).await? {
            Ok(((_, name, kind, media, packed), volumes)) => {
                let media_files = volumes.iter().map(|p| media_file(p)).collect();
                return Ok(done(name, kind, packed, media, media_files));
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
        match from_sevenz(source, &nzb.passwords, progress).await? {
            Ok((_, name, kind, media, packed)) => {
                let media_files = volumes.iter().map(|p| media_file(p)).collect();
                return Ok(done(name, kind, packed, media, media_files));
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
                best = Some((size, done(stem, kind, Packed::plain(Packing::Split), Arc::new(joined), media_files)));
            }
        }
    }

    // Plain media files.
    for p in probed.iter().filter(|p| p.kind.is_media()) {
        if best.as_ref().is_none_or(|(s, _)| p.size > *s) {
            best = Some((
                p.size,
                done(
                    p.name().to_owned(),
                    p.kind,
                    Packed::plain(Packing::File),
                    Arc::clone(&p.file) as Arc<dyn ReadAt>,
                    vec![media_file(p)],
                ),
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
    Err(ReleaseError::NoMedia(found.len()))
}

/// The media file inside a 7z archive. The inner `Err` carries the names of what it holds when
/// none of it is playable.
async fn from_sevenz(
    source: &Arc<dyn ReadAt>,
    passwords: &[Password],
    progress: &Progress,
) -> Result<Result<Member, Vec<String>>, ReleaseError> {
    progress.enter(Stage::Password, 0);
    let archive = sevenz::read_archive(source.as_ref(), passwords).await.map_err(seven_error)?;
    progress.enter(Stage::Contents, archive.entries.iter().filter(|e| !e.is_dir).take(MAX_7Z_PROBED).count());
    let mut names = Vec::new();
    let mut best: Option<Member> = None;
    let mut refusal: Option<ReleaseError> = None;
    // The password that worked so far (the one that opened an encrypted header, else the first to
    // open a file): tried first on the next encrypted file.
    let mut winner: Option<usize> = archive.header_password();
    // An encrypted file none of the passwords could be confirmed on.
    let mut unconfirmed = false;
    // Each opened entry may cost a packed read: look at a bounded number only.
    for (i, e) in archive.entries.iter().enumerate().filter(|(_, e)| !e.is_dir).take(MAX_7Z_PROBED) {
        progress.advance();
        names.push(e.name.clone());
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
        let kind = detect::sniff(head.get(..got).unwrap_or_default());
        if kind.is_media() && best.as_ref().is_none_or(|(s, ..)| e.size > *s) {
            let packed = Packed {
                packing: Packing::SevenZip,
                compressed: archive.is_compressed(i),
                encrypted: archive.aes_of(i).is_some(),
            };
            best = Some((e.size, e.name.clone(), kind, opened, packed));
        }
    }
    match (best, refusal) {
        (Some(member), _) => Ok(Ok(member)),
        (None, Some(r)) => Err(r),
        (None, None) if unconfirmed => Err(ReleaseError::WrongPassword),
        (None, None) => Ok(Err(names)),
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
        let mut head = [0u8; HEAD_LEN];
        // A wrong key makes a compressed stream fail to decode: that is a wrong key, not a broken archive.
        let Ok(got) = file.read_at(0, &mut head).await else { continue };
        if detect::sniff(head.get(..got).unwrap_or_default()) != Kind::Other {
            *winner = Some(n);
            return Ok(Some(file));
        }
    }
    Ok(None)
}

/// The media file inside a set of RAR volumes. The inner `Err` carries the names of what the
/// archive holds when none of it is playable.
/// The volumes are returned too: they are the posted files the media comes from.
type RarMedia<'a, D> = (Member, Vec<&'a Probed<D>>);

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
) -> Result<Result<RarMedia<'a, D>, Vec<String>>, ReleaseError> {
    let mut ordered: Vec<&Probed<D>> = rars.to_vec();
    ordered.sort_by_key(|p| (p.rank().unwrap_or(u64::MAX), p.nzb_index));
    progress.enter(Stage::Volumes, ordered.len());

    // The indexer's passwords, the one that fits is found once and used for every volume.
    let ring = KeyRing::new(passwords);
    let mut volumes: Vec<(&Probed<D>, Volume)> = Vec::with_capacity(ordered.len());
    let mut files = 0usize;
    for p in ordered {
        match rar::read_volume_with(p.file.as_ref(), &ring).await {
            Ok(v) => {
                files = files.saturating_add(v.files.len());
                if files > MAX_RAR_FILES {
                    return Err(ReleaseError::Unsupported("a RAR release with this many files".into()));
                }
                volumes.push((p, v));
            }
            Err(e @ (RarError::Unsupported(_) | RarError::NeedsPassword | RarError::WrongPassword)) => {
                return Err(rar_error(e));
            }
            Err(e) => return Err(ReleaseError::Incomplete(format!("a RAR volume cannot be read ({e})"))),
        }
        progress.advance();
    }
    // RAR5 records volume numbers (the first volume has none): they beat any naming.
    if volumes.iter().any(|(_, v)| v.number.is_some()) {
        volumes.sort_by_key(|(p, v)| (v.number.unwrap_or(0), p.nzb_index));
    }
    let headers: Vec<Volume> = volumes.iter().map(|(_, v)| v.clone()).collect();
    let mut inner = rar::assemble(&headers).map_err(rar_error)?;
    largest_first(&mut inner, MAX_RAR_PROBED, |f| f.size);

    let sources: Vec<Arc<dyn ReadAt>> = volumes.iter().map(|(p, _)| Arc::clone(&p.file) as Arc<dyn ReadAt>).collect();
    // Encrypted files: settle which password opens them before anything is read.
    progress.enter(Stage::Password, 0);
    rar::choose_password(&inner, &sources, &ring).await.map_err(rar_error)?;
    progress.enter(Stage::Contents, inner.len());
    let mut names = Vec::new();
    let mut best: Option<Member> = None;
    for file in inner {
        progress.advance();
        names.push(file.name.clone());
        let opened = file.open(&sources, &ring).map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let mut head = [0u8; HEAD_LEN];
        let got = opened.read_at(0, &mut head).await.map_err(|e| ReleaseError::Corrupt(e.to_string()))?;
        let kind = detect::sniff(head.get(..got).unwrap_or_default());
        if kind.is_media() && best.as_ref().is_none_or(|(s, ..)| file.size > *s) {
            let packed = Packed {
                packing: Packing::Rar,
                compressed: file.comp.is_some(),
                encrypted: file.pieces.iter().any(|p| p.crypt.is_some()),
            };
            best = Some((file.size, file.name.clone(), kind, opened, packed));
        }
    }
    Ok(match best {
        Some(member) => Ok((member, volumes.iter().map(|(p, _)| *p).collect())),
        None => Err(names),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Duration;

    use super::*;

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
}
