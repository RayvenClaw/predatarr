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

use super::crypt::CbcRead;
use super::rarcrypt::{KeyRing, MAX_KDF_LOG2, check_sum};
use super::rarlz::{Params, RarStream};
use super::read::{Composite, Extent, MemFile, ReadAt, ReadError};
use super::seqread::{Factory, Producer, SeqFile};
use crate::usenet::crc32::crc32;

pub(crate) const SIG5: &[u8] = b"Rar!\x1a\x07\x01\x00";
pub(crate) const SIG4: &[u8] = b"Rar!\x1a\x07\x00";
/// Largest header accepted (RAR5 allows 2 MiB; real ones are a few hundred bytes).
const MAX_HEADER: usize = 1 << 20;
/// Most blocks read from one volume.
const MAX_BLOCKS: usize = 10_000;
const MAX_NAME: usize = 4096;
/// Why a key was not derived: its cost alone, or what the release's keys cost together.
const KDF_REFUSED: &str = "encrypted archive with too costly a key derivation";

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
    /// Encrypted, and no password was offered (docs/specs/streaming.md §18.3).
    #[error("the archive is encrypted and no password was offered")]
    NeedsPassword,
    /// Encrypted, and none of the offered passwords opens it.
    #[error("none of the offered passwords opens the encrypted archive")]
    WrongPassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    V4,
    V5,
}

/// How one piece of a file is encrypted, as its header records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crypt {
    /// RAR 5: AES-256-CBC, PBKDF2-HMAC-SHA256 with `2^kdf` iterations; `check` is the stored password
    /// check value (8 bytes) and its 4-byte checksum, when the archive has one. `tweaked` means the
    /// stored CRC32 is a keyed one, which is not checked here.
    V5 { kdf: u8, salt: [u8; 16], iv: [u8; 16], check: Option<[u8; 12]>, tweaked: bool },
    /// RAR 3/4: AES-128-CBC with the key and IV the salt and the password give.
    V4 { salt: [u8; 8] },
}

impl Crypt {
    /// Whether two pieces are parts of the same CBC stream: the same key parameters and IV (the password
    /// check value and the checksum flags may differ between the headers of a split file).
    fn same_stream(&self, other: &Crypt) -> bool {
        match (self, other) {
            (Crypt::V5 { kdf: k1, salt: s1, iv: i1, .. }, Crypt::V5 { kdf: k2, salt: s2, iv: i2, .. }) => {
                k1 == k2 && s1 == s2 && i1 == i2
            }
            (Crypt::V4 { salt: a }, Crypt::V4 { salt: b }) => a == b,
            _ => false,
        }
    }
}

/// How the headers of an archive are encrypted (`-hp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderCrypt {
    /// RAR 5: the encryption header; every later header is `IV (16) + AES-256-CBC(header, padded)`.
    V5 { kdf: u8, salt: [u8; 16], check: Option<[u8; 12]> },
    /// RAR 3/4: every later header is `salt (8) + AES-128-CBC(header, padded)`.
    V4,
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
    /// How the data is encrypted, when it is.
    pub crypt: Option<Crypt>,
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
    /// The headers are encrypted and could not be read (no password offered): `files` is empty.
    pub headers_encrypted: bool,
    /// How the headers are encrypted, when they are (whether or not they could be read).
    pub header_crypt: Option<HeaderCrypt>,
    pub files: Vec<FileEntry>,
    /// The end-of-archive header says another volume follows.
    pub more_volumes: bool,
}

/// A parsed block, before its position is known.
enum Block {
    Main { solid: bool, number: Option<u64> },
    File(FileEntry),
    End { more: bool },
    EncryptedHeaders(HeaderCrypt),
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

/// The fields of a RAR 5 encryption record.
struct Enc5 {
    kdf: u8,
    salt: [u8; 16],
    iv: Option<[u8; 16]>,
    check: Option<[u8; 12]>,
    flags: u64,
}

/// The key derivation parameters of a RAR 5 encryption record: version (only 0 is known), flags (bit 0
/// password check value present), the iteration count as a power of two, salt, and for a file the IV.
fn encryption5(c: &mut Cur<'_>, with_iv: bool) -> Result<Enc5, RarError> {
    if c.vint()? != 0 {
        return Err(RarError::Unsupported("encrypted archive of a RAR version this player does not know"));
    }
    let flags = c.vint()?;
    let kdf = c.u8()?;
    if kdf > MAX_KDF_LOG2 {
        return Err(RarError::Unsupported("encrypted archive with a key derivation above 2^22 iterations"));
    }
    let salt: [u8; 16] = c.take(16)?.try_into().map_err(|_| RarError::Corrupt("salt"))?;
    let iv = if with_iv { Some(<[u8; 16]>::try_from(c.take(16)?).map_err(|_| RarError::Corrupt("iv"))?) } else { None };
    let check = if flags & 0x1 != 0 {
        Some(<[u8; 12]>::try_from(c.take(12)?).map_err(|_| RarError::Corrupt("password check"))?)
    } else {
        None
    };
    Ok(Enc5 { kdf, salt, iv, check, flags })
}

/// `data_off` is where the data area of this block starts (the caller knows: after an encrypted header
/// it is not the end of the plain header bytes).
fn parse5(header: &[u8], data_off: u64) -> Result<Parsed, RarError> {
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
            let mut crypt: Option<Crypt> = None;
            let mut e = Cur::new(header.get(tail_start..).unwrap_or_default());
            while e.remaining() > 0 {
                let rec = usize::try_from(e.vint()?).map_err(|_| RarError::Corrupt("extra record"))?;
                let start = e.pos;
                let end = start.checked_add(rec).ok_or(RarError::Corrupt("extra record"))?;
                if end > e.buf.len() {
                    return Err(RarError::Corrupt("extra record"));
                }
                if e.vint()? == 0x01 {
                    let Enc5 { kdf, salt, iv, check, flags } = encryption5(&mut e, true)?;
                    crypt = Some(Crypt::V5 {
                        kdf,
                        salt,
                        iv: iv.ok_or(RarError::Corrupt("iv"))?,
                        check,
                        tweaked: flags & 0x2 != 0,
                    });
                }
                e.pos = end;
            }
            if ff & 0x1 != 0 {
                // A directory has no data to play.
                Block::Other
            } else {
                Block::File(FileEntry {
                    name,
                    unpacked,
                    data_off,
                    data_len,
                    split_before: flags & 0x8 != 0,
                    split_after: flags & 0x10 != 0,
                    stored: (comp >> 7) & 0x7 == 0,
                    encrypted: crypt.is_some(),
                    crypt,
                    solid: comp & 0x40 != 0,
                    // A keyed (tweaked) checksum is not the CRC32 of the data: nothing to compare with.
                    crc: if matches!(crypt, Some(Crypt::V5 { tweaked: true, .. })) { None } else { crc },
                    unp_ver: (comp & 0x3F) as u8,
                    dict: dict5(comp),
                })
            }
        }
        4 => {
            let Enc5 { kdf, salt, check, .. } = encryption5(&mut c, false)?;
            Block::EncryptedHeaders(HeaderCrypt::V5 { kdf, salt, check })
        }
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

/// `data_off`: where the data area of this block starts (see `parse5`).
fn parse4(header: &[u8], data_off: u64) -> Result<Parsed, RarError> {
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
                Block::EncryptedHeaders(HeaderCrypt::V4)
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
            // The 8-byte salt of an encrypted file follows the name.
            let crypt = if flags & 0x04 != 0 {
                if flags & 0x400 == 0 {
                    return Err(RarError::Corrupt("encrypted file without a salt"));
                }
                Some(Crypt::V4 { salt: <[u8; 8]>::try_from(c.take(8)?).map_err(|_| RarError::Corrupt("salt"))? })
            } else {
                None
            };
            let block = Block::File(FileEntry {
                name,
                unpacked: unp,
                data_off,
                data_len: pack,
                split_before: flags & 0x01 != 0,
                split_after: flags & 0x02 != 0,
                stored: method == 0x30,
                encrypted: crypt.is_some(),
                crypt,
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

/// Decrypts `ct` (a whole number of AES blocks) with AES-CBC.
async fn decrypt(key: &[u8], iv: [u8; 16], ct: Vec<u8>) -> Result<Vec<u8>, RarError> {
    let len = ct.len() as u64;
    let plain = CbcRead::new(Arc::new(MemFile(ct)), key, iv, len).map_err(|_| RarError::Corrupt("encrypted block"))?;
    let mut out = vec![0u8; usize::try_from(len).map_err(|_| RarError::Corrupt("encrypted block"))?];
    let got = plain.read_at(0, &mut out).await?;
    out.truncate(got);
    Ok(out)
}

/// Runs a key derivation on the blocking pool.
async fn derive<T: Send + 'static>(f: impl FnOnce() -> Option<T> + Send + 'static) -> Result<T, RarError> {
    crate::panics::blocking(f)
        .await
        .ok_or(RarError::Corrupt("key derivation"))?
        .ok_or(RarError::Unsupported(KDF_REFUSED))
}

/// `n` rounded up to a whole AES block.
fn block_up(n: usize) -> Option<usize> {
    n.checked_add(15).map(|x| (x / 16).saturating_mul(16))
}

/// How the headers after the first are read.
enum Mode {
    Plain,
    /// RAR 5: the key of the encryption header. Each header is its own IV and its blocks.
    V5(Arc<super::rarcrypt::Key5>),
    /// RAR 3/4: each header is its own salt and blocks, under the password at this index of the ring.
    V4(usize),
}

/// Reads the headers of one volume that has no encrypted headers (see [`read_volume_with`]).
pub async fn read_volume(src: &dyn ReadAt) -> Result<Volume, RarError> {
    read_volume_with(src, &KeyRing::new(&[])).await
}

/// Reads the headers of one volume. Encrypted headers (`-hp`) are read with the ring's passwords:
/// with none the volume comes back with `headers_encrypted` set and no files.
pub async fn read_volume_with(src: &dyn ReadAt, ring: &Arc<KeyRing>) -> Result<Volume, RarError> {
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
    let mut vol = Volume {
        format,
        number: None,
        solid: false,
        headers_encrypted: false,
        header_crypt: None,
        files: Vec::new(),
        more_volumes: false,
    };
    let mut mode = Mode::Plain;
    // The password of this volume's headers is certain (a check value matched, or a header decrypted
    // and its checksum held): from then on a failure is damage, not a wrong password.
    let mut certain = false;
    for _ in 0..MAX_BLOCKS {
        if pos >= len {
            break;
        }
        let left = usize::try_from(len.saturating_sub(pos)).unwrap_or(usize::MAX);
        // The header (plain), where its data starts, and how many bytes of the volume it took.
        let (parsed, data_len, advance): (Parsed, u64, u64) = match &mode {
            Mode::Plain => {
                let prefix = read_exact(src, pos, left.min(16)).await?;
                let total = match format {
                    Format::V5 => header_len5(&prefix)?,
                    Format::V4 => header_len4(&prefix)?,
                };
                if total > MAX_HEADER || total > left {
                    return Err(RarError::Corrupt("header reaches past the volume"));
                }
                let header = read_exact(src, pos, total).await?;
                let data_off = pos.checked_add(total as u64).ok_or(RarError::Corrupt("offset"))?;
                let parsed = match format {
                    Format::V5 => parse5(&header, data_off)?,
                    Format::V4 => parse4(&header, data_off)?,
                };
                let data_len = parsed.data_len;
                (parsed, data_len, total as u64)
            }
            Mode::V5(key) => {
                // IV, then the header's blocks. The first block holds the CRC32 and the size, which
                // say how many blocks there are.
                if left < 32 {
                    return Err(RarError::Corrupt("header reaches past the volume"));
                }
                let iv: [u8; 16] = read_exact(src, pos, 16).await?.try_into().map_err(|_| RarError::Corrupt("iv"))?;
                let first = decrypt(key.key.as_slice(), iv, read_exact(src, pos.saturating_add(16), 16).await?).await?;
                let total = match header_len5(&first) {
                    Ok(t) => t,
                    Err(_) if !certain => return Err(RarError::WrongPassword),
                    Err(e) => return Err(e),
                };
                let enc = block_up(total).ok_or(RarError::Corrupt("header size"))?;
                if total > MAX_HEADER || enc.saturating_add(16) > left {
                    return Err(RarError::Corrupt("header reaches past the volume"));
                }
                let plain =
                    decrypt(key.key.as_slice(), iv, read_exact(src, pos.saturating_add(16), enc).await?).await?;
                let header = plain.get(..total).ok_or(RarError::Corrupt("header size"))?;
                let advance = (enc as u64).saturating_add(16);
                let data_off = pos.checked_add(advance).ok_or(RarError::Corrupt("offset"))?;
                let parsed = match parse5(header, data_off) {
                    Ok(p) => p,
                    Err(RarError::Corrupt("header checksum")) if !certain => return Err(RarError::WrongPassword),
                    Err(e) => return Err(e),
                };
                certain = true;
                let data_len = parsed.data_len;
                (parsed, data_len, advance)
            }
            Mode::V4(index) => {
                if left < 24 {
                    return Err(RarError::Corrupt("header reaches past the volume"));
                }
                let salt: [u8; 8] = read_exact(src, pos, 8).await?.try_into().map_err(|_| RarError::Corrupt("salt"))?;
                let first_ct = read_exact(src, pos.saturating_add(8), 16).await?;
                let (mut idx_list, only_chosen): (Vec<usize>, bool) = if certain || ring.chosen().is_some() {
                    (vec![ring.chosen().unwrap_or(*index)], true)
                } else {
                    ((0..ring.len()).collect(), false)
                };
                let mut found: Option<(usize, Vec<u8>, usize)> = None;
                for i in idx_list.drain(..) {
                    let r = Arc::clone(ring);
                    let key = derive(move || r.key4(i, &salt)).await?;
                    let first = decrypt(key.key.as_slice(), key.iv, first_ct.clone()).await?;
                    let Ok(total) = header_len4(&first) else { continue };
                    let enc = block_up(total).ok_or(RarError::Corrupt("header size"))?;
                    if total > MAX_HEADER || enc.saturating_add(8) > left {
                        continue;
                    }
                    let plain =
                        decrypt(key.key.as_slice(), key.iv, read_exact(src, pos.saturating_add(8), enc).await?).await?;
                    // The header's CRC16 tells a right password from a wrong one: (1 in 65536 gets by).
                    let ok = plain.get(..total).is_some_and(|h| parse4(h, 0).is_ok());
                    if ok {
                        found = Some((i, plain, total));
                        break;
                    }
                }
                let Some((i, plain, total)) = found else {
                    return Err(if only_chosen && certain {
                        RarError::Corrupt("header checksum")
                    } else {
                        RarError::WrongPassword
                    });
                };
                ring.choose(i);
                certain = true;
                let enc = block_up(total).ok_or(RarError::Corrupt("header size"))?;
                let advance = (enc as u64).saturating_add(8);
                let data_off = pos.checked_add(advance).ok_or(RarError::Corrupt("offset"))?;
                let header = plain.get(..total).ok_or(RarError::Corrupt("header size"))?;
                let parsed = parse4(header, data_off)?;
                let data_len = parsed.data_len;
                (parsed, data_len, advance)
            }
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
            Block::EncryptedHeaders(hc) => {
                vol.header_crypt = Some(hc);
                if ring.is_empty() {
                    vol.headers_encrypted = true;
                    break;
                }
                mode = match hc {
                    HeaderCrypt::V5 { kdf, salt, check } => {
                        let key = pick5(ring, kdf, salt, check, src, pos.saturating_add(advance)).await?;
                        certain = check.is_some();
                        Mode::V5(key)
                    }
                    HeaderCrypt::V4 => Mode::V4(ring.chosen().unwrap_or(0)),
                };
            }
            Block::Other => {}
        }
        pos = pos.checked_add(advance).and_then(|p| p.checked_add(data_len)).ok_or(RarError::Corrupt("offset"))?;
        if pos > len {
            // The data area runs past the volume: the volume is cut short (an incomplete post).
            if let Some(last) = vol.files.last()
                && last.data_off.checked_add(last.data_len).is_some_and(|end| end > len)
            {
                return Err(RarError::Corrupt("file data reaches past the volume"));
            }
            break;
        }
        if vol.files.last().is_some_and(|f| f.split_after) {
            // The file goes on in the next volume, so nothing but the end block can follow here, and all
            // it would say is that there is a next volume. Reading it costs a whole article per volume.
            vol.more_volumes = true;
            break;
        }
    }
    Ok(vol)
}

/// The RAR 5 key for the encryption header: the first candidate whose derived check value matches the
/// stored one. Without a stored check value the next header decides: the first candidate under which
/// it decrypts to a header whose CRC32 holds. `after` is where that header starts.
async fn pick5(
    ring: &Arc<KeyRing>,
    kdf: u8,
    salt: [u8; 16],
    check: Option<[u8; 12]>,
    src: &dyn ReadAt,
    after: u64,
) -> Result<Arc<super::rarcrypt::Key5>, RarError> {
    let order: Vec<usize> = match ring.chosen() {
        Some(i) => vec![i],
        None => (0..ring.len()).collect(),
    };
    for i in order {
        let r = Arc::clone(ring);
        let key = derive(move || r.key5(i, &salt, kdf)).await?;
        let fits = match check {
            Some(c) => c.get(..8) == Some(&key.check[..]) && c.get(8..) == Some(&check_sum(&key.check)[..]),
            None => first_header_holds(src, after, &key).await?,
        };
        if fits {
            ring.choose(i);
            return Ok(key);
        }
    }
    Err(RarError::WrongPassword)
}

/// Whether the header at `pos` decrypts under `key` to one whose CRC32 holds.
async fn first_header_holds(src: &dyn ReadAt, pos: u64, key: &super::rarcrypt::Key5) -> Result<bool, RarError> {
    let left = src.len().saturating_sub(pos);
    if left < 32 {
        // Nothing follows: there is nothing to tell the password by.
        return Ok(true);
    }
    let iv: [u8; 16] = read_exact(src, pos, 16).await?.try_into().map_err(|_| RarError::Corrupt("iv"))?;
    let first = decrypt(key.key.as_slice(), iv, read_exact(src, pos.saturating_add(16), 16).await?).await?;
    let Ok(total) = header_len5(&first) else { return Ok(false) };
    let enc = block_up(total).ok_or(RarError::Corrupt("header size"))?;
    if total > MAX_HEADER || (enc as u64).saturating_add(16) > left {
        return Ok(false);
    }
    let plain = decrypt(key.key.as_slice(), iv, read_exact(src, pos.saturating_add(16), enc).await?).await?;
    Ok(plain.get(..total).is_some_and(|h| {
        let stored = h.get(..4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_le_bytes);
        stored == Some(crc32(h.get(4..).unwrap_or_default()))
    }))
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

/// One piece of a file: where its data is in a volume and how it is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// The volume's index in the order the volumes were given.
    pub volume: usize,
    pub start: u64,
    pub len: u64,
    pub crypt: Option<Crypt>,
}

/// A file of the archive and where its bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerFile {
    pub name: String,
    /// The unpacked size.
    pub size: u64,
    /// The stored or packed data, in file order.
    pub pieces: Vec<Piece>,
    /// Set when the data is compressed: the pieces then hold the packed stream.
    pub comp: Option<CompInfo>,
    /// The CRC32 of the unpacked file as the last piece states it (none for RAR 5 encrypted files).
    pub crc: Option<u32>,
}

/// Decrypts a piece on first use: the key derivation is CPU work (some 10 ms for RAR 5, some 10 to 300
/// ms for RAR 3/4), so it runs on the blocking pool and only for pieces that are read.
struct LazyCbc {
    ciphertext: Arc<dyn ReadAt>,
    crypt: Crypt,
    ring: Arc<KeyRing>,
    /// The bytes to expose (the padding of the last block is left out for a stored file).
    len: u64,
    plain: tokio::sync::OnceCell<Result<CbcRead, ReadError>>,
}

impl LazyCbc {
    async fn get(&self) -> Result<&CbcRead, ReadError> {
        let r = self
            .plain
            .get_or_init(|| async {
                let index = self.ring.chosen().ok_or(ReadError::Corrupt("no password was chosen"))?;
                let ring = Arc::clone(&self.ring);
                let crypt = self.crypt;
                let (key, iv): (Vec<u8>, [u8; 16]) = crate::panics::blocking(move || match crypt {
                    Crypt::V5 { kdf, salt, iv, .. } => ring.key5(index, &salt, kdf).map(|k| (k.key.to_vec(), iv)),
                    Crypt::V4 { salt } => ring.key4(index, &salt).map(|k| (k.key.to_vec(), k.iv)),
                })
                .await
                .flatten()
                .ok_or(ReadError::Corrupt("key derivation"))?;
                let key = zeroize::Zeroizing::new(key);
                CbcRead::new(Arc::clone(&self.ciphertext), key.as_slice(), iv, self.len)
                    .map_err(|_| ReadError::Corrupt("encrypted data"))
            })
            .await;
        r.as_ref().map_err(|e| *e)
    }
}

impl ReadAt for LazyCbc {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at<'a>(
        &'a self,
        off: u64,
        buf: &'a mut [u8],
    ) -> futures_util::future::BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move { self.get().await?.read_at(off, buf).await })
    }

    fn warm(&self, off: u64, len: u64) -> futures_util::future::BoxFuture<'_, ()> {
        // The plain bytes sit where their ciphertext does; the block before is in the same article or
        // one read away.
        self.ciphertext.warm(off, len)
    }
}

impl InnerFile {
    /// The file as one seekable source over the volumes' sources. A compressed file is unpacked as
    /// it is read (see [`super::seqread`]); this must be called inside the async runtime. `ring` holds
    /// the password to decrypt encrypted pieces with (chosen by [`choose_password`]).
    pub fn open(&self, volumes: &[Arc<dyn ReadAt>], ring: &Arc<KeyRing>) -> Result<Arc<dyn ReadAt>, RarError> {
        let mut extents = Vec::with_capacity(self.pieces.len());
        for p in &self.pieces {
            let source = volumes.get(p.volume).ok_or(RarError::MissingVolume)?;
            extents.push(Extent { source: Arc::clone(source), start: p.start, len: p.len });
        }
        let raw = Composite::new(extents)?;
        // An encrypted file is one CBC stream: a split file's pieces are consecutive parts of the same
        // ciphertext (cut anywhere, not at block ends, and all with the same salt and IV), so it is
        // decrypted after the pieces are joined.
        let packed: Arc<dyn ReadAt> = match self.pieces.first().and_then(|p| p.crypt) {
            None if self.pieces.iter().any(|p| p.crypt.is_some()) => {
                return Err(RarError::Corrupt("pieces of a file are encrypted differently"));
            }
            None => Arc::new(raw),
            Some(crypt) => {
                if self.pieces.iter().any(|p| !p.crypt.is_some_and(|c| c.same_stream(&crypt))) {
                    return Err(RarError::Corrupt("pieces of a file are encrypted differently"));
                }
                // Only whole blocks decrypt; the padding of a stored file is not part of it.
                let whole = (raw.len() / 16).saturating_mul(16);
                let len = if self.comp.is_none() { self.size.min(whole) } else { whole };
                Arc::new(LazyCbc {
                    ciphertext: Arc::new(raw),
                    crypt,
                    ring: Arc::clone(ring),
                    len,
                    plain: tokio::sync::OnceCell::new(),
                })
            }
        };
        let Some(c) = self.comp else { return Ok(packed) };
        let params = Params { v5: c.v5, unp_ver: c.unp_ver, dict: c.dict, size: self.size, crc: c.crc };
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
    pieces: Vec<Piece>,
    /// Set for compressed files, taken from the first piece; `crc` is the last piece's.
    comp: Option<CompInfo>,
    crc: Option<u32>,
}

/// Chains file pieces across `volumes`, given in volume order. Refuses what cannot be streamed.
/// Encrypted files are kept (with how each piece is encrypted): [`choose_password`] says whether a
/// password opens them.
pub fn assemble(volumes: &[Volume]) -> Result<Vec<InnerFile>, RarError> {
    let mut done = Vec::new();
    let mut open: Option<Building> = None;
    let mut last_number: Option<u64> = None;
    for (vi, vol) in volumes.iter().enumerate() {
        if vol.headers_encrypted {
            return Err(RarError::NeedsPassword);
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
            if f.solid {
                return Err(RarError::Unsupported("solid archive"));
            }
            let comp = (!f.stored).then_some(CompInfo {
                v5: vol.format == Format::V5,
                unp_ver: f.unp_ver,
                dict: f.dict,
                crc: f.crc,
            });
            let piece = Piece { volume: vi, start: f.data_off, len: f.data_len, crypt: f.crypt };
            if f.split_before {
                match open.as_mut() {
                    Some(b) if b.name == f.name && b.comp.is_some() == comp.is_some() => {
                        b.sizes.push(f.unpacked);
                        b.pieces.push(piece);
                        b.crc = f.crc;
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
                open = Some(Building {
                    name: f.name.clone(),
                    sizes: vec![f.unpacked],
                    pieces: vec![piece],
                    comp,
                    crc: f.crc,
                });
            }
            if f.split_after {
                if fi.saturating_add(1) != count {
                    return Err(RarError::Corrupt("a file continues but is not the last in its volume"));
                }
            } else if let Some(Building { name, sizes, pieces, comp, crc }) = open.take() {
                let packed = pieces
                    .iter()
                    .try_fold(0u64, |a, p| a.checked_add(p.len))
                    .ok_or(RarError::Corrupt("file size overflows"))?;
                let encrypted = pieces.iter().any(|p| p.crypt.is_some());
                if encrypted && packed % 16 != 0 {
                    // AES-CBC needs whole blocks: the last one was cut off.
                    return Err(RarError::Corrupt("encrypted data is not whole blocks"));
                }
                let size = if comp.is_some() {
                    // Every part states the size of the whole file.
                    let first = sizes.first().copied().unwrap_or(0);
                    if sizes.iter().any(|&s| s != first) {
                        return Err(RarError::Corrupt("file parts disagree about its size"));
                    }
                    first
                } else if encrypted {
                    // The last piece is padded to whole AES blocks: the real size is the largest the
                    // headers state, at most 15 bytes less than what is stored.
                    let total = sizes.iter().copied().max().unwrap_or(0);
                    if total > packed || packed.saturating_sub(total) >= 16 {
                        return Err(RarError::Corrupt("file pieces do not add up to its size"));
                    }
                    total
                } else {
                    if !sizes.contains(&packed) {
                        return Err(RarError::Corrupt("file pieces do not add up to its size"));
                    }
                    packed
                };
                done.push(InnerFile { name, size, pieces, comp, crc });
            }
        }
    }
    if open.is_some() {
        return Err(RarError::MissingVolume);
    }
    Ok(done)
}

/// How many bytes of the start of an encrypted file are read to see whether they make sense.
const PROBE: u64 = 4096;
/// The largest stored file whose CRC32 is computed to test a password.
const SMALL_CRC: u64 = 4 << 20;

/// Settles the password of an archive whose headers were plain but whose files are encrypted: the first
/// candidate that fits wins and is remembered in `ring`. A RAR 5 file carries a password check value that
/// decides alone. Otherwise (RAR 3/4) the start of the file is read through the real reader, the
/// decoder included, and must be a known file type; a small stored file can also be told by its CRC32.
/// `NeedsPassword` when no candidate was offered, `WrongPassword` when none fits. Does nothing when
/// nothing is encrypted or a password is already chosen.
pub async fn choose_password(
    files: &[InnerFile],
    volumes: &[Arc<dyn ReadAt>],
    ring: &Arc<KeyRing>,
) -> Result<(), RarError> {
    let encrypted: Vec<&InnerFile> =
        files.iter().filter(|f| f.pieces.first().is_some_and(|p| p.crypt.is_some())).collect();
    if encrypted.is_empty() || ring.chosen().is_some() {
        return Ok(());
    }
    if ring.is_empty() {
        return Err(RarError::NeedsPassword);
    }
    for index in 0..ring.len() {
        ring.choose(index);
        if try_candidate(&encrypted, volumes, ring, index).await? {
            return Ok(());
        }
    }
    ring.clear_choice();
    Err(RarError::WrongPassword)
}

/// Whether the password at `index` (already set as the ring's choice) opens these encrypted files.
async fn try_candidate(
    files: &[&InnerFile],
    volumes: &[Arc<dyn ReadAt>],
    ring: &Arc<KeyRing>,
    index: usize,
) -> Result<bool, RarError> {
    for f in files {
        // RAR 5 with a check value: the header alone decides.
        if let Some(Crypt::V5 { kdf, salt, check: Some(stored), .. }) = f.pieces.first().and_then(|p| p.crypt) {
            let r = Arc::clone(ring);
            let key = crate::panics::blocking(move || r.key5(index, &salt, kdf))
                .await
                .ok_or(RarError::Corrupt("key derivation"))?
                .ok_or(RarError::Unsupported(KDF_REFUSED))?;
            return Ok(stored.get(..8) == Some(&key.check[..]) && stored.get(8..) == Some(&check_sum(&key.check)[..]));
        }
        // Otherwise read the start of the file as it would be played.
        let opened = f.open(volumes, ring)?;
        let want = usize::try_from(opened.len().min(PROBE)).unwrap_or(0);
        if want == 0 {
            continue;
        }
        let mut head = vec![0u8; want];
        if let Ok(n) = opened.read_at(0, &mut head).await
            && !matches!(super::detect::sniff(head.get(..n).unwrap_or_default()), super::detect::Kind::Other)
        {
            return Ok(true);
        }
        // An unknown type: a small stored file can still be told by its CRC32.
        if f.comp.is_none()
            && f.size <= SMALL_CRC
            && let Some(crc) = f.crc
        {
            let mut all = vec![0u8; usize::try_from(f.size).unwrap_or(0)];
            if opened.read_at(0, &mut all).await.is_ok_and(|n| n == all.len()) && crc32(&all) == crc {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
        let c = f.open(srcs, &KeyRing::new(&[])).unwrap();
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
        p.solid = true;
        assert_eq!(check(vec![volume5(None, &[p], false)]).await, RarError::Unsupported("solid archive"));
        assert_eq!(
            check(vec![volume4(&[file4("m.mkv", 100, &data, false, false, 0x30, 0x10)], false, 0)]).await,
            RarError::Unsupported("solid archive")
        );
    }

    /// Encrypted files are assembled (how they are encrypted is kept); without a password the choice
    /// says so, and encrypted headers cannot be read at all.
    #[tokio::test]
    async fn encrypted_archives_need_a_password_when_none_was_offered() {
        let data = payload(96);
        let none = KeyRing::new(&[]);
        let mut p = piece("m.mkv", 96, &data, false, false);
        p.encrypted = true;
        for raw in
            [volume5(None, &[p], false), volume4(&[file4("m.mkv", 96, &data, false, false, 0x30, 0x04)], false, 0)]
        {
            let (vols, srcs) = volumes_of(&[raw]).await;
            let files = assemble(&vols).unwrap();
            assert!(files[0].pieces[0].crypt.is_some());
            assert_eq!(choose_password(&files, &srcs, &none).await.unwrap_err(), RarError::NeedsPassword);
        }
        // Encrypted headers: RAR5 has an encryption block, RAR4 a flag in the main header.
        let mut enc5 = SIG5.to_vec();
        enc5.extend(block5(4, 0, &[], 0, &[vint(0), vec![0u8; 20]].concat()));
        for raw in [enc5, volume4(&[], false, 0x0080)] {
            let (vols, _) = volumes_of(&[raw]).await;
            assert!(vols[0].headers_encrypted && vols[0].header_crypt.is_some());
            assert_eq!(assemble(&vols).unwrap_err(), RarError::NeedsPassword);
        }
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
        let r = files[0].open(&srcs, &KeyRing::new(&[])).unwrap();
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
        let r = files[0].open(&srcs, &KeyRing::new(&[])).unwrap();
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
