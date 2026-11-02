//! A chapter of an EPUB as a flat list of blocks (docs/specs/streaming.md §22.4). The chapter is
//! XHTML written by whoever made the book, so nothing of it is passed on: only text, a few styles,
//! the structure of paragraphs, headings, lists and quotes, and the place of pictures. No markup,
//! no CSS, no link target, no script. Entities are never expanded but from a fixed table.

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use serde::Serialize;

/// Blocks a chapter may have; the rest is cut.
pub const MAX_BLOCKS: usize = 20_000;
/// Bytes of text a chapter may have.
pub const MAX_TEXT: usize = 2 << 20;
/// Elements nested deeper than this are not followed.
const MAX_DEPTH: usize = 256;
/// Quote and list levels shown.
const MAX_LEVEL: u32 = 8;

/// A piece of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct EpubRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub sup: bool,
    pub sub: bool,
}

/// One block of a chapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct EpubBlock {
    /// `p`, `h1` to `h6`, `quote`, `li`, `pre`, `hr` or `image`.
    pub kind: &'static str,
    pub runs: Vec<EpubRun>,
    /// How far a list item or quote is nested.
    pub depth: u32,
    /// A list item's bullet or number; empty on the follow-up paragraphs of an item.
    pub marker: String,
    /// An image's place in the book's manifest (`/epub/resources/{n}`).
    pub resource: Option<usize>,
    pub alt: String,
}

/// What a chapter turned into before its pictures are looked up in the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub blocks: Vec<Raw>,
    /// The first heading or `<title>`, for a book that names no chapter.
    pub title: String,
    pub cut: bool,
}

/// A block whose picture is still the reference the chapter wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw {
    pub block: EpubBlock,
    pub src: Option<String>,
}

/// An element or attribute name without its namespace prefix, in lower case.
pub(super) fn local(name: &str) -> String {
    name.to_ascii_lowercase().rsplit(':').next().unwrap_or("").to_owned()
}

pub(super) fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().with_checks(false).take(32).filter_map(Result::ok).find_map(|a| {
        (local(a.key.as_ref()) == key)
            .then(|| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
            .flatten()
    })
}

/// A reader that takes sloppy markup: unclosed and stray tags are not errors.
pub(super) fn lenient(text: &str) -> Reader<&[u8]> {
    let mut r = Reader::from_reader(text.as_bytes());
    let c = r.config_mut();
    c.check_end_names = false;
    c.allow_unmatched_ends = true;
    r
}

/// The text a general entity stands for, for the ones books use (XHTML 1.1 names them without
/// declaring them in the file) and the numeric ones.
pub(super) fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
    }
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "divide" => '÷',
        "deg" => '°',
        "plusmn" => '±',
        "para" => '¶',
        "sect" => '§',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "iexcl" => '¡',
        "iquest" => '¿',
        "szlig" => 'ß',
        "agrave" => 'à',
        "aacute" => 'á',
        "acirc" => 'â',
        "atilde" => 'ã',
        "auml" => 'ä',
        "aring" => 'å',
        "aelig" => 'æ',
        "ccedil" => 'ç',
        "egrave" => 'è',
        "eacute" => 'é',
        "ecirc" => 'ê',
        "euml" => 'ë',
        "igrave" => 'ì',
        "iacute" => 'í',
        "icirc" => 'î',
        "iuml" => 'ï',
        "ntilde" => 'ñ',
        "ograve" => 'ò',
        "oacute" => 'ó',
        "ocirc" => 'ô',
        "otilde" => 'õ',
        "ouml" => 'ö',
        "oslash" => 'ø',
        "ugrave" => 'ù',
        "uacute" => 'ú',
        "ucirc" => 'û',
        "uuml" => 'ü',
        "yacute" => 'ý',
        "Agrave" => 'À',
        "Aacute" => 'Á',
        "Acirc" => 'Â',
        "Auml" => 'Ä',
        "Eacute" => 'É',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "shy" | "zwj" | "zwnj" => '\u{200b}',
        _ => return None,
    })
}

#[derive(Default)]
struct Style {
    bold: u32,
    italic: u32,
    code: u32,
    sup: u32,
    sub: u32,
}

/// What an open element does to the conversion, remembered for its end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Plain,
    Bold,
    Italic,
    Code,
    Sup,
    Sub,
    Heading(u8),
    Pre,
    Quote,
    List,
    Item,
    /// Everything inside is left out.
    Skip,
    /// An svg: only a picture inside it counts.
    Svg,
    Title,
    Block,
}

struct Converter {
    blocks: Vec<Raw>,
    runs: Vec<EpubRun>,
    style: Style,
    stack: Vec<Frame>,
    lists: Vec<(bool, u32)>,
    quote: u32,
    pre: u32,
    heading: Option<u8>,
    /// An item's marker waiting for its first block.
    marker: Option<String>,
    in_item: u32,
    skip: u32,
    svg: u32,
    text_len: usize,
    title: String,
    page_title: String,
    in_title: bool,
    cut: bool,
}

fn is_void(tag: &str) -> bool {
    matches!(tag, "br" | "hr" | "img" | "image" | "meta" | "link" | "input" | "col" | "wbr" | "source" | "area")
}

impl Converter {
    fn new() -> Self {
        Converter {
            blocks: Vec::new(),
            runs: Vec::new(),
            style: Style::default(),
            stack: Vec::new(),
            lists: Vec::new(),
            quote: 0,
            pre: 0,
            heading: None,
            marker: None,
            in_item: 0,
            skip: 0,
            svg: 0,
            text_len: 0,
            title: String::new(),
            page_title: String::new(),
            in_title: false,
            cut: false,
        }
    }

    fn push_text(&mut self, text: &str) {
        if self.skip > 0 || self.svg > 0 || text.is_empty() {
            return;
        }
        if self.in_title {
            self.page_title.push_str(text);
            return;
        }
        let mut t = String::with_capacity(text.len());
        if self.pre > 0 {
            t.push_str(text);
        } else {
            let mut space = self.runs.last().is_none_or(|r| r.text.ends_with([' ', '\n']));
            for c in text.chars() {
                if c.is_ascii_whitespace() {
                    if !space {
                        t.push(' ');
                    }
                    space = true;
                } else {
                    t.push(c);
                    space = false;
                }
            }
        }
        if t.is_empty() {
            return;
        }
        self.text_len = self.text_len.saturating_add(t.len());
        if self.text_len > MAX_TEXT {
            self.cut = true;
            return;
        }
        let (bold, italic, code, sup, sub) =
            (self.style.bold > 0, self.style.italic > 0, self.style.code > 0, self.style.sup > 0, self.style.sub > 0);
        match self.runs.last_mut() {
            Some(r) if (r.bold, r.italic, r.code, r.sup, r.sub) == (bold, italic, code, sup, sub) => {
                r.text.push_str(&t);
            }
            _ => self.runs.push(EpubRun { text: t, bold, italic, code, sup, sub }),
        }
    }

    fn kind(&self) -> (&'static str, u32) {
        if let Some(h) = self.heading {
            return (
                match h {
                    1 => "h1",
                    2 => "h2",
                    3 => "h3",
                    4 => "h4",
                    5 => "h5",
                    _ => "h6",
                },
                0,
            );
        }
        if self.pre > 0 {
            return ("pre", 0);
        }
        if self.in_item > 0 {
            return ("li", u32::try_from(self.lists.len().saturating_sub(1)).unwrap_or(0).min(MAX_LEVEL));
        }
        if self.quote > 0 {
            return ("quote", self.quote.min(MAX_LEVEL));
        }
        ("p", 0)
    }

    /// Ends the block being written.
    fn flush(&mut self) {
        let mut runs = std::mem::take(&mut self.runs);
        if self.pre == 0 {
            if let Some(first) = runs.first_mut() {
                first.text = first.text.trim_start().to_owned();
            }
            if let Some(last) = runs.last_mut() {
                last.text = last.text.trim_end().to_owned();
            }
        }
        runs.retain(|r| !r.text.is_empty());
        if runs.is_empty() {
            return;
        }
        if self.blocks.len() >= MAX_BLOCKS {
            self.cut = true;
            return;
        }
        let (kind, depth) = self.kind();
        if self.title.is_empty() && kind.starts_with('h') {
            self.title = runs.iter().map(|r| r.text.as_str()).collect::<String>().trim().to_owned();
        }
        let marker = if kind == "li" { self.marker.take().unwrap_or_default() } else { String::new() };
        self.blocks.push(Raw {
            block: EpubBlock { kind, runs, depth, marker, resource: None, alt: String::new() },
            src: None,
        });
    }

    fn picture(&mut self, src: String, alt: String) {
        self.flush();
        if self.blocks.len() >= MAX_BLOCKS {
            self.cut = true;
            return;
        }
        let alt: String = alt.chars().take(300).collect();
        self.blocks.push(Raw {
            block: EpubBlock { kind: "image", runs: Vec::new(), depth: 0, marker: String::new(), resource: None, alt },
            src: Some(src),
        });
    }

    fn start(&mut self, e: &BytesStart<'_>, empty: bool) {
        let tag = local(e.name().as_ref());
        let tag = tag.as_str();
        if self.stack.len() >= MAX_DEPTH {
            self.cut = true;
            return;
        }
        if self.skip > 0 {
            if !empty && !is_void(tag) {
                self.stack.push(Frame::Skip);
                self.skip = self.skip.saturating_add(1);
            }
            return;
        }
        // A picture, in a page or in an svg.
        if matches!(tag, "img" | "image") {
            if let Some(src) = attr(e, "src").or_else(|| attr(e, "href")) {
                self.picture(src, attr(e, "alt").unwrap_or_default());
            }
            if !empty && !is_void(tag) {
                self.stack.push(Frame::Plain);
            }
            return;
        }
        let frame =
            match tag {
                "script" | "style" | "iframe" | "object" | "embed" | "audio" | "video" | "canvas" | "form"
                | "button" | "select" | "textarea" | "noscript" | "template" | "math" | "head" | "applet" => {
                    if tag == "head" { Frame::Plain } else { Frame::Skip }
                }
                "title" => Frame::Title,
                "svg" => Frame::Svg,
                "b" | "strong" => Frame::Bold,
                "i" | "em" | "cite" | "dfn" | "var" => Frame::Italic,
                "code" | "tt" | "kbd" | "samp" => Frame::Code,
                "sup" => Frame::Sup,
                "sub" => Frame::Sub,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    Frame::Heading(tag.as_bytes().get(1).map_or(1, |b| b.saturating_sub(b'0')))
                }
                "pre" => Frame::Pre,
                "blockquote" => Frame::Quote,
                "ul" | "ol" => Frame::List,
                "li" | "dd" | "dt" => Frame::Item,
                "p" | "div" | "section" | "article" | "aside" | "header" | "footer" | "main" | "nav" | "figure"
                | "figcaption" | "table" | "tr" | "address" | "dl" | "caption" | "body" | "html" | "details"
                | "summary" => Frame::Block,
                _ => Frame::Plain,
            };
        if tag == "br" {
            // A line break is kept as it is; ordinary white space would turn it into a space.
            if !self.runs.is_empty() {
                self.pre = self.pre.saturating_add(1);
                self.push_text("\n");
                self.pre = self.pre.saturating_sub(1);
            }
            return;
        }
        if tag == "hr" {
            self.flush();
            if self.blocks.len() < MAX_BLOCKS {
                self.blocks.push(Raw {
                    block: EpubBlock {
                        kind: "hr",
                        runs: Vec::new(),
                        depth: 0,
                        marker: String::new(),
                        resource: None,
                        alt: String::new(),
                    },
                    src: None,
                });
            }
            return;
        }
        if empty || is_void(tag) {
            // A cell or row written as an empty element holds nothing.
            return;
        }
        match frame {
            Frame::Skip => self.skip = self.skip.saturating_add(1),
            Frame::Svg => self.svg = self.svg.saturating_add(1),
            Frame::Title => self.in_title = true,
            Frame::Bold => self.style.bold = self.style.bold.saturating_add(1),
            Frame::Italic => self.style.italic = self.style.italic.saturating_add(1),
            Frame::Code => self.style.code = self.style.code.saturating_add(1),
            Frame::Sup => self.style.sup = self.style.sup.saturating_add(1),
            Frame::Sub => self.style.sub = self.style.sub.saturating_add(1),
            Frame::Heading(n) => {
                self.flush();
                self.heading = Some(n);
            }
            Frame::Pre => {
                self.flush();
                self.pre = self.pre.saturating_add(1);
            }
            Frame::Quote => {
                self.flush();
                self.quote = self.quote.saturating_add(1);
            }
            Frame::List => {
                self.flush();
                self.lists.push((tag == "ol", 0));
            }
            Frame::Item => {
                self.flush();
                let marker = match self.lists.last_mut() {
                    Some((true, n)) => {
                        *n = n.saturating_add(1);
                        format!("{n}.")
                    }
                    Some(_) => "•".to_owned(),
                    // A definition list has no bullets.
                    None => String::new(),
                };
                self.marker = Some(marker);
                self.in_item = self.in_item.saturating_add(1);
            }
            // The cells of a row are one paragraph: a block ends at its row.
            Frame::Block => self.flush(),
            Frame::Plain => {}
        }
        // Table cells are told apart by a separator, not by blocks.
        if matches!(tag, "td" | "th") && !self.runs.is_empty() {
            self.push_text(" | ");
        }
        self.stack.push(frame);
    }

    fn end(&mut self) {
        let Some(frame) = self.stack.pop() else { return };
        match frame {
            Frame::Skip => self.skip = self.skip.saturating_sub(1),
            Frame::Svg => self.svg = self.svg.saturating_sub(1),
            Frame::Title => self.in_title = false,
            Frame::Bold => self.style.bold = self.style.bold.saturating_sub(1),
            Frame::Italic => self.style.italic = self.style.italic.saturating_sub(1),
            Frame::Code => self.style.code = self.style.code.saturating_sub(1),
            Frame::Sup => self.style.sup = self.style.sup.saturating_sub(1),
            Frame::Sub => self.style.sub = self.style.sub.saturating_sub(1),
            Frame::Heading(_) => {
                self.flush();
                self.heading = None;
            }
            Frame::Pre => {
                self.flush();
                self.pre = self.pre.saturating_sub(1);
            }
            Frame::Quote => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
            }
            Frame::List => {
                self.flush();
                self.lists.pop();
            }
            Frame::Item => {
                self.flush();
                self.in_item = self.in_item.saturating_sub(1);
                self.marker = None;
            }
            Frame::Block => self.flush(),
            Frame::Plain => {}
        }
    }
}

/// Converts the XHTML of a chapter.
pub fn convert(xhtml: &[u8]) -> Converted {
    let text = String::from_utf8_lossy(xhtml);
    let mut reader = lenient(&text);
    let mut c = Converter::new();
    let mut buf = Vec::new();
    loop {
        if c.cut {
            break;
        }
        buf.clear();
        let Ok(ev) = reader.read_event_into(&mut buf) else { break };
        match ev {
            Event::Start(ref e) => c.start(e, false),
            Event::Empty(ref e) => c.start(e, true),
            Event::End(_) => c.end(),
            Event::Text(ref t) => c.push_text(t),
            Event::CData(ref t) => c.push_text(t),
            Event::GeneralRef(ref r) => {
                if let Some(ch) = entity(r) {
                    let mut tmp = [0u8; 4];
                    c.push_text(ch.encode_utf8(&mut tmp));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    c.flush();
    let mut title = c.title;
    if title.is_empty() {
        title = c.page_title.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    Converted { blocks: c.blocks, title, cut: c.cut }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn kinds(c: &Converted) -> Vec<(&'static str, String)> {
        c.blocks
            .iter()
            .map(|r| (r.block.kind, r.block.runs.iter().map(|x| x.text.as_str()).collect::<String>()))
            .collect()
    }

    #[test]
    fn paragraphs_headings_and_styles() {
        let c = convert(
            b"<html><head><title>The page</title><style>p{color:red}</style></head><body>\
              <h1>One   Title</h1><p>Some <b>bold</b> and <i>slanted</i>\n text, <code>x</code>.</p>\
              <p>Second.</p></body></html>",
        );
        assert_eq!(
            kinds(&c),
            [
                ("h1", "One Title".to_owned()),
                ("p", "Some bold and slanted text, x.".to_owned()),
                ("p", "Second.".to_owned())
            ]
        );
        assert_eq!(c.title, "One Title");
        let runs = &c.blocks[1].block.runs;
        assert!(runs.iter().any(|r| r.text == "bold" && r.bold && !r.italic));
        assert!(runs.iter().any(|r| r.text == "slanted" && r.italic));
        assert!(runs.iter().any(|r| r.text == "x" && r.code));
    }

    #[test]
    fn the_page_title_is_the_fallback_title() {
        let c = convert(b"<html><head><title> A  page </title></head><body><p>hi</p></body></html>");
        assert_eq!(c.title, "A page");
        assert_eq!(kinds(&c), [("p", "hi".to_owned())]);
    }

    #[test]
    fn lists_have_markers_and_depth() {
        let c = convert(b"<ul><li>one</li><li>two<ol><li>a</li><li>b</li></ol></li></ul><p>after</p>");
        let got: Vec<_> = c.blocks.iter().map(|r| (r.block.kind, r.block.marker.as_str(), r.block.depth)).collect();
        assert_eq!(
            got,
            [("li", "•", 0), ("li", "•", 0), ("li", "1.", 1), ("li", "2.", 1), ("p", "", 0)],
            "{:?}",
            kinds(&c)
        );
    }

    #[test]
    fn quotes_and_preformatted_text() {
        let c = convert(b"<blockquote><p>wise words</p><blockquote>deeper</blockquote></blockquote><pre>a\n  b</pre>");
        let got: Vec<_> = c.blocks.iter().map(|r| (r.block.kind, r.block.depth)).collect();
        assert_eq!(got, [("quote", 1), ("quote", 2), ("pre", 0)]);
        assert_eq!(kinds(&c)[2].1, "a\n  b");
    }

    #[test]
    fn scripts_styles_forms_and_their_text_are_dropped() {
        let c = convert(
            b"<body><p>keep</p><script>alert(1)</script><style>x{}</style><form><input value='no'/>no</form>\
              <iframe src='http://evil'>no</iframe><object data='x'>no</object><p onclick='x()'>also keep</p></body>",
        );
        assert_eq!(kinds(&c), [("p", "keep".to_owned()), ("p", "also keep".to_owned())]);
    }

    #[test]
    fn links_keep_their_text_and_lose_their_target() {
        let c = convert(b"<p>see <a href='javascript:alert(1)'>the link</a> here</p>");
        assert_eq!(kinds(&c), [("p", "see the link here".to_owned())]);
        assert!(!format!("{c:?}").contains("javascript"));
    }

    #[test]
    fn pictures_are_found_in_pages_and_in_svg() {
        let c = convert(
            b"<p>text</p><img src='../img/a.png' alt='A cat'/><svg xmlns='http://www.w3.org/2000/svg'>\
              <text>no</text><image xlink:href='cover.jpg'/></svg><p>end</p>",
        );
        let pics: Vec<_> = c.blocks.iter().filter_map(|r| r.src.as_deref()).collect();
        assert_eq!(pics, ["../img/a.png", "cover.jpg"]);
        assert_eq!(c.blocks[1].block.alt, "A cat");
        assert!(!kinds(&c).iter().any(|(_, t)| t == "no"));
    }

    #[test]
    fn entities_come_from_a_fixed_table_and_never_expand() {
        let c = convert(
            b"<!DOCTYPE html [<!ENTITY boom \"BOOM\">]><p>a&nbsp;b &mdash; &eacute;&#233;&#xE9; &boom; &unknown;&amp;</p>",
        );
        assert_eq!(kinds(&c), [("p", "a\u{a0}b — ééé &".to_owned())]);
    }

    #[test]
    fn sloppy_markup_is_taken() {
        let c = convert(b"<p>one<br>two</p><p>three</i></b><div>four");
        assert_eq!(kinds(&c)[0].1, "one\ntwo");
        assert_eq!(kinds(&c).len(), 3);
    }

    #[test]
    fn table_rows_become_paragraphs() {
        let c = convert(b"<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>");
        assert_eq!(kinds(&c), [("p", "a | b".to_owned()), ("p", "c | d".to_owned())]);
    }

    #[test]
    fn size_limits_cut_the_chapter() {
        let many = "<p>x</p>".repeat(MAX_BLOCKS + 10);
        let c = convert(many.as_bytes());
        assert_eq!(c.blocks.len(), MAX_BLOCKS);
        assert!(c.cut);
        let big = format!("<p>{}</p>", "word ".repeat(MAX_TEXT));
        let c = convert(big.as_bytes());
        assert!(c.cut);
        let deep = "<div>".repeat(2000) + "text";
        let c = convert(deep.as_bytes());
        assert!(c.cut);
    }

    #[test]
    fn garbage_never_panics() {
        for bytes in [&b"\xff\xfe<p>\x00</p>"[..], b"<<<>>>", b"<p", b"&", b"<![CDATA[x", b"</p></p></p>", b""] {
            let _ = convert(bytes);
        }
    }
}
