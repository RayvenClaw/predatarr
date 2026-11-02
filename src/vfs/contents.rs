//! What a release holds, file by file (docs/specs/streaming.md §22): the catalog the stream page
//! shows as a file browser. Names are the post's or the archive's; what a file *is* comes from its
//! first bytes where they were read.

use std::sync::Arc;

use futures_util::future::BoxFuture;

use super::article_file::Gaps;
use super::detect::{self, Image, Kind};
use super::read::ReadAt;
use super::release::{MediaFile, Packed};

/// Rows the page is sent; the rest is reported as cut.
pub const MAX_LISTED: usize = 5_000;

/// What the page can do with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A container the streamer opens: play it.
    Video,
    /// A picture a browser shows: view it.
    Image,
    /// A book: read it.
    Epub,
    /// Everything else: listed, nothing more.
    Other,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Video => "video",
            Class::Image => "image",
            Class::Epub => "epub",
            Class::Other => "other",
        }
    }
}

/// The class of a file whose first bytes were read.
pub fn classify(name: &str, kind: Kind, image: Option<Image>) -> Class {
    // A picture first: an AVIF starts like an MP4.
    if image.is_some() {
        Class::Image
    } else if kind.is_media() {
        Class::Video
    } else if kind == Kind::Other && detect::svg_by_name(name) {
        // Text has no magic number and its first kilobyte may be all comment; opening checks it.
        Class::Image
    } else if kind == Kind::Zip && detect::epub_by_name(name) {
        Class::Epub
    } else {
        Class::Other
    }
}

/// The class of a file that is not downloaded to look at: its name is all there is.
pub fn classify_by_name(name: &str) -> Class {
    if detect::image_by_name(name) {
        Class::Image
    } else if detect::epub_by_name(name) {
        Class::Epub
    } else {
        Class::Other
    }
}

/// Where the bytes of an entry come from.
#[derive(Clone)]
pub(super) enum Source {
    /// Readable now.
    Open { reader: Arc<dyn ReadAt>, files: Arc<Vec<MediaFile>> },
    /// A posted file nobody has looked into: its first article is fetched when it is opened.
    Posted(usize),
}

/// One file of a release.
#[derive(Clone)]
pub struct Entry {
    /// The path the post or the archive gives it, `/` separated.
    pub name: String,
    pub size: u64,
    /// `false` for a file not looked into: the size is the encoded size of its articles.
    pub exact: bool,
    pub class: Class,
    /// What its first bytes showed; `Other` when they were not read.
    pub kind: Kind,
    pub packed: Packed,
    /// The posted files it is made of (every volume of an archive, every piece of a split file).
    pub parts: usize,
    pub(super) source: Source,
}

impl Entry {
    /// The posted files the entry's bytes come from, for the health check. Empty for a file not yet
    /// looked into.
    pub fn media_files(&self) -> Arc<Vec<MediaFile>> {
        match &self.source {
            Source::Open { files, .. } => Arc::clone(files),
            Source::Posted(_) => Arc::default(),
        }
    }

    /// The reader, if the entry was opened already.
    pub(super) fn reader(&self) -> Option<Arc<dyn ReadAt>> {
        match &self.source {
            Source::Open { reader, .. } => Some(Arc::clone(reader)),
            Source::Posted(_) => None,
        }
    }
}

/// A file of the NZB opened after the fact, and where its zero-filled articles are counted.
pub type PostedFile = (Arc<dyn ReadAt>, Arc<Gaps>);

/// Opens files of the NZB that were not looked into while the release was read.
pub trait Posted: Send + Sync {
    /// The file `index` of the NZB, or `None` when no provider has its first article.
    fn open(&self, index: usize) -> BoxFuture<'_, Option<PostedFile>>;
}

/// A file ready to be read.
pub struct Opened {
    pub reader: Arc<dyn ReadAt>,
    /// Where zeros stand in for articles nobody had: compare before and after a read.
    pub gaps: Vec<Arc<Gaps>>,
}

impl Opened {
    pub fn gap_bytes(&self) -> u64 {
        self.gaps.iter().fold(0u64, |a, g| a.saturating_add(g.bytes.load(std::sync::atomic::Ordering::Relaxed)))
    }
}

/// Every file of a release, sorted by name.
pub struct Contents {
    pub entries: Vec<Entry>,
    /// Some files were left out (a release with more than the streamer looks into).
    pub truncated: bool,
    gaps: Vec<Arc<Gaps>>,
    posted: Arc<dyn Posted>,
}

/// Why a file could not be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    #[error("no such file")]
    Missing,
    #[error("no provider has the file")]
    Unavailable,
}

impl Contents {
    pub(super) fn new(mut entries: Vec<Entry>, truncated: bool, gaps: Vec<Arc<Gaps>>, posted: Arc<dyn Posted>) -> Self {
        entries.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
        Contents { entries, truncated, gaps, posted }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: usize) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// Where zeros stand in for articles nobody had, over the files looked into.
    pub fn gaps(&self) -> &[Arc<Gaps>] {
        &self.gaps
    }

    /// Entries per class, for the diagnostics (which name nothing).
    pub fn counts(&self) -> [usize; 4] {
        let mut c = [0usize; 4];
        for e in &self.entries {
            let slot = match e.class {
                Class::Video => 0,
                Class::Image => 1,
                Class::Epub => 2,
                Class::Other => 3,
            };
            if let Some(n) = c.get_mut(slot) {
                *n = n.saturating_add(1);
            }
        }
        c
    }

    /// Entry `id` ready to be read.
    pub async fn open(&self, id: usize) -> Result<Opened, OpenError> {
        let entry = self.entries.get(id).ok_or(OpenError::Missing)?;
        match &entry.source {
            Source::Open { reader, .. } => Ok(Opened { reader: Arc::clone(reader), gaps: self.gaps.clone() }),
            Source::Posted(index) => {
                let (reader, gaps) = self.posted.open(*index).await.ok_or(OpenError::Unavailable)?;
                Ok(Opened { reader, gaps: vec![gaps] })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_what_its_bytes_say_and_the_name_only_when_nothing_was_read() {
        assert_eq!(classify("a.mkv", Kind::Ebml, None), Class::Video);
        assert_eq!(classify("a.txt", Kind::Other, Some(Image::Png)), Class::Image, "the bytes beat the name");
        assert_eq!(classify("a.jpg", Kind::Other, None), Class::Other, "a name alone does not make a picture");
        assert_eq!(classify("a.svg", Kind::Other, None), Class::Image, "but text has no magic number");
        assert_eq!(classify("a.avif", Kind::Mp4, Some(Image::Avif)), Class::Image, "an AVIF is no film");
        assert_eq!(classify("book.EPUB", Kind::Zip, None), Class::Epub);
        assert_eq!(classify("data.zip", Kind::Zip, None), Class::Other);
        assert_eq!(classify_by_name("dir/cover.JPG"), Class::Image);
        assert_eq!(classify_by_name("a.svg"), Class::Image);
        assert_eq!(classify_by_name("b.epub"), Class::Epub);
        assert_eq!(classify_by_name("a8f3k2"), Class::Other);
    }
}
