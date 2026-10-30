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
    fn split_parts() {
        assert_eq!(split_part("Movie.mkv.001"), Some(("movie.mkv".into(), 1)));
        assert_eq!(split_part("x/Movie.mkv.012"), Some(("movie.mkv".into(), 12)));
        assert_eq!(split_part("Movie.mkv"), None);
        assert_eq!(split_part("Movie.mkv.01"), None);
    }
}
