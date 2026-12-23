//! An EPUB book (docs/specs/streaming.md §22.4): the package file, the table of contents, chapters as
//! blocks and the pictures of the book. Read from a ZIP of someone else's making, so every size is
//! bounded and a path that leaves the book is ignored. Nothing of the publisher's markup is passed on
//! (see [`super::epubtext`]).

use std::collections::HashMap;
use std::sync::Arc;

use quick_xml::events::Event;
use serde::Serialize;

use super::detect::{self, Image};
use super::epubtext::{self, EpubBlock, attr, entity, lenient, local};
use super::read::ReadAt;
use super::zip::{Zip, ZipError};

const MAX_CONTAINER: u64 = 64 << 10;
const MAX_PACKAGE: u64 = 4 << 20;
const MAX_CONTENTS: u64 = 4 << 20;
/// A chapter's XHTML, inflated.
pub const MAX_CHAPTER: u64 = 4 << 20;
/// A picture of the book.
pub const MAX_PICTURE: u64 = 32 << 20;
const MAX_MANIFEST: usize = 10_000;
const MAX_SPINE: usize = 5_000;
const MAX_AUTHORS: usize = 8;
const MAX_TEXT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EpubError {
    #[error("not an EPUB book")]
    NotEpub,
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    #[error("damaged book: {0}")]
    Corrupt(&'static str),
    #[error("too large to open here")]
    TooLarge,
    #[error("the data could not be read")]
    Read,
    #[error("no such part")]
    Missing,
    /// A resource of the book that a page cannot show as a picture.
    #[error("not a picture this page shows")]
    NotPicture,
}

impl From<ZipError> for EpubError {
    fn from(e: ZipError) -> Self {
        match e {
            ZipError::NotZip => EpubError::NotEpub,
            ZipError::Unsupported(w) => EpubError::Unsupported(w),
            ZipError::Corrupt(w) => EpubError::Corrupt(w),
            ZipError::TooLarge => EpubError::TooLarge,
            ZipError::Read => EpubError::Read,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct EpubChapterRef {
    pub index: usize,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct EpubInfo {
    pub title: String,
    pub authors: Vec<String>,
    pub language: String,
    pub chapters: Vec<EpubChapterRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct EpubChapter {
    pub title: String,
    pub blocks: Vec<EpubBlock>,
    /// The chapter was longer than what is shown.
    pub cut: bool,
}

#[derive(Debug)]
struct Item {
    /// The entry's name in the ZIP.
    path: String,
    media_type: String,
}

pub struct Epub {
    zip: Zip,
    title: String,
    authors: Vec<String>,
    language: String,
    manifest: Vec<Item>,
    by_path: HashMap<String, usize>,
    /// Manifest indices in reading order.
    spine: Vec<usize>,
    /// What the table of contents calls each spine item.
    titles: Vec<Option<String>>,
}

fn cap(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TEXT).collect()
}

/// `href` as an entry name, relative to the directory `dir` ("" or ending in `/`). `None` for a
/// reference that leaves the book or is not a path (a URL with a scheme).
pub fn resolve(dir: &str, href: &str) -> Option<String> {
    let href = href.split(['#', '?']).next().unwrap_or("");
    if href.is_empty() || href.contains(':') || href.starts_with("//") {
        return None;
    }
    let decoded = percent_decode(href);
    let mut parts: Vec<&str> = if decoded.starts_with('/') { Vec::new() } else { dir.split('/').collect() };
    parts.retain(|p| !p.is_empty());
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let path = parts.join("/");
    (!path.is_empty() && !path.contains('\0')).then_some(path)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        let hex = |k: usize| b.get(k).and_then(|d| char::from(*d).to_digit(16));
        match (c, hex(i.saturating_add(1)), hex(i.saturating_add(2))) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h.saturating_mul(16).saturating_add(l)).unwrap_or(b'?'));
                i = i.saturating_add(3);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Adds what the entity `name` stands for, if the table knows it.
fn push_entity(out: &mut String, name: &str) {
    if let Some(c) = entity(name) {
        out.push(c);
    }
}

struct Package {
    title: String,
    authors: Vec<String>,
    language: String,
    /// (id, href, media type, properties)
    items: Vec<(String, String, String, String)>,
    spine: Vec<String>,
    toc_id: Option<String>,
}

fn parse_package(xml: &[u8]) -> Result<Package, EpubError> {
    let text = String::from_utf8_lossy(xml);
    let mut reader = lenient(&text);
    let mut p = Package {
        title: String::new(),
        authors: Vec::new(),
        language: String::new(),
        items: Vec::new(),
        spine: Vec::new(),
        toc_id: None,
    };
    let mut buf = Vec::new();
    // Which metadata element's text is being collected.
    let mut into: Option<&'static str> = None;
    let mut collected = String::new();
    loop {
        buf.clear();
        let ev = reader.read_event_into(&mut buf).map_err(|_| EpubError::Corrupt("the package file is not XML"))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                let name = local(e.name().as_ref());
                match name.as_str() {
                    "title" if is_start && p.title.is_empty() => {
                        into = Some("title");
                        collected.clear();
                    }
                    "creator" if is_start && p.authors.len() < MAX_AUTHORS => {
                        into = Some("creator");
                        collected.clear();
                    }
                    "language" if is_start && p.language.is_empty() => {
                        into = Some("language");
                        collected.clear();
                    }
                    "item" if p.items.len() < MAX_MANIFEST => {
                        if let (Some(id), Some(href)) = (attr(e, "id"), attr(e, "href")) {
                            p.items.push((
                                id,
                                href,
                                attr(e, "media-type").unwrap_or_default(),
                                attr(e, "properties").unwrap_or_default(),
                            ));
                        }
                    }
                    "spine" => p.toc_id = attr(e, "toc"),
                    "itemref" if p.spine.len() < MAX_SPINE => {
                        if let Some(idref) = attr(e, "idref") {
                            p.spine.push(idref);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(ref t) if into.is_some() && collected.len() < MAX_TEXT * 4 => collected.push_str(t),
            Event::GeneralRef(ref r) if into.is_some() => push_entity(&mut collected, r),
            Event::End(_) => {
                if let Some(what) = into.take() {
                    let value = cap(&collected);
                    if !value.is_empty() {
                        match what {
                            "title" => p.title = value,
                            "creator" => p.authors.push(value),
                            _ => p.language = value,
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(p)
}

/// (target, label) pairs of an EPUB 3 navigation document's table of contents.
fn parse_nav(xml: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(xml);
    let mut reader = lenient(&text);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut in_toc = false;
    let mut nav_depth = 0u32;
    let mut href: Option<String> = None;
    let mut label = String::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) => match local(e.name().as_ref()).as_str() {
                "nav" => {
                    nav_depth = nav_depth.saturating_add(1);
                    if attr(e, "type").is_some_and(|t| t.split_whitespace().any(|w| w == "toc")) {
                        in_toc = true;
                    }
                }
                "a" if in_toc && out.len() < MAX_SPINE => {
                    href = attr(e, "href");
                    label.clear();
                }
                _ => {}
            },
            Event::Text(ref t) if href.is_some() && label.len() < MAX_TEXT * 4 => label.push_str(t),
            Event::GeneralRef(ref r) if href.is_some() => push_entity(&mut label, r),
            Event::End(ref e) => match local(e.name().as_ref()).as_str() {
                "a" => {
                    if let Some(h) = href.take() {
                        let l = cap(&label);
                        if !l.is_empty() {
                            out.push((h, l));
                        }
                    }
                }
                "nav" => {
                    nav_depth = nav_depth.saturating_sub(1);
                    if nav_depth == 0 {
                        in_toc = false;
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// (target, label) pairs of an NCX table of contents.
fn parse_ncx(xml: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(xml);
    let mut reader = lenient(&text);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut in_label = false;
    let mut label = String::new();
    let mut last = String::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => match local(e.name().as_ref()).as_str() {
                "navlabel" => {
                    in_label = true;
                    label.clear();
                }
                "content" if out.len() < MAX_SPINE => {
                    if let Some(src) = attr(e, "src") {
                        out.push((src, last.clone()));
                    }
                }
                _ => {}
            },
            Event::Text(ref t) if in_label && label.len() < MAX_TEXT * 4 => label.push_str(t),
            Event::GeneralRef(ref r) if in_label => push_entity(&mut label, r),
            Event::End(ref e) => {
                if local(e.name().as_ref()) == "navlabel" {
                    in_label = false;
                    last = cap(&label);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out.retain(|(_, l)| !l.is_empty());
    out
}

fn container_root(xml: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(xml);
    let mut reader = lenient(&text);
    let mut buf = Vec::new();
    while let Ok(ev) = reader.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                if local(e.name().as_ref()) == "rootfile" {
                    return attr(e, "full-path");
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    None
}

impl Epub {
    /// Opens the book in `source`.
    pub async fn open(source: Arc<dyn ReadAt>) -> Result<Epub, EpubError> {
        let zip = Zip::open(source).await?;
        let mime = zip.find("mimetype").ok_or(EpubError::NotEpub)?;
        let mime = zip.read(mime, 256).await?;
        if String::from_utf8_lossy(&mime).trim() != "application/epub+zip" {
            return Err(EpubError::NotEpub);
        }
        let container =
            zip.find("META-INF/container.xml").ok_or(EpubError::Corrupt("the book has no container file"))?;
        let container = zip.read(container, MAX_CONTAINER).await?;
        let root = container_root(&container)
            .and_then(|r| resolve("", &r))
            .ok_or(EpubError::Corrupt("the container names no package file"))?;
        let package = zip.find(&root).ok_or(EpubError::Corrupt("the package file is missing"))?;
        let package = parse_package(&zip.read(package, MAX_PACKAGE).await?)?;
        let base = dir_of(&root).to_owned();

        let mut manifest: Vec<Item> = Vec::new();
        let mut by_path = HashMap::new();
        let mut by_id: HashMap<&str, usize> = HashMap::new();
        for (id, href, media_type, _) in &package.items {
            let Some(path) = resolve(&base, href) else { continue };
            by_path.entry(path.clone()).or_insert(manifest.len());
            by_id.entry(id.as_str()).or_insert(manifest.len());
            manifest.push(Item { path, media_type: media_type.to_ascii_lowercase() });
        }
        let spine: Vec<usize> = package.spine.iter().filter_map(|idref| by_id.get(idref.as_str()).copied()).collect();
        if spine.is_empty() {
            return Err(EpubError::Corrupt("the book has no chapters"));
        }

        // The table of contents: the navigation document, else the NCX.
        let nav = package.items.iter().find(|(_, _, _, props)| props.split_whitespace().any(|p| p == "nav"));
        let ncx =
            package.toc_id.as_deref().and_then(|id| package.items.iter().find(|(i, ..)| i == id)).or_else(|| {
                package.items.iter().find(|(_, _, t, _)| t.eq_ignore_ascii_case("application/x-dtbncx+xml"))
            });
        let mut points: Vec<(String, String)> = Vec::new();
        for (item, is_nav) in [(nav, true), (ncx, false)] {
            let Some((_, href, _, _)) = item else { continue };
            let Some(path) = resolve(&base, href) else { continue };
            let Some(entry) = zip.find(&path) else { continue };
            let Ok(bytes) = zip.read(entry, MAX_CONTENTS).await else { continue };
            let found = if is_nav { parse_nav(&bytes) } else { parse_ncx(&bytes) };
            let dir = dir_of(&path).to_owned();
            points =
                found.into_iter().filter_map(|(target, label)| resolve(&dir, &target).map(|p| (p, label))).collect();
            if !points.is_empty() {
                break;
            }
        }
        // The first label of each path.
        let mut labels: HashMap<&str, &str> = HashMap::with_capacity(points.len());
        for (path, label) in &points {
            labels.entry(path).or_insert(label);
        }
        let titles: Vec<Option<String>> = spine
            .iter()
            .map(|i| {
                let path = manifest.get(*i).map(|m| m.path.as_str())?;
                labels.get(path).map(|l| (*l).to_owned())
            })
            .collect();
        Ok(Epub {
            zip,
            title: package.title,
            authors: package.authors,
            language: package.language,
            manifest,
            by_path,
            spine,
            titles,
        })
    }

    pub fn info(&self) -> EpubInfo {
        EpubInfo {
            title: self.title.clone(),
            authors: self.authors.clone(),
            language: self.language.clone(),
            chapters: self
                .titles
                .iter()
                .enumerate()
                .map(|(index, t)| EpubChapterRef {
                    index,
                    title: t.clone().unwrap_or_else(|| format!("Chapter {}", index.saturating_add(1))),
                })
                .collect(),
        }
    }

    /// Chapter `n` (a place in the spine) as blocks.
    pub async fn chapter(&self, n: usize) -> Result<EpubChapter, EpubError> {
        let item = self.spine.get(n).and_then(|i| self.manifest.get(*i)).ok_or(EpubError::Missing)?;
        let entry = self.zip.find(&item.path).ok_or(EpubError::Corrupt("a chapter is missing from the book"))?;
        let converted = epubtext::convert(&self.zip.read(entry, MAX_CHAPTER).await?);
        let dir = dir_of(&item.path).to_owned();
        let blocks = converted
            .blocks
            .into_iter()
            .filter_map(|raw| {
                let mut block = raw.block;
                if let Some(src) = raw.src {
                    // A picture the book does not hold is left out.
                    let resource = resolve(&dir, &src).and_then(|p| self.by_path.get(&p).copied())?;
                    block.resource = Some(resource);
                }
                Some(block)
            })
            .collect();
        let title = self
            .titles
            .get(n)
            .cloned()
            .flatten()
            .or_else(|| Some(cap(&converted.title)).filter(|t| !t.is_empty()))
            .unwrap_or_else(|| format!("Chapter {}", n.saturating_add(1)));
        Ok(EpubChapter { title, blocks, cut: converted.cut })
    }

    /// The picture `r` of the manifest, when it is one a browser shows.
    pub async fn picture(&self, r: usize) -> Result<(Vec<u8>, Image), EpubError> {
        let item = self.manifest.get(r).ok_or(EpubError::Missing)?;
        if !item.media_type.starts_with("image/") {
            return Err(EpubError::Missing);
        }
        let entry = self.zip.find(&item.path).ok_or(EpubError::Missing)?;
        let bytes = self.zip.read(entry, MAX_PICTURE).await?;
        let kind = detect::sniff_image(&bytes).ok_or(EpubError::NotPicture)?;
        Ok((bytes, kind))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub(crate) mod tests {
    use super::*;
    use crate::vfs::read::MemFile;
    use crate::vfs::zip::tests::build;

    pub(crate) const PNG: &[u8] =
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];

    const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
 <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    const OPF: &str = r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
 <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>The &amp; Book</dc:title><dc:creator>A. Writer</dc:creator><dc:creator>B. Other</dc:creator>
  <dc:language>en</dc:language>
 </metadata>
 <manifest>
  <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
  <item id="c1" href="text/one.xhtml" media-type="application/xhtml+xml"/>
  <item id="c2" href="text/two%20b.xhtml" media-type="application/xhtml+xml"/>
  <item id="img" href="images/pic.png" media-type="image/png"/>
  <item id="svg" href="images/pic.svg" media-type="image/svg+xml"/>
  <item id="css" href="style.css" media-type="text/css"/>
 </manifest>
 <spine><itemref idref="c1"/><itemref idref="c2"/></spine>
</package>"#;

    const NAV: &str = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
 <nav epub:type="toc"><ol><li><a href="text/one.xhtml">First</a></li><li><a href="text/two%20b.xhtml#x">Second &amp; last</a></li></ol></nav>
 <nav epub:type="landmarks"><ol><li><a href="text/one.xhtml">Start here</a></li></ol></nav>
</body></html>"#;

    fn one() -> String {
        "<html><body><h1>Alpha</h1><p>Hello <b>world</b>.</p><img src=\"../images/pic.png\" alt=\"pic\"/>\
         <img src=\"../images/missing.png\"/><script>alert(1)</script></body></html>"
            .to_owned()
    }

    pub(crate) fn book() -> Vec<u8> {
        build(&[
            ("mimetype", b"application/epub+zip", false),
            ("META-INF/container.xml", CONTAINER.as_bytes(), true),
            ("OEBPS/content.opf", OPF.as_bytes(), true),
            ("OEBPS/nav.xhtml", NAV.as_bytes(), true),
            ("OEBPS/text/one.xhtml", one().as_bytes(), true),
            ("OEBPS/text/two b.xhtml", b"<html><body><p>Second chapter</p></body></html>", true),
            ("OEBPS/images/pic.png", PNG, false),
            ("OEBPS/images/pic.svg", b"<svg onload='alert(1)'/>", false),
        ])
    }

    async fn open(bytes: Vec<u8>) -> Result<Epub, EpubError> {
        Epub::open(Arc::new(MemFile(bytes))).await
    }

    #[tokio::test]
    async fn a_book_is_read_with_its_contents_chapters_and_pictures() {
        let b = open(book()).await.unwrap();
        let info = b.info();
        assert_eq!((info.title.as_str(), info.language.as_str()), ("The & Book", "en"));
        assert_eq!(info.authors, ["A. Writer", "B. Other"]);
        let titles: Vec<_> = info.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second & last"], "the table of contents, not the landmarks");

        let c = b.chapter(0).await.unwrap();
        assert_eq!(c.title, "First");
        let kinds: Vec<_> = c.blocks.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, ["h1", "p", "image"], "the picture the book lacks and the script are gone");
        assert_eq!(c.blocks[2].resource, Some(3));
        assert_eq!(c.blocks[2].alt, "pic");
        assert_eq!(b.chapter(1).await.unwrap().blocks[0].runs[0].text, "Second chapter");
        assert_eq!(b.chapter(2).await.err(), Some(EpubError::Missing));

        let (bytes, kind) = b.picture(3).await.unwrap();
        assert_eq!((bytes.as_slice(), kind), (PNG, Image::Png));
        let (svg, kind) = b.picture(4).await.unwrap();
        assert_eq!((svg.starts_with(b"<svg"), kind), (true, Image::Svg), "an svg is a picture, shown in an img");
        assert_eq!(b.picture(5).await.err(), Some(EpubError::Missing), "a stylesheet is not a picture");
        assert_eq!(b.picture(99).await.err(), Some(EpubError::Missing));
    }

    /// Books written by Pandoc (EPUB 3 with a cover, and EPUB 2): deflated entries, a navigation
    /// document or an NCX, pictures in two formats.
    #[tokio::test]
    async fn books_made_by_a_real_tool_are_read() {
        for (name, bytes) in [
            ("epub3", include_bytes!("../../tests/fixtures/epub/pandoc.epub").to_vec()),
            ("epub2", include_bytes!("../../tests/fixtures/epub/pandoc2.epub").to_vec()),
        ] {
            let b = open(bytes).await.unwrap_or_else(|e| panic!("{name}: {e}"));
            let info = b.info();
            assert_eq!(info.title, "The Pandoc Tale", "{name}");
            assert_eq!(info.authors, ["Ann Author", "Bo Second"], "{name}");
            assert_eq!(info.language, "en", "{name}");
            let mut kinds = Vec::new();
            let mut pictures = 0;
            let mut text = String::new();
            for c in &info.chapters {
                let chapter = b.chapter(c.index).await.unwrap_or_else(|e| panic!("{name} {}: {e}", c.title));
                for block in chapter.blocks {
                    kinds.push(block.kind);
                    text.extend(block.runs.iter().map(|r| r.text.as_str()));
                    text.push('\n');
                    if let Some(r) = block.resource {
                        let (bytes, kind) = b.picture(r).await.unwrap_or_else(|e| panic!("{name} picture {r}: {e}"));
                        assert!(!bytes.is_empty());
                        assert!(matches!(kind, Image::Png | Image::Svg | Image::Jpeg), "{name}: {kind:?}");
                        pictures += 1;
                    }
                }
            }
            for kind in ["h1", "p", "li", "quote", "image"] {
                assert!(kinds.contains(&kind), "{name} has a {kind}: {kinds:?}");
            }
            assert!(pictures >= 2, "{name}: {pictures} pictures");
            assert!(text.contains("Once upon a time there was a real book"), "{name}: {text}");
            assert!(text.contains("Done — é"), "{name}: entities are text: {text}");
            assert!(text.contains("nested") && text.contains("The note."), "{name}: {text}");
            assert!(text.contains("a | b") || text.contains("1 | 2"), "{name}: a table row is a line: {text}");
            assert!(!text.contains("pwned") && !text.contains("<"), "{name}: no markup: {text}");
            eprintln!("{name}: {:?} {:?}", info.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), kinds);
        }
    }

    #[tokio::test]
    async fn the_ncx_names_the_chapters_of_an_older_book() {
        let opf = OPF.replace(" properties=\"nav\"", "").replace(
            "<item id=\"css\"",
            "<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/><item id=\"css\"",
        );
        let ncx = r#"<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>
          <navPoint id="a"><navLabel><text>Start</text></navLabel><content src="text/one.xhtml"/></navPoint>
          <navPoint id="b"><navLabel><text>The end</text></navLabel><content src="text/two%20b.xhtml#top"/></navPoint>
        </navMap></ncx>"#;
        let bytes = build(&[
            ("mimetype", b"application/epub+zip", false),
            ("META-INF/container.xml", CONTAINER.as_bytes(), true),
            ("OEBPS/content.opf", opf.as_bytes(), true),
            ("OEBPS/toc.ncx", ncx.as_bytes(), true),
            ("OEBPS/text/one.xhtml", one().as_bytes(), true),
            ("OEBPS/text/two b.xhtml", b"<p>x</p>", true),
        ]);
        let b = open(bytes).await.unwrap();
        let titles: Vec<_> = b.info().chapters.into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["Start", "The end"]);
    }

    #[tokio::test]
    async fn without_a_table_of_contents_chapters_are_numbered_and_headings_name_them() {
        let opf = OPF.replace(" properties=\"nav\"", "");
        let bytes = build(&[
            ("mimetype", b"application/epub+zip", false),
            ("META-INF/container.xml", CONTAINER.as_bytes(), true),
            ("OEBPS/content.opf", opf.as_bytes(), true),
            ("OEBPS/text/one.xhtml", one().as_bytes(), true),
            ("OEBPS/text/two b.xhtml", b"<p>x</p>", true),
        ]);
        let b = open(bytes).await.unwrap();
        assert_eq!(b.info().chapters[0].title, "Chapter 1");
        assert_eq!(b.chapter(0).await.unwrap().title, "Alpha", "the heading names it once it is opened");
        assert_eq!(b.chapter(1).await.unwrap().title, "Chapter 2");
    }

    #[tokio::test]
    async fn what_is_not_a_book_is_refused() {
        assert_eq!(open(b"not a zip at all, but long enough".to_vec()).await.err(), Some(EpubError::NotEpub));
        let plain = build(&[("a.txt", b"hello", false)]);
        assert_eq!(open(plain).await.err(), Some(EpubError::NotEpub), "a zip without the mimetype entry");
        let wrong = build(&[("mimetype", b"application/zip", false)]);
        assert_eq!(open(wrong).await.err(), Some(EpubError::NotEpub));
        let no_root =
            build(&[("mimetype", b"application/epub+zip", false), ("META-INF/container.xml", b"<container/>", false)]);
        assert!(matches!(open(no_root).await.err(), Some(EpubError::Corrupt(_))));
    }

    #[test]
    fn paths_stay_inside_the_book() {
        assert_eq!(resolve("OEBPS/text", "../images/a.png").as_deref(), Some("OEBPS/images/a.png"));
        assert_eq!(resolve("OEBPS", "a%20b.xhtml#frag").as_deref(), Some("OEBPS/a b.xhtml"));
        assert_eq!(resolve("", "/abs/a.png").as_deref(), Some("abs/a.png"));
        assert_eq!(resolve("a", "../../etc/passwd"), None, "above the root");
        assert_eq!(resolve("a", "http://evil/x.png"), None);
        assert_eq!(resolve("a", "//evil/x.png"), None);
        assert_eq!(resolve("a", "data:image/png;base64,AAAA"), None);
        assert_eq!(resolve("a", "#only-a-fragment"), None);
        assert_eq!(resolve("a", "x%00y"), None);
        assert_eq!(percent_decode("%e2%82%ac %zz %4"), "€ %zz %4");
    }

    #[tokio::test]
    async fn a_chapter_that_is_too_large_is_refused_before_it_is_unpacked() {
        let big = vec![b'x'; (MAX_CHAPTER as usize) + 1];
        let bytes = build(&[
            ("mimetype", b"application/epub+zip", false),
            ("META-INF/container.xml", CONTAINER.as_bytes(), true),
            ("OEBPS/content.opf", OPF.as_bytes(), true),
            ("OEBPS/text/one.xhtml", &big, true),
            ("OEBPS/text/two b.xhtml", b"<p>x</p>", true),
        ]);
        let b = open(bytes).await.unwrap();
        assert_eq!(b.chapter(0).await.err(), Some(EpubError::TooLarge));
    }
}
