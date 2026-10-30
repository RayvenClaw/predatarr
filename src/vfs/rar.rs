//! RAR 4.x and 5.x volumes (docs/specs/streaming.md §7.3): stored files are read in place,
//! compressed ones are unpacked on the fly by [`super::rarlz`].
//!
//! Only headers are read: the driver walks a volume block by block, reading each header (never the
//! data areas) and skipping to the next one. `assemble` then chains the pieces of each file across
//! the volumes into extents, which `InnerFile::open` turns into a [`Composite`]. Encrypted and
//! solid archives are refused with a reason, and every length is checked against the
//! bytes actually there.

use std::io::Read;
use std::sync::Arc;

use tokio::runtime::Handle;

use super::rarlz::{Params, RarStream};
use super::read::{Composite, Extent, ReadAt, ReadError};
use super::seqread::{Factory, Producer, SeqFile};
use crate::usenet::crc32::crc32;

pub(crate) const SIG5: &[u8] = b"Rar!\x1a\x07\x01\x00";
pub(crate) const SIG4: &[u8] = b"Rar!\x1a\x07\x00";
/// Largest header accepted (RAR5 allows 2 MiB; real ones are a few hundred bytes).
const MAX_HEADER: usize = 1 << 20;
/// Most blocks read from one volume.
const MAX_BLOCKS: usize = 10_000;
const MAX_NAME: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RarError {
    #[error("not a RAR volume")]
    NotRar,
    /// A valid archive this streamer cannot play.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("corrupt archive: {0}")]
    Corrupt(&'static str),
    #[error("a volume of the archive is missing")]
    MissingVolume,
    #[error("read failed: {0}")]
    Read(#[from] ReadError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    V4,
    V5,
}

/// One file piece found in a volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    /// Unpacked size as the header states it.
    pub unpacked: u64,
    /// Where this piece's data starts in the volume, and how long it is.
    pub data_off: u64,
    pub data_len: u64,
    pub split_before: bool,
    pub split_after: bool,
    pub stored: bool,
    pub encrypted: bool,
    /// Depends on the files before it (a solid archive), so it cannot be read alone.
    pub solid: bool,
    /// The CRC32 of the unpacked file as the header states it (the last piece of a split file holds
    /// the one of the whole file).
    pub crc: Option<u32>,
    /// The unpack version: RAR5 0 (RAR 5) or 1 (RAR 7); RAR4 the "version needed" byte (29, 36, ...).
    pub unp_ver: u8,
    /// The dictionary (window) size the compressor used.
    pub dict: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub format: Format,
    /// The volume number, when the format records it (RAR5 only, from the second volume on).
    pub number: Option<u64>,
    pub solid: bool,
    pub headers_encrypted: bool,
    pub files: Vec<FileEntry>,
    /// The end-of-archive header says another volume follows.
    pub more_volumes: bool,
}

/// A parsed block, before its position is known.
enum Block {
    Main { solid: bool, number: Option<u64> },
    File(FileEntry),
    End { more: bool },
    EncryptedHeaders,
    Other,
}

struct Parsed {
    block: Block,
    data_len: u64,
}

struct Cur<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cur<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Cur { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], RarError> {
        let end = self.pos.checked_add(n).ok_or(RarError::Corrupt("length overflow"))?;
        let s = self.buf.get(self.pos..end).ok_or(RarError::Corrupt("header is cut short"))?;
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, RarError> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn u16(&mut self) -> Result<u16, RarError> {
        let b: [u8; 2] = self.take(2)?.try_into().map_err(|_| RarError::Corrupt("header is cut short"))?;
        Ok(u16::from_le_bytes(b))
    }

    fn u32(&mut self) -> Result<u32, RarError> {
        let b: [u8; 4] = self.take(4)?.try_into().map_err(|_| RarError::Corrupt("header is cut short"))?;
        Ok(u32::from_le_bytes(b))
    }

    /// A RAR5 variable-length integer: 7 bits per byte, low first, high bit = more.
    fn vint(&mut self) -> Result<u64, RarError> {
        let mut v = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.u8()?;
            let low = u64::from(b & 0x7F);
            if shift >= 64 || (shift == 63 && low > 1) {
                return Err(RarError::Corrupt("integer overflows"));
            }
            v |= low.checked_shl(shift).ok_or(RarError::Corrupt("integer overflows"))?;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift = shift.saturating_add(7);
        }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }
}

fn name_of(bytes: &[u8]) -> Result<String, RarError> {
    if bytes.len() > MAX_NAME {
        return Err(RarError::Corrupt("file name is too long"));
    }
    // RAR4 may store "ascii\0unicode-encoding": the part before the NUL is the name to show.
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let raw = bytes.get(..end).unwrap_or_default();
    Ok(String::from_utf8_lossy(raw).replace('\\', "/"))
}

// ---- RAR5 ----------------------------------------------------------------------------------

/// The dictionary size of a RAR5 compression-info field: 128 KiB << bits 10..14, and for RAR 7 a
/// fraction of 1/32 steps in bits 15..19.
fn dict5(comp: u64) -> u64 {
    let base = 0x20000u64 << ((comp >> 10) & 0xF);
    if comp & 0x3F == 1 { base.saturating_add((base >> 5).saturating_mul((comp >> 15) & 0x1F)) } else { base }
}

/// Total length of the RAR5 header that starts with `prefix` (needs at least 4 + 10 bytes, or fewer
/// when the header is shorter).
fn header_len5(prefix: &[u8]) -> Result<usize, RarError> {
    let mut c = Cur::new(prefix);
    c.take(4)?; // CRC32
    let size = c.vint()?;
    let size = usize::try_from(size).map_err(|_| RarError::Corrupt("header is too large"))?;
    if size == 0 || size > MAX_HEADER {
        return Err(RarError::Corrupt("header size"));
    }
    c.pos.checked_add(size).ok_or(RarError::Corrupt("header size"))
}

fn parse5(header: &[u8], block_start: u64) -> Result<Parsed, RarError> {
    let mut c = Cur::new(header);
    let crc = c.u32()?;
    if crc32(header.get(4..).unwrap_or_default()) != crc {
        return Err(RarError::Corrupt("header checksum"));
    }
    let size = c.vint()?;
    if c.pos.checked_add(usize::try_from(size).map_err(|_| RarError::Corrupt("header size"))?) != Some(header.len()) {
        return Err(RarError::Corrupt("header size"));
    }
    let typ = c.vint()?;
    let flags = c.vint()?;
    let extra = if flags & 0x1 != 0 { c.vint()? } else { 0 };
    let data_len = if flags & 0x2 != 0 { c.vint()? } else { 0 };
    let block = match typ {
        1 => {
            let af = c.vint()?;
            let number = if af & 0x2 != 0 { Some(c.vint()?) } else { None };
            Block::Main { solid: af & 0x4 != 0, number }
        }
        2 => {
            let ff = c.vint()?;
            if ff & 0x8 != 0 {
                return Err(RarError::Unsupported("unknown file size"));
            }
            let unpacked = c.vint()?;
            c.vint()?; // attributes
            if ff & 0x2 != 0 {
                c.u32()?; // mtime
            }
            let crc = if ff & 0x4 != 0 { Some(c.u32()?) } else { None };
            let comp = c.vint()?;
            c.vint()?; // host OS
            let nlen = usize::try_from(c.vint()?).map_err(|_| RarError::Corrupt("file name"))?;
            let name = name_of(c.take(nlen)?)?;
            // The extra area is the tail of the header: records of size, type, data.
            let extra = usize::try_from(extra).map_err(|_| RarError::Corrupt("extra area"))?;
            let tail_start = header.len().checked_sub(extra).ok_or(RarError::Corrupt("extra area"))?;
            if tail_start < c.pos {
                return Err(RarError::Corrupt("extra area"));
            }
            let mut encrypted = false;
            let mut e = Cur::new(header.get(tail_start..).unwrap_or_default());
            while e.remaining() > 0 {
                let rec = usize::try_from(e.vint()?).map_err(|_| RarError::Corrupt("extra record"))?;
                let start = e.pos;
                if e.vint()? == 0x01 {
                    encrypted = true;
                }
                e.pos = start.checked_add(rec).ok_or(RarError::Corrupt("extra record"))?;
                if e.pos > e.buf.len() {
                    return Err(RarError::Corrupt("extra record"));
                }
            }
            if ff & 0x1 != 0 {
                // A directory has no data to play.
                Block::Other
            } else {
                Block::File(FileEntry {
                    name,
                    unpacked,
                    data_off: block_start.checked_add(header.len() as u64).ok_or(RarError::Corrupt("offset"))?,
                    data_len,
                    split_before: flags & 0x8 != 0,
                    split_after: flags & 0x10 != 0,
                    stored: (comp >> 7) & 0x7 == 0,
                    encrypted,
                    solid: comp & 0x40 != 0,
                    crc,
                    unp_ver: (comp & 0x3F) as u8,
                    dict: dict5(comp),
                })
            }
        }
        4 => Block::EncryptedHeaders,
        // The end-flags field may be absent (libarchive's loop-bug archive has a two-byte end header).
        5 => Block::End { more: c.remaining() > 0 && c.vint()? & 0x1 != 0 },
        _ => Block::Other,
    };
    Ok(Parsed { block, data_len })
}

// ---- RAR4 ----------------------------------------------------------------------------------

fn header_len4(prefix: &[u8]) -> Result<usize, RarError> {
    let mut c = Cur::new(prefix);
    c.take(5)?; // CRC16, type, flags
    let size = usize::from(c.u16()?);
    if size < 7 {
        return Err(RarError::Corrupt("header size"));
    }
    Ok(size)
}

fn parse4(header: &[u8], block_start: u64) -> Result<Parsed, RarError> {
    let mut c = Cur::new(header);
    let crc16 = c.u16()?;
    if (crc32(header.get(2..).unwrap_or_default()) & 0xFFFF) as u16 != crc16 {
        return Err(RarError::Corrupt("header checksum"));
    }
    let typ = c.u8()?;
    let flags = c.u16()?;
    c.u16()?; // header size, already used to cut the header
    match typ {
        0x73 => {
            // Main header: bit 0x80 = block headers are encrypted.
            let block = if flags & 0x80 != 0 {
                Block::EncryptedHeaders
            } else {
                Block::Main { solid: flags & 0x08 != 0, number: None }
            };
            Ok(Parsed { block, data_len: 0 })
        }
        0x74 => {
            let pack = u64::from(c.u32()?);
            let unp = u64::from(c.u32()?);
            c.u8()?; // host OS
            let crc = c.u32()?;
            c.u32()?; // time
            let unp_ver = c.u8()?;
            let method = c.u8()?;
            let nlen = usize::from(c.u16()?);
            c.u32()?; // attributes
            let (pack, unp) = if flags & 0x100 != 0 {
                let hp = u64::from(c.u32()?);
                let hu = u64::from(c.u32()?);
                (
                    pack | hp.checked_shl(32).ok_or(RarError::Corrupt("size"))?,
                    unp | hu.checked_shl(32).ok_or(RarError::Corrupt("size"))?,
                )
            } else {
                (pack, unp)
            };
            let name = name_of(c.take(nlen)?)?;
            if flags & 0xE0 == 0xE0 {
                return Ok(Parsed { block: Block::Other, data_len: pack });
            }
            let block = Block::File(FileEntry {
                name,
                unpacked: unp,
                data_off: block_start.checked_add(header.len() as u64).ok_or(RarError::Corrupt("offset"))?,
                data_len: pack,
                split_before: flags & 0x01 != 0,
                split_after: flags & 0x02 != 0,
                stored: method == 0x30,
                encrypted: flags & 0x04 != 0,
                solid: flags & 0x10 != 0,
                crc: Some(crc),
                unp_ver,
                dict: 0x10000u64 << ((flags >> 5) & 0x7),
            });
            Ok(Parsed { block, data_len: pack })
        }
        0x7B => Ok(Parsed { block: Block::End { more: flags & 0x01 != 0 }, data_len: 0 }),
        _ => {
            // Other blocks carry data only with the long-block flag: ADD_SIZE follows the header.
            let data_len = if flags & 0x8000 != 0 { u64::from(c.u32()?) } else { 0 };
            Ok(Parsed { block: Block::Other, data_len })
        }
    }
}

// ---- driver --------------------------------------------------------------------------------

async fn read_exact(src: &dyn ReadAt, off: u64, n: usize) -> Result<Vec<u8>, RarError> {
    let mut buf = vec![0u8; n];
    let got = src.read_at(off, &mut buf).await?;
    if got != n {
        return Err(RarError::Corrupt("volume ends inside a header"));
    }
    Ok(buf)
}

/// Reads the headers of one volume.
pub async fn read_volume(src: &dyn ReadAt) -> Result<Volume, RarError> {
    let len = src.len();
    let mut sig = vec![0u8; SIG5.len()];
    let got = src.read_at(0, &mut sig).await?;
    sig.truncate(got);
    let (format, mut pos) = if sig.starts_with(SIG5) {
        (Format::V5, SIG5.len() as u64)
    } else if sig.starts_with(SIG4) {
        (Format::V4, SIG4.len() as u64)
    } else {
        return Err(RarError::NotRar);
    };
    let mut vol =
        Volume { format, number: None, solid: false, headers_encrypted: false, files: Vec::new(), more_volumes: false };
    for _ in 0..MAX_BLOCKS {
        if pos >= len {
            break;
        }
        let left = usize::try_from(len.saturating_sub(pos)).unwrap_or(usize::MAX);
        let prefix = read_exact(src, pos, left.min(16)).await?;
        let total = match format {
            Format::V5 => header_len5(&prefix)?,
            Format::V4 => header_len4(&prefix)?,
        };
        if total > MAX_HEADER || total > left {
            return Err(RarError::Corrupt("header reaches past the volume"));
        }
        let header = read_exact(src, pos, total).await?;
        let parsed = match format {
            Format::V5 => parse5(&header, pos)?,
            Format::V4 => parse4(&header, pos)?,
        };
        match parsed.block {
            Block::Main { solid, number } => {
                vol.solid |= solid;
                vol.number = vol.number.or(number);
            }
            Block::File(f) => vol.files.push(f),
            Block::End { more } => {
                vol.more_volumes = more;
                break;
            }
            Block::EncryptedHeaders => {
                vol.headers_encrypted = true;
                break;
            }
            Block::Other => {}
        }
        pos = pos
            .checked_add(total as u64)
            .and_then(|p| p.checked_add(parsed.data_len))
            .ok_or(RarError::Corrupt("offset"))?;
        if pos > len {
            // The data area runs past the volume: the volume is cut short (an incomplete post).
            if let Some(last) = vol.files.last()
                && last.data_off.checked_add(last.data_len).is_some_and(|end| end > len)
            {
                return Err(RarError::Corrupt("file data reaches past the volume"));
            }
            break;
        }
    }
    Ok(vol)
}

// ---- assembling the files of a set of volumes ------------------------------------------------

/// How a compressed member is to be unpacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompInfo {
    pub v5: bool,
    pub unp_ver: u8,
    pub dict: u64,
    /// The CRC32 of the whole unpacked file.
    pub crc: Option<u32>,
}

/// A file of the archive and where its bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerFile {
    pub name: String,
    /// The unpacked size.
    pub size: u64,
    /// (volume index, offset in that volume, length) of the stored or packed data, in file order.
    pub pieces: Vec<(usize, u64, u64)>,
    /// Set when the data is compressed: the pieces then hold the packed stream.
    pub comp: Option<CompInfo>,
}

impl InnerFile {
    /// The file as one seekable source over the volumes' sources. A compressed file is unpacked as
    /// it is read (see [`super::seqread`]); this must be called inside the async runtime.
    pub fn open(&self, volumes: &[Arc<dyn ReadAt>]) -> Result<Arc<dyn ReadAt>, RarError> {
        let mut extents = Vec::with_capacity(self.pieces.len());
        for &(vi, start, len) in &self.pieces {
            let source = volumes.get(vi).ok_or(RarError::MissingVolume)?;
            extents.push(Extent { source: Arc::clone(source), start, len });
        }
        let packed = Composite::new(extents)?;
        let Some(c) = self.comp else { return Ok(Arc::new(packed)) };
        let params = Params { v5: c.v5, unp_ver: c.unp_ver, dict: c.dict, size: self.size, crc: c.crc };
        let packed: Arc<dyn ReadAt> = Arc::new(packed);
        let make: Factory = Arc::new(move |handle: Handle| -> Result<Box<dyn Producer>, ReadError> {
            let src = Box::new(PackedReader { src: Arc::clone(&packed), off: 0, handle });
            let stream = RarStream::new(src, &params).map_err(|e| ReadError::Corrupt(e.reason()))?;
            Ok(Box::new(RarProducer { stream }))
        });
        Ok(Arc::new(SeqFile::new(self.size, make)))
    }
}

/// Feeds a [`RarStream`] from a member's packed bytes; it runs on the blocking pool, where waiting
/// on the async source is allowed.
struct PackedReader {
    src: Arc<dyn ReadAt>,
    off: u64,
    handle: Handle,
}

impl Read for PackedReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let want = buf.len().min(1 << 16);
        let dest = buf.get_mut(..want).ok_or_else(|| std::io::Error::other("range"))?;
        let n = self.handle.block_on(self.src.read_at(self.off, dest)).map_err(std::io::Error::other)?;
        self.off = self.off.saturating_add(n as u64);
        Ok(n)
    }
}

/// Hands the unpacked bytes of a [`RarStream`] to the sequential reader.
struct RarProducer {
    stream: RarStream,
}

impl Producer for RarProducer {
    fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError> {
        self.stream.read(out, want).map(|_| ()).map_err(|e| ReadError::Corrupt(e.reason()))
    }
}

/// A file whose pieces are being collected across volumes.
struct Building {
    name: String,
    /// The unpacked size each piece header states.
    sizes: Vec<u64>,
    /// (volume index, offset in that volume, length)
    pieces: Vec<(usize, u64, u64)>,
    /// Set for compressed files, taken from the first piece; `crc` is the last piece's.
    comp: Option<CompInfo>,
}

/// Chains file pieces across `volumes`, given in volume order. Refuses what cannot be streamed.
pub fn assemble(volumes: &[Volume]) -> Result<Vec<InnerFile>, RarError> {
    let mut done = Vec::new();
    let mut open: Option<Building> = None;
    let mut last_number: Option<u64> = None;
    for (vi, vol) in volumes.iter().enumerate() {
        if vol.headers_encrypted {
            return Err(RarError::Unsupported("encrypted archive headers"));
        }
        if vol.solid {
            return Err(RarError::Unsupported("solid archive"));
        }
        if let Some(n) = vol.number {
            if last_number.is_some_and(|l| n <= l) {
                return Err(RarError::Corrupt("volumes are out of order"));
            }
            last_number = Some(n);
        }
        let count = vol.files.len();
        for (fi, f) in vol.files.iter().enumerate() {
            if f.encrypted {
                return Err(RarError::Unsupported("encrypted files"));
            }
            if f.solid {
                return Err(RarError::Unsupported("solid archive"));
            }
            let comp = (!f.stored).then_some(CompInfo {
                v5: vol.format == Format::V5,
                unp_ver: f.unp_ver,
                dict: f.dict,
                crc: f.crc,
            });
            let piece = (vi, f.data_off, f.data_len);
            if f.split_before {
                match open.as_mut() {
                    Some(b) if b.name == f.name && b.comp.is_some() == comp.is_some() => {
                        b.sizes.push(f.unpacked);
                        b.pieces.push(piece);
                        if let (Some(c), Some(new)) = (b.comp.as_mut(), comp) {
                            c.crc = new.crc;
                        }
                    }
                    Some(_) => return Err(RarError::Corrupt("a file continues under another name")),
                    None => return Err(RarError::MissingVolume),
                }
            } else {
                if open.is_some() {
                    return Err(RarError::MissingVolume);
                }
                open = Some(Building { name: f.name.clone(), sizes: vec![f.unpacked], pieces: vec![piece], comp });
            }
            if f.split_after {
                if fi.saturating_add(1) != count {
                    return Err(RarError::Corrupt("a file continues but is not the last in its volume"));
                }
            } else if let Some(Building { name, sizes, pieces, comp }) = open.take() {
                let packed = pieces
                    .iter()
                    .try_fold(0u64, |a, p| a.checked_add(p.2))
                    .ok_or(RarError::Corrupt("file size overflows"))?;
                let size = if comp.is_some() {
                    // Every part states the size of the whole file.
                    let first = sizes.first().copied().unwrap_or(0);
                    if sizes.iter().any(|&s| s != first) {
                        return Err(RarError::Corrupt("file parts disagree about its size"));
                    }
                    first
                } else {
                    if !sizes.contains(&packed) {
                        return Err(RarError::Corrupt("file pieces do not add up to its size"));
                    }
                    packed
                };
                done.push(InnerFile { name, size, pieces, comp });
            }
        }
    }
    if open.is_some() {
        return Err(RarError::MissingVolume);
    }
    Ok(done)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::vfs::read::MemFile;

    use crate::vfs::testkit::*;

    async fn volumes_of(raw: &[Vec<u8>]) -> (Vec<Volume>, Vec<Arc<dyn ReadAt>>) {
        let srcs: Vec<Arc<dyn ReadAt>> = raw.iter().map(|v| Arc::new(MemFile(v.clone())) as Arc<dyn ReadAt>).collect();
        let mut vols = Vec::new();
        for s in &srcs {
            vols.push(read_volume(s.as_ref()).await.unwrap());
        }
        (vols, srcs)
    }

    async fn read_all(f: &InnerFile, srcs: &[Arc<dyn ReadAt>]) -> Vec<u8> {
        let c = f.open(srcs).unwrap();
        let mut b = vec![0u8; c.len() as usize];
        assert_eq!(c.read_at(0, &mut b).await.unwrap(), b.len());
        b
    }

    #[tokio::test]
    async fn rar5_stored_file_across_three_volumes() {
        let data = payload(3000);
        let raw = vec![
            volume5(None, &[piece("Movie.mkv", 3000, &data[..1000], false, true)], true),
            volume5(Some(1), &[piece("Movie.mkv", 3000, &data[1000..2200], true, true)], true),
            volume5(Some(2), &[piece("Movie.mkv", 3000, &data[2200..], true, false)], false),
        ];
        let (vols, srcs) = volumes_of(&raw).await;
        assert_eq!((vols[1].number, vols[0].more_volumes, vols[2].more_volumes), (Some(1), true, false));
        let files = assemble(&vols).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].name.as_str(), files[0].size), ("Movie.mkv", 3000));
        assert_eq!(read_all(&files[0], &srcs).await, data);
    }

    #[tokio::test]
    async fn rar5_several_files_and_a_nested_name() {
        let (nfo, mkv) = (payload(40), payload(700));
        let raw = vec![
            volume5(
                None,
                &[piece("info.nfo", 40, &nfo, false, false), piece("dir\\Movie.mkv", 700, &mkv[..300], false, true)],
                true,
            ),
            volume5(Some(1), &[piece("dir\\Movie.mkv", 700, &mkv[300..], true, false)], false),
        ];
        let (vols, srcs) = volumes_of(&raw).await;
        let files = assemble(&vols).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].name, "dir/Movie.mkv");
        assert_eq!(read_all(&files[0], &srcs).await, nfo);
        assert_eq!(read_all(&files[1], &srcs).await, mkv);
    }

    #[tokio::test]
    async fn rar4_stored_file_across_volumes_with_large_sizes() {
        let data = payload(900);
        let raw = vec![
            volume4(&[file4("a.mkv", 900, &data[..400], false, true, 0x30, 0)], true, 0x0101),
            volume4(&[file4("a.mkv", 900, &data[400..], true, false, 0x30, 0)], false, 0x0001),
        ];
        let (vols, srcs) = volumes_of(&raw).await;
        assert_eq!(vols[0].format, Format::V4);
        let files = assemble(&vols).unwrap();
        assert_eq!(read_all(&files[0], &srcs).await, data);
    }

    #[tokio::test]
    async fn unsupported_archives_are_refused_with_a_reason() {
        let data = payload(100);
        let check = |raw: Vec<Vec<u8>>| async move {
            let (vols, _) = volumes_of(&raw).await;
            assemble(&vols).unwrap_err()
        };
        let mut p = piece("m.mkv", 100, &data, false, false);
        p.encrypted = true;
        assert_eq!(check(vec![volume5(None, &[p], false)]).await, RarError::Unsupported("encrypted files"));
        let mut p = piece("m.mkv", 100, &data, false, false);
        p.solid = true;
        assert_eq!(check(vec![volume5(None, &[p], false)]).await, RarError::Unsupported("solid archive"));
        assert_eq!(
            check(vec![volume4(&[file4("m.mkv", 100, &data, false, false, 0x30, 0x04)], false, 0)]).await,
            RarError::Unsupported("encrypted files")
        );
        assert_eq!(
            check(vec![volume4(&[file4("m.mkv", 100, &data, false, false, 0x30, 0x10)], false, 0)]).await,
            RarError::Unsupported("solid archive")
        );
        // Encrypted headers: RAR5 has an encryption block, RAR4 a flag in the main header.
        let mut enc5 = SIG5.to_vec();
        enc5.extend(block5(4, 0, &[], 0, &[vint(0), vec![0u8; 20]].concat()));
        assert_eq!(check(vec![enc5]).await, RarError::Unsupported("encrypted archive headers"));
        assert_eq!(check(vec![volume4(&[], false, 0x0080)]).await, RarError::Unsupported("encrypted archive headers"));
    }

    #[tokio::test]
    async fn a_missing_or_inconsistent_volume_is_detected() {
        let data = payload(300);
        let first = volume5(None, &[piece("m.mkv", 300, &data[..100], false, true)], true);
        let second = volume5(Some(1), &[piece("m.mkv", 300, &data[100..200], true, true)], true);
        let third = volume5(Some(2), &[piece("m.mkv", 300, &data[200..], true, false)], false);
        // The last volume is absent: the file never ends.
        let (v, _) = volumes_of(&[first.clone(), second.clone()]).await;
        assert_eq!(assemble(&v).unwrap_err(), RarError::MissingVolume);
        // The first volume is absent: a file continues from nowhere.
        let (v, _) = volumes_of(&[second.clone(), third.clone()]).await;
        assert_eq!(assemble(&v).unwrap_err(), RarError::MissingVolume);
        // The middle one is absent: sizes do not add up (and the numbers jump).
        let (v, _) = volumes_of(&[first.clone(), third.clone()]).await;
        assert!(matches!(assemble(&v).unwrap_err(), RarError::Corrupt(_)));
        // Volumes in the wrong order.
        let (v, _) = volumes_of(&[first, third, second]).await;
        assert!(assemble(&v).is_err());
    }

    #[tokio::test]
    async fn damaged_headers_are_errors_not_panics() {
        let data = payload(200);
        let good5 = volume5(None, &[piece("m.mkv", 200, &data, false, false)], false);
        let good4 = volume4(&[file4("m.mkv", 200, &data, false, false, 0x30, 0)], false, 0);
        for good in [&good5, &good4] {
            for i in 0..good.len().min(160) {
                for delta in [1u8, 0x80, 0xFF] {
                    let mut bad = good.clone();
                    bad[i] ^= delta;
                    let _ = read_volume(&MemFile(bad)).await;
                }
            }
            for cut in [0, 1, 7, 8, 12, 20, 30, 50, good.len() - 1] {
                let _ = read_volume(&MemFile(good[..cut.min(good.len())].to_vec())).await;
            }
        }
        // A flipped bit inside a header is caught by its checksum.
        let mut bad = good5.clone();
        bad[SIG5.len() + 8] ^= 0x01;
        assert!(read_volume(&MemFile(bad)).await.is_err());
        assert_eq!(read_volume(&MemFile(b"PK\x03\x04 not a rar".to_vec())).await.unwrap_err(), RarError::NotRar);
        assert_eq!(read_volume(&MemFile(Vec::new())).await.unwrap_err(), RarError::NotRar);
    }

    #[tokio::test]
    async fn a_volume_cut_short_inside_file_data_is_reported() {
        let data = payload(500);
        let full = volume5(None, &[piece("m.mkv", 500, &data, false, false)], false);
        let cut = &full[..full.len() - 200];
        assert!(matches!(read_volume(&MemFile(cut.to_vec())).await.unwrap_err(), RarError::Corrupt(_)));
    }

    // ---- real archives, from the libarchive test suite (BSD-2-Clause, tests/fixtures/rar/README) ----

    const REAL5_STORED: &[u8] = include_bytes!("../../tests/fixtures/rar/test_read_format_rar5_stored.rar");
    const REAL4_NOEOF: &[u8] = include_bytes!("../../tests/fixtures/rar/test_read_format_rar_noeof.rar");
    const REAL5_MULTI: [&[u8]; 3] = [
        include_bytes!("../../tests/fixtures/rar/test_read_format_rar5_multiarchive.part01.rar"),
        include_bytes!("../../tests/fixtures/rar/test_read_format_rar5_multiarchive.part02.rar"),
        include_bytes!("../../tests/fixtures/rar/test_read_format_rar5_multiarchive.part03.rar"),
    ];

    #[tokio::test]
    async fn a_real_rar5_stored_archive_is_read_back_exactly() {
        let (vols, srcs) = volumes_of(&[REAL5_STORED.to_vec()]).await;
        let files = assemble(&vols).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].name.as_str(), files[0].size), ("helloworld.txt", 29));
        assert_eq!(read_all(&files[0], &srcs).await, b"hello libarchive test suite!\n");
    }

    #[tokio::test]
    async fn a_real_rar4_archive_without_an_end_block_is_read_back_exactly() {
        let (vols, srcs) = volumes_of(&[REAL4_NOEOF.to_vec()]).await;
        assert_eq!(vols[0].format, Format::V4);
        assert!(!vols[0].more_volumes);
        let files = assemble(&vols).unwrap();
        assert_eq!(files[0].name, "test.txt");
        assert_eq!(read_all(&files[0], &srcs).await, b"test text document\r\n");
    }

    #[tokio::test]
    async fn a_real_multi_volume_compressed_rar5_archive_is_chained_and_an_incomplete_set_is_caught() {
        let (vols, _) = volumes_of(&REAL5_MULTI.map(<[u8]>::to_vec)).await;
        assert_eq!(vols.iter().map(|v| v.number).collect::<Vec<_>>(), vec![None, Some(1), Some(2)]);
        assert!(vols[0].files[0].split_after && vols[1].files[0].split_before && vols[1].files[0].split_after);
        assert!(vols.iter().all(|v| v.files.iter().all(|f| !f.stored)));
        // The three parts are the start of a longer set: the file is still open at the end.
        assert_eq!(assemble(&vols).unwrap_err(), RarError::MissingVolume);
        // A volume missing from the middle of the real set is still caught by the numbering.
        let (gap, _) = volumes_of(&[REAL5_MULTI[0].to_vec(), REAL5_MULTI[2].to_vec()]).await;
        assert!(assemble(&gap).is_err());
    }

    #[tokio::test]
    async fn a_compressed_member_split_over_volumes_unpacks_and_reads_at_random() {
        // The packed stream of a real member, cut into three volumes.
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/rar/compressed/test_read_format_rar5_multiple_files.rar"
        ))
        .unwrap();
        let real = read_volume(&MemFile(bytes.clone())).await.unwrap();
        let f = real.files.iter().find(|f| f.unpacked > 500 && !f.stored).unwrap().clone();
        let packed = bytes[f.data_off as usize..(f.data_off + f.data_len) as usize].to_vec();
        let (a, rest) = packed.split_at(packed.len() / 3);
        let (b, c) = rest.split_at(rest.len() / 2);
        fn mk<'a>(data: &'a [u8], size: u64, crc: u32, before: bool, after: bool) -> Piece5<'a> {
            let mut p = piece("Doc.txt", size, data, before, after);
            p.method = 3;
            p.crc = crc;
            p
        }
        let (size, crc) = (f.unpacked, f.crc.unwrap());
        let raw = vec![
            volume5(None, &[mk(a, size, crc, false, true)], true),
            volume5(Some(1), &[mk(b, size, crc, true, true)], true),
            volume5(Some(2), &[mk(c, size, crc, true, false)], false),
        ];
        let (vols, srcs) = volumes_of(&raw).await;
        let files = assemble(&vols).unwrap();
        assert_eq!((files.len(), files[0].pieces.len(), files[0].size), (1, 3, f.unpacked));
        let whole = read_all(&files[0], &srcs).await;
        assert_eq!(whole.len() as u64, f.unpacked);
        let r = files[0].open(&srcs).unwrap();
        for off in [whole.len() as u64 - 7, 0, 100, 333] {
            let mut buf = vec![0u8; 50];
            let n = r.read_at(off, &mut buf).await.unwrap();
            assert_eq!(&buf[..n], &whole[off as usize..off as usize + n]);
        }
        // A damaged byte in the packed data is caught by the checksum or the decoder.
        let mut bad = raw.clone();
        let mid = bad[1].len() - 40;
        bad[1][mid] ^= 0x55;
        let (vols, srcs) = volumes_of(&bad).await;
        let files = assemble(&vols).unwrap();
        let r = files[0].open(&srcs).unwrap();
        let mut buf = vec![0u8; whole.len()];
        assert!(r.read_at(0, &mut buf).await.is_err());
    }
    #[test]
    fn varints() {
        for v in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX] {
            let enc = vint(v);
            assert_eq!(Cur::new(&enc).vint().unwrap(), v);
        }
        // Eleven continuation bytes overflow.
        assert!(Cur::new(&[0x80; 11]).vint().is_err());
        assert!(Cur::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F]).vint().is_err());
    }
}
