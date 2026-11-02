//! Telling files apart by their first bytes (names of obfuscated posts say nothing), and ordering
//! archive volumes by the numbering their names carry.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Rar,
    /// Matroska / WebM.
    Ebml,
    Mp4,
    /// MPEG transport stream (188-byte packets, 192-byte M2TS or 204-byte DVB).
    Ts,
    Par2,
    SevenZip,
    Zip,
    Avi,
    /// Flash video.
    Flv,
    Other,
}

impl Kind {
    /// Something the player can open directly.
    pub fn is_media(self) -> bool {
        matches!(self, Kind::Ebml | Kind::Mp4 | Kind::Ts | Kind::Avi | Kind::Flv)
    }

    /// A container this streamer does not handle, for the refusal message.
    pub fn unsupported_name(self) -> Option<&'static str> {
        match self {
            Kind::Zip => Some("zip archive"),
            _ => None,
        }
    }
}

/// Five sync bytes (0x47) in a row at the spacing of a transport stream layout. 760 bytes tell the
/// layouts apart.
fn is_transport_stream(head: &[u8]) -> bool {
    [(188usize, 0usize), (192, 4), (204, 0)]
        .iter()
        .any(|(size, skip)| (0..5usize).all(|k| head.get(skip.saturating_add(k.saturating_mul(*size))) == Some(&0x47)))
}

/// Classifies a file from its first bytes (at least 12 are useful).
pub fn sniff(head: &[u8]) -> Kind {
    if head.starts_with(b"Rar!\x1a\x07") {
        Kind::Rar
    } else if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Kind::Ebml
    } else if matches!(head.get(4..8), Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip")) {
        // ISO files start with ftyp; QuickTime ones may start with the movie or media box.
        Kind::Mp4
    } else if is_transport_stream(head) {
        Kind::Ts
    } else if head.starts_with(b"PAR2\0PKT") {
        Kind::Par2
    } else if head.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        Kind::SevenZip
    } else if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Kind::Zip
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ") {
        Kind::Avi
    } else if head.starts_with(b"FLV\x01") {
        Kind::Flv
    } else {
        Kind::Other
    }
}

/// A picture a browser shows in an `<img>` (docs/specs/streaming.md §22). SVG is one too: in an
/// `<img>` a browser runs none of its script and loads none of its links. It is never served as a
/// page (see `Image::attachment`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Avif,
    Svg,
}

impl Image {
    pub fn mime(self) -> &'static str {
        match self {
            Image::Png => "image/png",
            Image::Jpeg => "image/jpeg",
            Image::Gif => "image/gif",
            Image::Webp => "image/webp",
            Image::Bmp => "image/bmp",
            Image::Avif => "image/avif",
            Image::Svg => "image/svg+xml",
        }
    }

    /// A format that is text a browser would run as a document if the address were opened: it is
    /// sent as a download, which an `<img>` does not mind.
    pub fn attachment(self) -> bool {
        self == Image::Svg
    }
}

/// How far into a file the markup before an SVG's root element may reach.
const SVG_PROLOGUE: usize = 64 << 10;

/// Whether `head` is an SVG document: after a byte order mark, white space, an XML declaration,
/// comments and a DOCTYPE, the root element is `<svg`.
fn is_svg(head: &[u8]) -> bool {
    let mut rest = head.get(..SVG_PROLOGUE).unwrap_or(head);
    rest = rest.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(rest);
    let after = |rest: &[u8], end: &[u8]| -> Option<usize> {
        rest.windows(end.len()).position(|w| w == end).and_then(|p| p.checked_add(end.len()))
    };
    loop {
        rest = rest.trim_ascii_start();
        let skip = if rest.starts_with(b"<?") {
            after(rest, b"?>")
        } else if rest.starts_with(b"<!--") {
            after(rest, b"-->")
        } else if rest.starts_with(b"<!") {
            // A DOCTYPE; its internal subset (in brackets) may hold `>`.
            let open = rest.iter().position(|b| *b == b'[');
            let close = rest.iter().position(|b| *b == b'>');
            match (open, close) {
                (Some(o), Some(c)) if o < c => after(rest, b"]>"),
                (_, Some(c)) => c.checked_add(1),
                _ => None,
            }
        } else {
            break;
        };
        match skip.and_then(|n| rest.get(n..)) {
            Some(r) => rest = r,
            None => return false,
        }
    }
    rest.starts_with(b"<svg") && rest.get(4).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
}

/// The picture format a file's first bytes show (at least 30 are useful; an SVG may need more).
pub fn sniff_image(head: &[u8]) -> Option<Image> {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(Image::Png)
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Image::Jpeg)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        // The signature is followed by the logical screen size, so a shorter file is no picture.
        (head.len() >= 10).then_some(Image::Gif)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(Image::Webp)
    } else if head.starts_with(b"BM")
        && head.get(6..10) == Some(&[0, 0, 0, 0])
        && head.get(14..18).is_some_and(|h| matches!(h, [12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0]))
    {
        Some(Image::Bmp)
    } else if head.get(4..8) == Some(b"ftyp") && matches!(head.get(8..12), Some(b"avif" | b"avis")) {
        Some(Image::Avif)
    } else if is_svg(head) {
        Some(Image::Svg)
    } else {
        None
    }
}

/// What a file name alone suggests, for files that are not downloaded to look at: a picture's
/// extension. The open step checks the bytes.
pub fn image_by_name(name: &str) -> bool {
    let n = base(name);
    [".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".avif", ".svg"].iter().any(|e| n.ends_with(e))
}

/// An SVG by its name: text has no magic number, and its first 1 KiB may be all comment.
pub fn svg_by_name(name: &str) -> bool {
    base(name).ends_with(".svg")
}

/// An EPUB by its name (the open step looks inside).
pub fn epub_by_name(name: &str) -> bool {
    base(name).ends_with(".epub")
}

fn base(name: &str) -> String {
    name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase()
}

/// The place of a RAR volume in its set, from its name: `x.part02.rar` → 2, `x.rar` → 0 followed by
/// `x.r00` → 1, `x.r01` → 2. `None` when the name says nothing.
pub fn rar_volume_rank(name: &str) -> Option<u64> {
    let n = base(name);
    if let Some(stem) = n.strip_suffix(".rar") {
        let digits: String =
            stem.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
        let before = stem.strip_suffix(digits.as_str()).unwrap_or(stem);
        if !digits.is_empty() && before.ends_with(".part") {
            return digits.parse().ok();
        }
        return Some(0);
    }
    let (_, ext) = n.rsplit_once('.')?;
    let num = ext.strip_prefix('r')?;
    if (2..=3).contains(&num.len()) && num.bytes().all(|b| b.is_ascii_digit()) {
        return num.parse::<u64>().ok()?.checked_add(1);
    }
    None
}

/// For split files `movie.mkv.001`: (the name without the number, the number).
pub fn split_part(name: &str) -> Option<(String, u64)> {
    let n = base(name);
    let (stem, ext) = n.rsplit_once('.')?;
    if ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()) {
        return Some((stem.to_owned(), ext.parse().ok()?));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffing() {
        assert_eq!(sniff(b"Rar!\x1a\x07\x01\x00xxxx"), Kind::Rar);
        assert_eq!(sniff(b"Rar!\x1a\x07\x00xxxxx"), Kind::Rar);
        assert_eq!(sniff(&[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42]), Kind::Ebml);
        assert_eq!(sniff(b"\0\0\0\x20ftypisom\0\0"), Kind::Mp4);
        assert_eq!(sniff(b"\0\0\0\x08wide\0\0\0\x10mdat"), Kind::Mp4, "QuickTime");
        assert_eq!(sniff(b"\0\0\x10\0mdat\0\0"), Kind::Mp4);
        assert_eq!(sniff(b"\0\0\0\x20abcdisom\0\0"), Kind::Other, "an unknown box type up front is not enough");
        assert_eq!(sniff(b"PAR2\0PKT\x40\0\0\0"), Kind::Par2);
        assert_eq!(sniff(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C, 0, 4]), Kind::SevenZip);
        assert_eq!(sniff(b"PK\x03\x04\x14\0"), Kind::Zip);
        assert_eq!(sniff(b"RIFF\x10\0\0\0AVI LIST"), Kind::Avi);
        let packets = |skip: usize, size: usize| {
            let mut v = vec![0u8; 1024];
            for k in 0..5 {
                if let Some(b) = v.get_mut(skip + k * size) {
                    *b = 0x47;
                }
            }
            v
        };
        assert_eq!(sniff(&packets(0, 188)), Kind::Ts);
        assert_eq!(sniff(&packets(4, 192)), Kind::Ts, "M2TS");
        assert_eq!(sniff(&packets(0, 204)), Kind::Ts, "with parity");
        assert_eq!(sniff(packets(0, 188).get(..700).unwrap_or_default()), Kind::Other, "too short to be sure");
        assert_eq!(sniff(b"GIF89a ... a text that starts with a G"), Kind::Other);
        assert_eq!(sniff(b"hello world, plain text"), Kind::Other);
        assert_eq!(sniff(b""), Kind::Other);
        assert!(Kind::Ebml.is_media() && Kind::Mp4.is_media() && Kind::Ts.is_media() && !Kind::Rar.is_media());
        assert!(Kind::Avi.is_media() && Kind::Flv.is_media());
        assert_eq!(Kind::Avi.unsupported_name(), None);
        assert_eq!(sniff(b"FLV\x01\x05\0\0\0\x09"), Kind::Flv);
        assert_eq!(Kind::Zip.unsupported_name(), Some("zip archive"));
    }

    #[test]
    fn rar_volume_ranks() {
        let r = rar_volume_rank;
        assert_eq!(r("Movie.part01.rar"), Some(1));
        assert_eq!(r("Movie.PART10.rar"), Some(10));
        assert_eq!(r("dir/Movie.part2.rar"), Some(2));
        assert_eq!(r("Movie.rar"), Some(0));
        assert_eq!(r("Movie.r00"), Some(1));
        assert_eq!(r("Movie.r09"), Some(10));
        assert_eq!(r("Movie.r100"), Some(101));
        assert_eq!(r("Movie.mkv"), None);
        assert_eq!(r("a8f3k2"), None);
        assert_eq!(r("movie.rxx"), None);
        let mut names = ["m.r01", "m.rar", "m.r00", "m.r02"];
        names.sort_by_key(|n| r(n));
        assert_eq!(names, ["m.rar", "m.r00", "m.r01", "m.r02"]);
    }

    #[test]
    fn pictures_are_told_by_their_first_bytes() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        assert_eq!(sniff_image(&png), Some(Image::Png));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 16]), Some(Image::Jpeg));
        assert_eq!(sniff_image(b"GIF89a\x10\0\x10\0\xF7\0\0"), Some(Image::Gif));
        assert_eq!(sniff_image(b"GIF89a text"), Some(Image::Gif), "the screen size is there");
        assert_eq!(sniff_image(b"GIF89a"), None);
        assert_eq!(sniff_image(b"RIFF\x24\0\0\0WEBPVP8 "), Some(Image::Webp));
        assert_eq!(sniff_image(b"RIFF\x24\0\0\0AVI LIST"), None);
        let bmp = [b"BM".as_slice(), &[0u8; 12], &[40, 0, 0, 0], &[0u8; 12]].concat();
        assert_eq!(sniff_image(&bmp), Some(Image::Bmp));
        assert_eq!(sniff_image(b"BM is a text that starts with two letters"), None);
        assert_eq!(sniff_image(b"<html><svg xmlns='x'/></html>"), None, "a page with an svg in it is no svg");
        assert_eq!(sniff_image(b""), None);
        assert_eq!(Image::Webp.mime(), "image/webp");
        assert!(image_by_name("dir/Cover.JPG") && image_by_name("a.webp") && image_by_name("a.SVG"));
        assert!(!image_by_name("a.svg.txt") && !image_by_name("a.ico"));
        let avif = [&[0u8, 0, 0, 0x1c][..], b"ftypavif", &[0u8; 8]].concat();
        assert_eq!(sniff_image(&avif), Some(Image::Avif));
        let heic = [&[0u8, 0, 0, 0x1c][..], b"ftypheic", &[0u8; 8]].concat();
        assert_eq!(sniff_image(&heic), None, "no browser but Safari shows it");
    }

    /// Files a real encoder wrote (ffmpeg, in a throwaway container).
    #[test]
    fn real_pictures_are_told_by_their_bytes_whatever_their_names() {
        let files: [(&[u8], Option<Image>); 7] = [
            (include_bytes!("../../tests/fixtures/images/sample.png"), Some(Image::Png)),
            (include_bytes!("../../tests/fixtures/images/sample.jpg"), Some(Image::Jpeg)),
            (include_bytes!("../../tests/fixtures/images/sample.gif"), Some(Image::Gif)),
            (include_bytes!("../../tests/fixtures/images/sample.webp"), Some(Image::Webp)),
            (include_bytes!("../../tests/fixtures/images/sample.bmp"), Some(Image::Bmp)),
            (include_bytes!("../../tests/fixtures/images/sample.avif"), Some(Image::Avif)),
            (include_bytes!("../../tests/fixtures/images/sample.svg"), Some(Image::Svg)),
        ];
        for (bytes, want) in files {
            // As the probe sees them (the first kilobyte) and as the open step does (the whole file).
            assert_eq!(sniff_image(bytes.get(..1024).unwrap_or(bytes)), want, "{want:?} by its first kilobyte");
            assert_eq!(sniff_image(bytes), want, "{want:?} whole");
        }
        let avif = include_bytes!("../../tests/fixtures/images/sample.avif");
        assert_eq!(sniff(avif), Kind::Mp4, "an AVIF starts like an MP4, so a picture is looked for first");
    }

    #[test]
    fn an_svg_is_found_behind_its_prologue_and_only_as_the_root() {
        let svg = |s: &str| sniff_image(s.as_bytes());
        assert_eq!(svg("<svg xmlns='http://www.w3.org/2000/svg' width='1'/>"), Some(Image::Svg));
        assert_eq!(svg("<svg>"), Some(Image::Svg));
        assert_eq!(
            svg("\u{feff}\n  <?xml version='1.0'?>\n<!-- made by a tool -->\n<svg viewBox='0 0 1 1'/>"),
            Some(Image::Svg)
        );
        assert_eq!(
            svg("<?xml version='1.0'?><!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'x.dtd' [<!ENTITY a 'b'>]><svg/>"),
            Some(Image::Svg)
        );
        assert_eq!(svg("<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'x.dtd'>\n<svg/>"), Some(Image::Svg));
        assert_eq!(svg("<svgfoo/>"), None);
        assert_eq!(svg("<?xml version='1.0'?><html><svg/></html>"), None);
        assert_eq!(svg("<!-- never closed <svg/>"), None);
        assert_eq!(svg("<?xml never closed <svg/>"), None);
        assert_eq!(svg("just text <svg>"), None);
        assert!(Image::Svg.attachment() && !Image::Png.attachment());
        assert_eq!(Image::Svg.mime(), "image/svg+xml");
        assert!(epub_by_name("Book.EPUB") && !epub_by_name("book.epub.nfo"));
        assert!(svg_by_name("x/Logo.SVG") && !svg_by_name("logo.svgz"));
    }

    #[test]
    fn split_parts() {
        assert_eq!(split_part("Movie.mkv.001"), Some(("movie.mkv".into(), 1)));
        assert_eq!(split_part("x/Movie.mkv.012"), Some(("movie.mkv".into(), 12)));
        assert_eq!(split_part("Movie.mkv"), None);
        assert_eq!(split_part("Movie.mkv.01"), None);
    }
}
