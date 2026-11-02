//! A reader for ZIP files (docs/specs/streaming.md §22.4), made for books: the central directory at
//! the end of the file is read first, so only the entries that are asked for are fetched. The bytes
//! come from Usenet, so every size, count and offset is bounded and checked, an entry is inflated
//! only up to the size it declares (and a limit of the caller), and its CRC-32 must match.
//! Encryption, ZIP64 and archives in several parts are refused.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use super::read::{ReadAt, ReadError};
use crate::usenet::crc32::crc32;

const EOCD_SIG: u32 = 0x0605_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
const EOCD_LEN: u64 = 22;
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
        let count = u16_at(&tail, at.saturating_add(10)).ok_or(ZipError::NotZip)?;
        let dir_size = u32_at(&tail, at.saturating_add(12)).ok_or(ZipError::NotZip)?;
        let dir_off = u32_at(&tail, at.saturating_add(16)).ok_or(ZipError::NotZip)?;
        if this_disk != 0 || dir_disk != 0 {
            return Err(ZipError::Unsupported("an archive in several parts"));
        }
        if count == 0xFFFF || dir_size == 0xFFFF_FFFF || dir_off == 0xFFFF_FFFF {
            return Err(ZipError::Unsupported("ZIP64"));
        }
        if usize::from(count) > MAX_ENTRIES {
            return Err(ZipError::Unsupported("an archive with this many entries"));
        }
        if u64::from(dir_size) > MAX_DIRECTORY {
            return Err(ZipError::Unsupported("a central directory this large"));
        }
        let dir = read_exact(source.as_ref(), u64::from(dir_off), u64::from(dir_size)).await?;
        let mut entries = Vec::with_capacity(usize::from(count));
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
            let name_end = CENTRAL_FIXED.saturating_add(name_len);
            let raw = head.get(CENTRAL_FIXED..name_end).ok_or(ZipError::Corrupt("a name is cut"))?;
            if flags & 1 != 0 {
                return Err(ZipError::Unsupported("encryption"));
            }
            if comp == 0xFFFF_FFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
                return Err(ZipError::Unsupported("ZIP64"));
            }
            let name = if name_len > MAX_NAME || raw.contains(&0) {
                return Err(ZipError::Corrupt("a name is not valid"));
            } else {
                String::from_utf8_lossy(raw).into_owned()
            };
            by_name.entry(name.clone()).or_insert(entries.len());
            entries.push(ZipEntry {
                name,
                method,
                crc,
                comp_size: u64::from(comp),
                size: u64::from(size),
                offset: u64::from(offset),
            });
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
    async fn encryption_zip64_and_many_parts_are_refused_by_name() {
        let mut bytes = build(&[("a", b"abc", false)]);
        let dir = bytes.windows(4).position(|w| w == 0x0201_4b50u32.to_le_bytes()).unwrap();
        bytes[dir + 8] |= 1;
        assert_eq!(open(bytes).await.err(), Some(ZipError::Unsupported("encryption")));
        let mut bytes = build(&[("a", b"abc", false)]);
        let n = bytes.len();
        bytes[n - 6..n - 2].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert_eq!(open(bytes).await.err(), Some(ZipError::Unsupported("ZIP64")));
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
}
