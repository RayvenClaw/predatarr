//! A reader for ZIP files (docs/specs/streaming.md §22.4), made for books: the central directory at
//! the end of the file is read first, so only the entries that are asked for are fetched. The bytes
//! come from Usenet, so every size, count and offset is bounded and checked, an entry is inflated
//! only up to the size it declares (and a limit of the caller), and its CRC-32 must match.
//! Encryption and archives in several parts are refused; ZIP64 (sizes past 4 GiB, as a film needs) is read.
//!
//! A film in a ZIP release plays too: [`Zip::open_entry`] gives a stored entry as a window on the posted
//! file (seekable), and a deflate entry as a decoder that runs front to back (`seqread`).

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use tokio::runtime::Handle;

use super::read::{Composite, Extent, ReadAt, ReadError};
use super::seqread::{Producer, SeqFile};
use crate::usenet::crc32::crc32;

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
const EOCD_LEN: u64 = 22;
const EOCD64_LOCATOR_SIG: u32 = 0x0706_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const EOCD64_LOCATOR_LEN: u64 = 20;
const EOCD64_FIXED: u64 = 56;
const ZIP64_EXTRA: u16 = 0x0001;
/// The comment after the end record is at most 64 KiB.
const EOCD_SEARCH: u64 = 65_535 + EOCD_LEN;
const CENTRAL_FIXED: usize = 46;
const LOCAL_FIXED: u64 = 30;
/// Entries a book may have; the central directory is read in one piece.
pub const MAX_ENTRIES: usize = 10_000;
const MAX_DIRECTORY: u64 = 4 << 20;
const MAX_NAME: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ZipError {
    #[error("not a ZIP file")]
    NotZip,
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    #[error("damaged ZIP file: {0}")]
    Corrupt(&'static str),
    #[error("the entry is larger than the limit")]
    TooLarge,
    #[error("the data could not be read")]
    Read,
}

impl From<ReadError> for ZipError {
    fn from(_: ReadError) -> Self {
        ZipError::Read
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    pub name: String,
    method: u16,
    crc: u32,
    comp_size: u64,
    pub size: u64,
    /// Where the local header starts.
    offset: u64,
}

impl ZipEntry {
    /// Packed with deflate: read front to back, not at random.
    pub fn is_compressed(&self) -> bool {
        self.method != 0
    }

    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

pub struct Zip {
    source: Arc<dyn ReadAt>,
    pub entries: Vec<ZipEntry>,
    by_name: HashMap<String, usize>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The data of the ZIP64 field in a central directory entry's extra fields.
fn zip64_field(mut extra: &[u8]) -> Option<&[u8]> {
    while extra.len() >= 4 {
        let id = u16_at(extra, 0)?;
        let len = usize::from(u16_at(extra, 2)?);
        let data = extra.get(4..4usize.checked_add(len)?)?;
        if id == ZIP64_EXTRA {
            return Some(data);
        }
        extra = extra.get(4usize.checked_add(len)?..)?;
    }
    None
}

fn take_u64(z: &mut &[u8]) -> Option<u64> {
    let v = u64_at(z, 0)?;
    *z = z.get(8..)?;
    Some(v)
}

fn take_u32(z: &mut &[u8]) -> Option<u32> {
    let v = u32_at(z, 0)?;
    *z = z.get(4..)?;
    Some(v)
}

async fn read_exact(source: &dyn ReadAt, off: u64, len: u64) -> Result<Vec<u8>, ZipError> {
    if off.checked_add(len).is_none_or(|end| end > source.len()) {
        return Err(ZipError::Corrupt("an offset lies outside the file"));
    }
    let mut buf = vec![0u8; usize::try_from(len).map_err(|_| ZipError::TooLarge)?];
    let got = source.read_at(off, &mut buf).await?;
    if got != buf.len() {
        return Err(ZipError::Read);
    }
    Ok(buf)
}

impl Zip {
    /// Reads the central directory of `source`.
    pub async fn open(source: Arc<dyn ReadAt>) -> Result<Zip, ZipError> {
        let len = source.len();
        if len < EOCD_LEN {
            return Err(ZipError::NotZip);
        }
        let from = len.saturating_sub(EOCD_SEARCH);
        let tail = read_exact(source.as_ref(), from, len.saturating_sub(from)).await?;
        let at = (0..=tail.len().saturating_sub(EOCD_LEN as usize))
            .rev()
            .find(|&i| u32_at(&tail, i) == Some(EOCD_SIG))
            .ok_or(ZipError::NotZip)?;
        let this_disk = u16_at(&tail, at.saturating_add(4)).ok_or(ZipError::NotZip)?;
        let dir_disk = u16_at(&tail, at.saturating_add(6)).ok_or(ZipError::NotZip)?;
        let count16 = u16_at(&tail, at.saturating_add(10)).ok_or(ZipError::NotZip)?;
        let dir_size32 = u32_at(&tail, at.saturating_add(12)).ok_or(ZipError::NotZip)?;
        let dir_off32 = u32_at(&tail, at.saturating_add(16)).ok_or(ZipError::NotZip)?;
        if this_disk != 0 && this_disk != 0xFFFF || dir_disk != 0 && dir_disk != 0xFFFF {
            return Err(ZipError::Unsupported("an archive in several parts"));
        }
        let (mut count, mut dir_size, mut dir_off) = (u64::from(count16), u64::from(dir_size32), u64::from(dir_off32));
        if count16 == 0xFFFF || dir_size32 == u32::MAX || dir_off32 == u32::MAX {
            // ZIP64: a locator right before the end record points at the larger one.
            let end_at = from.saturating_add(at as u64);
            let locator_at = end_at.checked_sub(EOCD64_LOCATOR_LEN).ok_or(ZipError::Corrupt("no ZIP64 locator"))?;
            let loc = read_exact(source.as_ref(), locator_at, EOCD64_LOCATOR_LEN).await?;
            if u32_at(&loc, 0) != Some(EOCD64_LOCATOR_SIG) {
                return Err(ZipError::Corrupt("no ZIP64 locator"));
            }
            let record_at = u64_at(&loc, 8).ok_or(ZipError::Corrupt("no ZIP64 locator"))?;
            if u32_at(&loc, 4) != Some(0) || u32_at(&loc, 16) != Some(1) {
                return Err(ZipError::Unsupported("an archive in several parts"));
            }
            let rec = read_exact(source.as_ref(), record_at, EOCD64_FIXED).await?;
            if u32_at(&rec, 0) != Some(EOCD64_SIG) {
                return Err(ZipError::Corrupt("no ZIP64 end record"));
            }
            let bad = ZipError::Corrupt("a ZIP64 end record is cut");
            if u32_at(&rec, 16).ok_or(bad)? != 0 || u32_at(&rec, 20).ok_or(bad)? != 0 {
                return Err(ZipError::Unsupported("an archive in several parts"));
            }
            count = u64_at(&rec, 32).ok_or(bad)?;
            if u64_at(&rec, 24).ok_or(bad)? != count {
                return Err(ZipError::Unsupported("an archive in several parts"));
            }
            dir_size = u64_at(&rec, 40).ok_or(bad)?;
            dir_off = u64_at(&rec, 48).ok_or(bad)?;
        }
        if count > MAX_ENTRIES as u64 {
            return Err(ZipError::Unsupported("an archive with this many entries"));
        }
        if dir_size > MAX_DIRECTORY {
            return Err(ZipError::Unsupported("a central directory this large"));
        }
        let dir = read_exact(source.as_ref(), dir_off, dir_size).await?;
        let mut entries = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        let mut by_name = HashMap::new();
        let mut pos = 0usize;
        for _ in 0..count {
            let head = dir.get(pos..).ok_or(ZipError::Corrupt("the directory ends early"))?;
            if u32_at(head, 0) != Some(CENTRAL_SIG) {
                return Err(ZipError::Corrupt("a directory entry has no signature"));
            }
            let flags = u16_at(head, 8).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let method = u16_at(head, 10).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let crc = u32_at(head, 16).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let comp = u32_at(head, 20).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let size = u32_at(head, 24).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let name_len = usize::from(u16_at(head, 28).ok_or(ZipError::Corrupt("a directory entry is cut"))?);
            let extra_len = usize::from(u16_at(head, 30).ok_or(ZipError::Corrupt("a directory entry is cut"))?);
            let comment_len = usize::from(u16_at(head, 32).ok_or(ZipError::Corrupt("a directory entry is cut"))?);
            let offset = u32_at(head, 42).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let disk = u16_at(head, 34).ok_or(ZipError::Corrupt("a directory entry is cut"))?;
            let name_end = CENTRAL_FIXED.saturating_add(name_len);
            let raw = head.get(CENTRAL_FIXED..name_end).ok_or(ZipError::Corrupt("a name is cut"))?;
            if flags & 1 != 0 {
                return Err(ZipError::Unsupported("encryption"));
            }
            if disk != 0 && disk != 0xFFFF {
                return Err(ZipError::Unsupported("an archive in several parts"));
            }
            let (mut comp64, mut size64, mut offset64) = (u64::from(comp), u64::from(size), u64::from(offset));
            if comp == u32::MAX || size == u32::MAX || offset == u32::MAX || disk == 0xFFFF {
                let extra = head
                    .get(name_end..name_end.saturating_add(extra_len))
                    .ok_or(ZipError::Corrupt("a field is cut"))?;
                let mut z = zip64_field(extra).ok_or(ZipError::Corrupt("a ZIP64 field is missing"))?;
                let bad = ZipError::Corrupt("a ZIP64 field is cut");
                // In this order, each only where the 32-bit field says so.
                if size == u32::MAX {
                    size64 = take_u64(&mut z).ok_or(bad)?;
                }
                if comp == u32::MAX {
                    comp64 = take_u64(&mut z).ok_or(bad)?;
                }
                if offset == u32::MAX {
                    offset64 = take_u64(&mut z).ok_or(bad)?;
                }
                if disk == 0xFFFF && take_u32(&mut z).ok_or(bad)? != 0 {
                    return Err(ZipError::Unsupported("an archive in several parts"));
                }
            }
            let name = if name_len > MAX_NAME || raw.contains(&0) {
                return Err(ZipError::Corrupt("a name is not valid"));
            } else {
                String::from_utf8_lossy(raw).into_owned()
            };
            by_name.entry(name.clone()).or_insert(entries.len());
            entries.push(ZipEntry { name, method, crc, comp_size: comp64, size: size64, offset: offset64 });
            pos = pos
                .checked_add(CENTRAL_FIXED)
                .and_then(|p| p.checked_add(name_len))
                .and_then(|p| p.checked_add(extra_len))
                .and_then(|p| p.checked_add(comment_len))
                .ok_or(ZipError::Corrupt("a directory entry is cut"))?;
        }
        Ok(Zip { source, entries, by_name })
    }

    pub fn find(&self, name: &str) -> Option<&ZipEntry> {
        self.by_name.get(name).and_then(|i| self.entries.get(*i))
    }

    /// Where an entry's packed bytes start: past its local header, which carries its own name and
    /// extra field lengths.
    async fn data_start(&self, entry: &ZipEntry) -> Result<u64, ZipError> {
        let local = read_exact(self.source.as_ref(), entry.offset, LOCAL_FIXED).await?;
        if u32_at(&local, 0) != Some(LOCAL_SIG) {
            return Err(ZipError::Corrupt("an entry has no local header"));
        }
        let name_len = u64::from(u16_at(&local, 26).ok_or(ZipError::Corrupt("a local header is cut"))?);
        let extra_len = u64::from(u16_at(&local, 28).ok_or(ZipError::Corrupt("a local header is cut"))?);
        let start = entry
            .offset
            .checked_add(LOCAL_FIXED)
            .and_then(|s| s.checked_add(name_len))
            .and_then(|s| s.checked_add(extra_len))
            .ok_or(ZipError::Corrupt("an offset overflows"))?;
        if start.checked_add(entry.comp_size).is_none_or(|end| end > self.source.len()) {
            return Err(ZipError::Corrupt("an entry reaches past the file"));
        }
        Ok(start)
    }

    /// The entry as a file to read with `read_at`, for a player: a stored entry is a window on the
    /// archive's bytes (any seek is as cheap as in the archive itself), a deflate entry is inflated
    /// front to back on a blocking thread (`seqread`: a seek ahead decodes and discards, a seek
    /// behind its window starts over). Nothing is read here but the local header. The CRC-32 is not
    /// checked (a player reads a part), the size is: a stream that ends early is an error.
    /// Must be called inside the async runtime.
    pub async fn open_entry(&self, entry: &ZipEntry) -> Result<Arc<dyn ReadAt>, ZipError> {
        if entry.method != 0 && entry.method != 8 {
            return Err(ZipError::Unsupported("a compression method"));
        }
        if entry.method == 0 && entry.comp_size != entry.size {
            return Err(ZipError::Corrupt("a stored entry changes size"));
        }
        let start = self.data_start(entry).await?;
        if entry.method == 0 {
            let extent = Extent { source: Arc::clone(&self.source), start, len: entry.size };
            return Ok(Arc::new(Composite::new(vec![extent])?));
        }
        let (source, comp_size, size) = (Arc::clone(&self.source), entry.comp_size, entry.size);
        let make = move |handle: Handle| -> Result<Box<dyn Producer>, ReadError> {
            let packed = Packed { handle, src: Arc::clone(&source), next: start, end: start.saturating_add(comp_size) };
            Ok(Box::new(Inflater { dec: flate2::read::DeflateDecoder::new(packed), left: size }))
        };
        Ok(Arc::new(SeqFile::new(entry.size, Arc::new(make))))
    }

    /// The entry's bytes, unpacked. `limit` bounds the unpacked size.
    pub async fn read(&self, entry: &ZipEntry, limit: u64) -> Result<Vec<u8>, ZipError> {
        if entry.size > limit {
            return Err(ZipError::TooLarge);
        }
        if entry.method != 0 && entry.method != 8 {
            return Err(ZipError::Unsupported("a compression method"));
        }
        if entry.method == 0 && entry.comp_size != entry.size {
            return Err(ZipError::Corrupt("a stored entry changes size"));
        }
        // A deflate stream cannot be smaller than a thousandth of what it holds, give or take: this
        // keeps the read of a lying entry bounded by the limit, not by the file.
        if entry.comp_size > limit.saturating_add(limit / 8).saturating_add(1024) {
            return Err(ZipError::TooLarge);
        }
        let local = read_exact(self.source.as_ref(), entry.offset, LOCAL_FIXED).await?;
        if u32_at(&local, 0) != Some(LOCAL_SIG) {
            return Err(ZipError::Corrupt("an entry has no local header"));
        }
        let name_len = u64::from(u16_at(&local, 26).ok_or(ZipError::Corrupt("a local header is cut"))?);
        let extra_len = u64::from(u16_at(&local, 28).ok_or(ZipError::Corrupt("a local header is cut"))?);
        let start = entry
            .offset
            .checked_add(LOCAL_FIXED)
            .and_then(|s| s.checked_add(name_len))
            .and_then(|s| s.checked_add(extra_len))
            .ok_or(ZipError::Corrupt("an offset overflows"))?;
        let packed = read_exact(self.source.as_ref(), start, entry.comp_size).await?;
        let out = if entry.method == 0 {
            packed
        } else {
            let mut out = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
            // One byte more than declared shows an entry that inflates past its word.
            flate2::read::DeflateDecoder::new(packed.as_slice())
                .take(entry.size.saturating_add(1))
                .read_to_end(&mut out)
                .map_err(|_| ZipError::Corrupt("an entry does not inflate"))?;
            out
        };
        if out.len() as u64 != entry.size {
            return Err(ZipError::Corrupt("an entry is not the size it declares"));
        }
        if crc32(&out) != entry.crc {
            return Err(ZipError::Corrupt("an entry fails its checksum"));
        }
        Ok(out)
    }
}

/// Packed bytes read from an async source on a blocking thread.
struct Packed {
    handle: Handle,
    src: Arc<dyn ReadAt>,
    next: u64,
    end: u64,
}

impl Read for Packed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let want = usize::try_from(self.end.saturating_sub(self.next)).unwrap_or(usize::MAX).min(buf.len());
        if want == 0 {
            return Ok(0);
        }
        let window = buf.get_mut(..want).ok_or_else(|| std::io::Error::other("range"))?;
        let got = self
            .handle
            .block_on(self.src.read_at(self.next, window))
            .map_err(|_| std::io::Error::other("the archive could not be read"))?;
        self.next = self.next.saturating_add(got as u64);
        Ok(got)
    }
}

/// A deflate entry decoded in order, up to the size its directory entry declares.
struct Inflater {
    dec: flate2::read::DeflateDecoder<Packed>,
    left: u64,
}

impl Producer for Inflater {
    fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError> {
        let want = usize::try_from(self.left).map_or(want, |l| l.min(want));
        let mut chunk = vec![0u8; want];
        let mut filled = 0;
        while filled < want {
            let window = chunk.get_mut(filled..).ok_or(ReadError::Corrupt("range"))?;
            let n = self.dec.read(window).map_err(|_| ReadError::Corrupt("a ZIP entry does not inflate"))?;
            if n == 0 {
                break;
            }
            filled = filled.saturating_add(n);
        }
        chunk.truncate(filled);
        self.left = self.left.saturating_sub(filled as u64);
        out.extend_from_slice(&chunk);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub(crate) mod tests {
    use std::io::Write;

    use super::*;
    use crate::vfs::read::MemFile;

    /// A ZIP file written by hand: `(name, data, deflate)`.
    pub(crate) fn build(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, data, deflate) in files {
            let packed = if *deflate {
                let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(data).unwrap();
                z.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let crc = crc32(data);
            let offset = out.len() as u32;
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend([20, 0, 0, 0]);
            out.extend(method.to_le_bytes());
            out.extend([0, 0, 0, 0]);
            out.extend(crc.to_le_bytes());
            out.extend((packed.len() as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend([0, 0]);
            out.extend(name.as_bytes());
            out.extend(&packed);
            dir.extend(0x0201_4b50u32.to_le_bytes());
            dir.extend([20, 0, 20, 0, 0, 0]);
            dir.extend(method.to_le_bytes());
            dir.extend([0, 0, 0, 0]);
            dir.extend(crc.to_le_bytes());
            dir.extend((packed.len() as u32).to_le_bytes());
            dir.extend((data.len() as u32).to_le_bytes());
            dir.extend((name.len() as u16).to_le_bytes());
            dir.extend([0u8; 12]);
            dir.extend(offset.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let dir_off = out.len() as u32;
        out.extend(&dir);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0, 0, 0, 0]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(dir_off.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    async fn open(bytes: Vec<u8>) -> Result<Zip, ZipError> {
        Zip::open(Arc::new(MemFile(bytes))).await
    }

    #[tokio::test]
    async fn stored_and_deflated_entries_are_read_back() {
        let text = "hello ".repeat(500);
        let z = open(build(&[("a.txt", b"stored", false), ("dir/b.txt", text.as_bytes(), true)])).await.unwrap();
        assert_eq!(z.entries.len(), 2);
        assert_eq!(z.read(z.find("a.txt").unwrap(), 100).await.unwrap(), b"stored");
        assert_eq!(z.read(z.find("dir/b.txt").unwrap(), 10_000).await.unwrap(), text.as_bytes());
        assert!(z.find("missing").is_none());
    }

    #[tokio::test]
    async fn a_file_that_is_not_a_zip_is_refused() {
        assert_eq!(
            open(b"just some text, long enough to hold an end record".to_vec()).await.err(),
            Some(ZipError::NotZip)
        );
        assert_eq!(open(vec![1, 2, 3]).await.err(), Some(ZipError::NotZip));
    }

    #[tokio::test]
    async fn the_limit_holds_before_anything_is_read() {
        let big = vec![7u8; 5000];
        let z = open(build(&[("big", &big, true)])).await.unwrap();
        assert_eq!(z.read(z.find("big").unwrap(), 4999).await.err(), Some(ZipError::TooLarge));
        assert!(z.read(z.find("big").unwrap(), 5000).await.is_ok());
    }

    #[tokio::test]
    async fn an_entry_that_lies_about_its_size_or_checksum_is_refused() {
        let mut bytes = build(&[("a", b"0123456789", true)]);
        // The directory's uncompressed size says 4 while the stream inflates to 10.
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 24] = 4;
        let z = open(bytes).await.unwrap();
        assert!(matches!(z.read(z.find("a").unwrap(), 100).await, Err(ZipError::Corrupt(_))));

        let mut bytes = build(&[("a", b"0123456789", false)]);
        let at = bytes.windows(10).position(|w| w == b"0123456789").unwrap();
        bytes[at] = b'X';
        let z = open(bytes).await.unwrap();
        assert_eq!(
            z.read(z.find("a").unwrap(), 100).await.err(),
            Some(ZipError::Corrupt("an entry fails its checksum"))
        );
    }

    #[tokio::test]
    async fn offsets_outside_the_file_are_refused_not_followed() {
        let mut bytes = build(&[("a", b"abc", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 42..dir + 46].copy_from_slice(&0x7fff_0000u32.to_le_bytes());
        let z = open(bytes).await.unwrap();
        assert!(matches!(z.read(z.find("a").unwrap(), 100).await, Err(ZipError::Corrupt(_))));
        // A directory that does not fit in the file.
        let mut bytes = build(&[("a", b"abc", false)]);
        let n = bytes.len();
        bytes[n - 6..n - 2].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        assert!(matches!(open(bytes).await.err(), Some(ZipError::Corrupt(_))));
    }

    #[tokio::test]
    async fn encryption_a_lone_zip64_marker_and_many_parts_are_refused_by_name() {
        let mut bytes = build(&[("a", b"abc", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 8] |= 1;
        assert_eq!(open(bytes).await.err(), Some(ZipError::Unsupported("encryption")));
        let mut bytes = build(&[("a", b"abc", false)]);
        let n = bytes.len();
        bytes[n - 6..n - 2].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert!(
            matches!(open(bytes).await.err(), Some(ZipError::Corrupt("no ZIP64 locator"))),
            "a ZIP64 marker with no ZIP64 record"
        );
        let mut bytes = build(&[("a", b"abc", false)]);
        let n = bytes.len();
        bytes[n - 18] = 1;
        assert_eq!(open(bytes).await.err(), Some(ZipError::Unsupported("an archive in several parts")));
    }

    #[tokio::test]
    async fn a_comment_after_the_end_record_is_found_past() {
        let mut bytes = build(&[("a", b"abc", false)]);
        let n = bytes.len();
        bytes[n - 2] = 5;
        bytes.extend(b"hello");
        let z = open(bytes).await.unwrap();
        assert_eq!(z.read(z.find("a").unwrap(), 10).await.unwrap(), b"abc");
    }

    #[tokio::test]
    async fn garbage_never_panics() {
        let good = build(&[("a", b"abc", true), ("b/c", b"defdefdef", false)]);
        for cut in 0..good.len() {
            let _ = open(good[..cut].to_vec()).await;
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xA5;
            if let Ok(z) = open(bad).await {
                for e in z.entries.clone() {
                    let _ = z.read(&e, 1000).await;
                }
            }
        }
    }

    /// The same archive written the ZIP64 way: every size and offset in the extra field and a ZIP64
    /// end record, as `zip -fz` and every writer of a file past 4 GiB do.
    pub(crate) fn build64(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, data, deflate) in files {
            let packed = if *deflate {
                let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(data).unwrap();
                z.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let crc = crc32(data);
            let offset = out.len() as u64;
            // Local header: sizes in a ZIP64 extra field too.
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend([45, 0, 0, 0]);
            out.extend(method.to_le_bytes());
            out.extend([0, 0, 0, 0]);
            out.extend(crc.to_le_bytes());
            out.extend(u32::MAX.to_le_bytes());
            out.extend(u32::MAX.to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(20u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(ZIP64_EXTRA.to_le_bytes());
            out.extend(16u16.to_le_bytes());
            out.extend((data.len() as u64).to_le_bytes());
            out.extend((packed.len() as u64).to_le_bytes());
            out.extend(&packed);
            dir.extend(0x0201_4b50u32.to_le_bytes());
            dir.extend([45, 0, 45, 0, 0, 0]);
            dir.extend(method.to_le_bytes());
            dir.extend([0, 0, 0, 0]);
            dir.extend(crc.to_le_bytes());
            dir.extend(u32::MAX.to_le_bytes());
            dir.extend(u32::MAX.to_le_bytes());
            dir.extend((name.len() as u16).to_le_bytes());
            dir.extend(28u16.to_le_bytes());
            dir.extend([0u8; 10]);
            dir.extend(u32::MAX.to_le_bytes());
            dir.extend(name.as_bytes());
            dir.extend(ZIP64_EXTRA.to_le_bytes());
            dir.extend(24u16.to_le_bytes());
            dir.extend((data.len() as u64).to_le_bytes());
            dir.extend((packed.len() as u64).to_le_bytes());
            dir.extend(offset.to_le_bytes());
        }
        let dir_off = out.len() as u64;
        out.extend(&dir);
        let record_at = out.len() as u64;
        out.extend(EOCD64_SIG.to_le_bytes());
        out.extend(44u64.to_le_bytes());
        out.extend([45, 0, 45, 0]);
        out.extend([0u8; 8]);
        out.extend((files.len() as u64).to_le_bytes());
        out.extend((files.len() as u64).to_le_bytes());
        out.extend((dir.len() as u64).to_le_bytes());
        out.extend(dir_off.to_le_bytes());
        out.extend(EOCD64_LOCATOR_SIG.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(record_at.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0, 0, 0, 0]);
        out.extend(0xFFFFu16.to_le_bytes());
        out.extend(0xFFFFu16.to_le_bytes());
        out.extend(u32::MAX.to_le_bytes());
        out.extend(u32::MAX.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    fn film(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 + i / 97) as u8).collect()
    }

    async fn read_all(f: &dyn ReadAt) -> Vec<u8> {
        let mut out = vec![0u8; f.len() as usize];
        assert_eq!(f.read_at(0, &mut out).await.unwrap(), out.len());
        out
    }

    #[tokio::test]
    async fn zip64_directories_and_entries_are_read() {
        let data = film(5000);
        let z = open(build64(&[("a.mkv", &data, false), ("b.txt", b"hello hello hello", true)])).await.unwrap();
        assert_eq!(z.entries.len(), 2);
        let a = z.find("a.mkv").unwrap();
        assert_eq!((a.size, a.is_compressed()), (5000, false));
        assert_eq!(z.read(a, 1 << 20).await.unwrap(), data);
        assert_eq!(z.read(z.find("b.txt").unwrap(), 100).await.unwrap(), b"hello hello hello");
        assert_eq!(read_all(z.open_entry(a).await.unwrap().as_ref()).await, data);
    }

    #[tokio::test]
    async fn a_stored_entry_opens_as_a_seekable_window() {
        let (a, b) = (film(3000), film(1234));
        let z = open(build(&[("a.bin", &a, false), ("b.bin", &b, false)])).await.unwrap();
        let f = z.open_entry(z.find("b.bin").unwrap()).await.unwrap();
        assert_eq!(f.len(), 1234);
        let mut buf = [0u8; 100];
        f.read_at(1000, &mut buf).await.unwrap();
        assert_eq!(buf[..], b[1000..1100]);
        assert_eq!(f.read_at(1200, &mut buf).await.unwrap(), 34, "reads end at the entry's end");
        assert_eq!(read_all(z.open_entry(z.find("a.bin").unwrap()).await.unwrap().as_ref()).await, a);
    }

    #[tokio::test]
    async fn a_deflate_entry_opens_as_a_decoder_that_seeks_by_decoding() {
        let data = film(600_000);
        let z = open(build(&[("film.mkv", &data, true)])).await.unwrap();
        let e = z.find("film.mkv").unwrap();
        assert!(e.is_compressed());
        let f = z.open_entry(e).await.unwrap();
        assert_eq!(f.len(), 600_000);
        let mut buf = vec![0u8; 5000];
        // Forward, then a jump ahead, then back inside the window, then back past it.
        for off in [0u64, 250_000, 249_000, 590_000, 10] {
            let n = f.read_at(off, &mut buf).await.unwrap();
            assert_eq!(buf[..n], data[off as usize..off as usize + n], "at {off}");
        }
        assert_eq!(read_all(f.as_ref()).await, data);
    }

    #[tokio::test]
    async fn a_deflate_entry_that_ends_early_is_an_error_not_a_hang() {
        let data = film(50_000);
        let mut bytes = build(&[("a", &data, true)]);
        // Cut the packed bytes short without touching the directory: a lying archive.
        let n = bytes.len();
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        for b in &mut bytes[40..dir.min(n)] {
            *b = 0xFF;
        }
        let z = open(bytes).await.unwrap();
        let f = z.open_entry(z.find("a").unwrap()).await.unwrap();
        let mut buf = vec![0u8; 50_000];
        assert!(f.read_at(0, &mut buf).await.is_err());
    }

    #[tokio::test]
    async fn open_entry_refuses_what_it_cannot_play() {
        let mut bytes = build(&[("a", b"abc", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        // Method 14 (LZMA) in the directory.
        bytes[dir + 10] = 14;
        let z = open(bytes).await.unwrap();
        assert!(matches!(z.open_entry(z.find("a").unwrap()).await.err(), Some(ZipError::Unsupported(_))));
        // A stored entry whose directory sizes disagree.
        let mut bytes = build(&[("a", b"abcdef", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 24] = 9;
        let z = open(bytes).await.unwrap();
        assert!(matches!(z.open_entry(z.find("a").unwrap()).await.err(), Some(ZipError::Corrupt(_))));
        // An offset that points past the file.
        let mut bytes = build(&[("a", b"abc", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 42..dir + 46].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        let z = open(bytes).await.unwrap();
        assert!(z.open_entry(z.find("a").unwrap()).await.is_err());
    }

    #[tokio::test]
    async fn zip64_garbage_never_panics() {
        let good = build64(&[("a", b"abcabc", true), ("b/c", b"defdefdef", false)]);
        for cut in 0..good.len() {
            let _ = open(good[..cut].to_vec()).await;
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xA5;
            if let Ok(z) = open(bad).await {
                for e in z.entries.clone() {
                    let _ = z.read(&e, 1 << 16).await;
                    let _ = z.open_entry(&e).await;
                }
            }
        }
    }
}
