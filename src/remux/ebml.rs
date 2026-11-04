//! EBML element parsing: ids, sizes and a walk over the children of a master element held in
//! memory. Every size is checked against the bytes that are there.

pub const EBML: u32 = 0x1A45_DFA3;
pub const DOC_TYPE: u32 = 0x4282;
pub const SEGMENT: u32 = 0x1853_8067;
pub const SEEK_HEAD: u32 = 0x114D_9B74;
pub const SEEK: u32 = 0x4DBB;
pub const SEEK_ID: u32 = 0x53AB;
pub const SEEK_POSITION: u32 = 0x53AC;
pub const INFO: u32 = 0x1549_A966;
pub const TIMECODE_SCALE: u32 = 0x2A_D7B1;
pub const DURATION: u32 = 0x4489;
pub const TRACKS: u32 = 0x1654_AE6B;
pub const TRACK_ENTRY: u32 = 0xAE;
pub const TRACK_NUMBER: u32 = 0xD7;
pub const TRACK_UID: u32 = 0x73C5;
pub const TRACK_TYPE: u32 = 0x83;
pub const CODEC_ID: u32 = 0x86;
pub const CODEC_PRIVATE: u32 = 0x63A2;
pub const DEFAULT_DURATION: u32 = 0x23_E383;
pub const LANGUAGE: u32 = 0x22_B59C;
pub const LANGUAGE_BCP47: u32 = 0x22_B59D;
pub const NAME: u32 = 0x536E;
pub const FLAG_DEFAULT: u32 = 0x88;
pub const FLAG_FORCED: u32 = 0x55AA;
pub const VIDEO: u32 = 0xE0;
pub const PIXEL_WIDTH: u32 = 0xB0;
pub const PIXEL_HEIGHT: u32 = 0xBA;
pub const COLOUR: u32 = 0x55B0;
pub const MATRIX_COEFFICIENTS: u32 = 0x55B1;
pub const RANGE: u32 = 0x55B9;
pub const TRANSFER_CHARACTERISTICS: u32 = 0x55BA;
pub const PRIMARIES: u32 = 0x55BB;
pub const AUDIO: u32 = 0xE1;
pub const SAMPLING_FREQUENCY: u32 = 0xB5;
pub const CHANNELS: u32 = 0x9F;
pub const BIT_DEPTH: u32 = 0x6264;
pub const CONTENT_ENCODINGS: u32 = 0x6D80;
pub const CONTENT_ENCODING: u32 = 0x6240;
pub const CONTENT_ENCODING_TYPE: u32 = 0x5033;
pub const CONTENT_COMPRESSION: u32 = 0x5034;
pub const CONTENT_COMP_ALGO: u32 = 0x4254;
pub const CONTENT_COMP_SETTINGS: u32 = 0x4255;
pub const CUES: u32 = 0x1C53_BB6B;
pub const CUE_POINT: u32 = 0xBB;
pub const CUE_TIME: u32 = 0xB3;
pub const CUE_TRACK_POSITIONS: u32 = 0xB7;
pub const CUE_TRACK: u32 = 0xF7;
pub const CUE_CLUSTER_POSITION: u32 = 0xF1;
pub const CHAPTERS: u32 = 0x1043_A770;
pub const EDITION_ENTRY: u32 = 0x45B9;
pub const EDITION_FLAG_HIDDEN: u32 = 0x45BD;
pub const EDITION_FLAG_DEFAULT: u32 = 0x45DB;
pub const CHAPTER_ATOM: u32 = 0xB6;
pub const CHAPTER_TIME_START: u32 = 0x91;
pub const CHAPTER_TIME_END: u32 = 0x92;
pub const CHAPTER_FLAG_HIDDEN: u32 = 0x98;
pub const CHAPTER_FLAG_ENABLED: u32 = 0x4598;
pub const CHAPTER_DISPLAY: u32 = 0x80;
pub const CHAP_STRING: u32 = 0x85;
pub const CHAP_LANGUAGE: u32 = 0x437C;
pub const CLUSTER: u32 = 0x1F43_B675;
pub const TIMECODE: u32 = 0xE7;
pub const SIMPLE_BLOCK: u32 = 0xA3;
pub const BLOCK_GROUP: u32 = 0xA0;
pub const BLOCK: u32 = 0xA1;
pub const BLOCK_DURATION: u32 = 0x9B;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EbmlError {
    #[error("element is cut short")]
    Truncated,
    #[error("invalid element id")]
    BadId,
    #[error("invalid element size")]
    BadSize,
    #[error("element of unknown size where a size is required")]
    UnknownSize,
}

/// A variable-length integer at the start of `buf` with its marker removed, and its length. Unlike a
/// size, all-ones is an ordinary value here (a track number of 127 is `0xFF`).
pub fn read_vint(buf: &[u8]) -> Result<(u64, usize), EbmlError> {
    let first = *buf.first().ok_or(EbmlError::Truncated)?;
    let len = (first.leading_zeros() as usize).saturating_add(1);
    if len > 8 {
        return Err(EbmlError::BadSize);
    }
    let bytes = buf.get(..len).ok_or(EbmlError::Truncated)?;
    let mask = 0xFFu8.checked_shr(len as u32).unwrap_or(0);
    let value = bytes.iter().skip(1).fold(u64::from(first & mask), |a, &b| (a << 8) | u64::from(b));
    Ok((value, len))
}

/// An element header: id, the body size (`None` = unknown) and the header's own length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    pub id: u32,
    pub size: Option<u64>,
    pub head_len: usize,
}

/// The element id at the start of `buf` (1–4 bytes, the length marker stays part of the id).
fn read_id(buf: &[u8]) -> Result<(u32, usize), EbmlError> {
    let first = *buf.first().ok_or(EbmlError::Truncated)?;
    let len = (first.leading_zeros() as usize).saturating_add(1);
    if len > 4 {
        return Err(EbmlError::BadId);
    }
    let bytes = buf.get(..len).ok_or(EbmlError::Truncated)?;
    Ok((bytes.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b)), len))
}

/// The size at the start of `buf` (1–8 bytes, marker removed). All value bits set = unknown.
fn read_size(buf: &[u8]) -> Result<(Option<u64>, usize), EbmlError> {
    let first = *buf.first().ok_or(EbmlError::Truncated)?;
    let len = (first.leading_zeros() as usize).saturating_add(1);
    if len > 8 {
        return Err(EbmlError::BadSize);
    }
    let bytes = buf.get(..len).ok_or(EbmlError::Truncated)?;
    let mask = 0xFFu8.checked_shr(len as u32).unwrap_or(0);
    let mut value = u64::from(first & mask);
    let mut all_ones = (first & mask) == mask;
    for &b in bytes.iter().skip(1) {
        value = (value << 8) | u64::from(b);
        all_ones &= b == 0xFF;
    }
    Ok((if all_ones { None } else { Some(value) }, len))
}

pub fn read_head(buf: &[u8]) -> Result<Head, EbmlError> {
    let (id, id_len) = read_id(buf)?;
    let (size, size_len) = read_size(buf.get(id_len..).ok_or(EbmlError::Truncated)?)?;
    Ok(Head { id, size, head_len: id_len.checked_add(size_len).ok_or(EbmlError::BadSize)? })
}

/// One child element: its id and body.
#[derive(Debug, Clone, Copy)]
pub struct Element<'a> {
    pub id: u32,
    pub body: &'a [u8],
}

/// The children of a master element whose whole body is in `buf`. After an error the iterator ends.
pub fn children(buf: &[u8]) -> Children<'_> {
    Children { buf, pos: 0 }
}

pub struct Children<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for Children<'a> {
    type Item = Result<Element<'a>, EbmlError>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.buf.get(self.pos..).filter(|r| !r.is_empty())?;
        let step = (|| {
            let head = read_head(rest)?;
            let size = usize::try_from(head.size.ok_or(EbmlError::UnknownSize)?).map_err(|_| EbmlError::BadSize)?;
            let end = head.head_len.checked_add(size).ok_or(EbmlError::BadSize)?;
            let body = rest.get(head.head_len..end).ok_or(EbmlError::Truncated)?;
            Ok((Element { id: head.id, body }, end))
        })();
        match step {
            Ok((el, end)) => {
                self.pos = self.pos.saturating_add(end);
                Some(Ok(el))
            }
            Err(e) => {
                self.pos = self.buf.len();
                Some(Err(e))
            }
        }
    }
}

/// Big-endian unsigned integer of 0–8 bytes (an empty body is 0).
pub fn uint(body: &[u8]) -> Option<u64> {
    if body.len() > 8 {
        return None;
    }
    Some(body.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b)))
}

/// A 4- or 8-byte float (an empty body is 0).
pub fn float(body: &[u8]) -> Option<f64> {
    match body.len() {
        0 => Some(0.0),
        4 => Some(f64::from(f32::from_be_bytes(body.try_into().ok()?))),
        8 => Some(f64::from_be_bytes(body.try_into().ok()?)),
        _ => None,
    }
}

/// Text up to the first NUL, lossily decoded.
pub fn text(body: &[u8]) -> String {
    let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
    String::from_utf8_lossy(body.get(..end).unwrap_or_default()).into_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub(crate) mod tests {
    use super::*;

    /// An element with a minimal id and a size of the shortest form that fits.
    pub(crate) fn el(id: u32, body: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = id.to_be_bytes().into_iter().skip_while(|&b| b == 0).collect();
        out.extend(size_bytes(body.len() as u64));
        out.extend_from_slice(body);
        out
    }

    pub(crate) fn size_bytes(n: u64) -> Vec<u8> {
        for len in 1..=8u32 {
            if n < (1u64 << (7 * len)) - 1 {
                let v = n | (1u64 << (7 * len));
                return v.to_be_bytes()[(8 - len as usize)..].to_vec();
            }
        }
        unreachable!()
    }

    pub(crate) fn uint_el(id: u32, v: u64) -> Vec<u8> {
        let bytes: Vec<u8> = v.to_be_bytes().into_iter().skip_while(|&b| b == 0).collect();
        el(id, &bytes)
    }

    #[test]
    fn ids_and_sizes() {
        assert_eq!(read_id(&[0x1A, 0x45, 0xDF, 0xA3, 0x80]).unwrap(), (EBML, 4));
        assert_eq!(read_id(&[0xA3, 0x00]).unwrap(), (SIMPLE_BLOCK, 1));
        assert_eq!(read_id(&[0x42, 0x82]).unwrap(), (DOC_TYPE, 2));
        assert_eq!(read_id(&[0x0A]).unwrap_err(), EbmlError::BadId);
        assert_eq!(read_id(&[0x00]).unwrap_err(), EbmlError::BadId);
        assert_eq!(read_id(&[]).unwrap_err(), EbmlError::Truncated);
        assert_eq!(read_id(&[0x1A, 0x45]).unwrap_err(), EbmlError::Truncated);
        assert_eq!(read_size(&[0x85]).unwrap(), (Some(5), 1));
        assert_eq!(read_size(&[0x40, 0x7F]).unwrap(), (Some(127), 2));
        assert_eq!(read_size(&[0xFF]).unwrap(), (None, 1));
        assert_eq!(read_size(&[0x7F, 0xFF]).unwrap(), (None, 2), "all value bits set is the unknown size");
        assert_eq!(read_size(&[0x40]).unwrap_err(), EbmlError::Truncated);
        assert_eq!(read_size(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]).unwrap(), (None, 8));
        assert_eq!(read_size(&[0x01, 0, 0, 0, 0, 0, 0x01, 0x00]).unwrap(), (Some(256), 8));
        assert_eq!(read_size(&[0x00]).unwrap_err(), EbmlError::BadSize);
        assert_eq!(read_size(&[0x20, 0x00]).unwrap_err(), EbmlError::Truncated);
    }

    #[test]
    fn size_encoding_round_trips() {
        for n in [0u64, 1, 126, 127, 128, 16_382, 16_383, 1 << 20, 1 << 40] {
            let enc = size_bytes(n);
            assert_eq!(read_size(&enc).unwrap(), (Some(n), enc.len()), "{n}");
        }
    }

    #[test]
    fn walks_children_and_reads_values() {
        let mut body = Vec::new();
        body.extend(uint_el(TRACK_NUMBER, 3));
        body.extend(el(CODEC_ID, b"V_MPEG4/ISO/AVC"));
        body.extend(el(SAMPLING_FREQUENCY, &48_000f32.to_be_bytes()));
        let kids: Vec<_> = children(&body).collect::<Result<_, _>>().unwrap();
        assert_eq!(kids.iter().map(|k| k.id).collect::<Vec<_>>(), vec![TRACK_NUMBER, CODEC_ID, SAMPLING_FREQUENCY]);
        assert_eq!(uint(kids[0].body), Some(3));
        assert_eq!(text(kids[1].body), "V_MPEG4/ISO/AVC");
        assert_eq!(float(kids[2].body), Some(48_000.0));
        assert_eq!(uint(&[0; 9]), None);
        assert_eq!(uint(&[]), Some(0));
        assert_eq!(float(&[1, 2, 3]), None);
    }

    #[test]
    fn a_child_that_overruns_its_parent_is_an_error_and_ends_the_walk() {
        let mut body = el(CODEC_ID, b"abc");
        body.extend_from_slice(&[0x86, 0x85, b'x']); // claims 5 bytes, has 1
        let mut it = children(&body);
        assert!(it.next().unwrap().is_ok());
        assert_eq!(it.next().unwrap().unwrap_err(), EbmlError::Truncated);
        assert!(it.next().is_none());
    }

    #[test]
    fn unknown_size_is_refused_inside_a_buffer() {
        let body = [0x86u8, 0xFF, 1, 2, 3];
        assert_eq!(children(&body).next().unwrap().unwrap_err(), EbmlError::UnknownSize);
    }

    #[test]
    fn text_stops_at_nul() {
        assert_eq!(text(b"eng\0\0"), "eng");
        assert_eq!(text(b""), "");
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut s = 17u64;
        for n in 0..400usize {
            let buf: Vec<u8> = (0..n % 64)
                .map(|_| {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    (s >> 11) as u8
                })
                .collect();
            let _ = read_head(&buf);
            for e in children(&buf) {
                let _ = e;
            }
        }
    }
}
