//! What the start of a release learned, so the next one need not ask Usenet again
//! (docs/specs/nzb-library.md): a [`Tape`] of the byte ranges each layer read, and the facts about each
//! posted file. Parsers run as usual over the same bytes, so a read the tape does not hold just goes
//! to Usenet. No read of the film itself lands here: tapes are sealed before playback starts.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;

use super::read::{ReadAt, ReadError, clamp_read};

/// Bytes a posted file's tape keeps: its headers, not its contents.
pub const FILE_LIMIT: usize = 2 << 20;
/// Bytes the media file's tape keeps: a film's index.
pub const MEDIA_LIMIT: usize = 32 << 20;
/// The largest encoded record. A start that needs more is not remembered.
pub const MAX_ENCODED: usize = 32 << 20;
/// First byte of an encoded record: another one is ignored and written anew.
const VERSION: u8 = 1;

#[derive(Default)]
struct Ranges {
    /// Bytes by offset. Ranges neither overlap nor touch.
    map: BTreeMap<u64, Vec<u8>>,
    bytes: usize,
    sealed: bool,
}

/// Byte ranges of one source, as they were read.
pub struct Tape {
    ranges: Mutex<Ranges>,
    limit: usize,
    /// Something was kept since [`Tape::take_changed`].
    changed: AtomicBool,
}

impl Tape {
    pub fn new(limit: usize) -> Self {
        Tape { ranges: Mutex::new(Ranges::default()), limit, changed: AtomicBool::new(false) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Ranges> {
        self.ranges.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fills all of `buf` from `off`, or returns false and leaves it alone.
    pub fn read(&self, off: u64, buf: &mut [u8]) -> bool {
        let ranges = self.lock();
        let Some((start, data)) = ranges.map.range(..=off).next_back() else { return false };
        let from = usize::try_from(off.saturating_sub(*start)).unwrap_or(usize::MAX);
        match from.checked_add(buf.len()).and_then(|end| data.get(from..end)) {
            Some(src) => {
                buf.copy_from_slice(src);
                true
            }
            None => false,
        }
    }

    /// Up to `max` bytes from the start of the source.
    pub fn head(&self, max: usize) -> Vec<u8> {
        self.lock().map.get(&0).map_or_else(Vec::new, |d| d.iter().take(max).copied().collect())
    }

    /// Keeps `data`, read at `off`. Past the limit, or once sealed, it is dropped.
    pub fn keep(&self, off: u64, data: &[u8]) {
        let Some(end) = off.checked_add(data.len() as u64).filter(|_| !data.is_empty()) else { return };
        let mut r = self.lock();
        if r.sealed {
            return;
        }
        // Everything this touches becomes one range, so a later read across the seam still hits.
        let mut touching: Vec<u64> = r
            .map
            .range(..=end)
            .rev()
            .take_while(|(k, v)| k.saturating_add(v.len() as u64) >= off)
            .map(|(k, _)| *k)
            .collect();
        touching.reverse();
        let held: usize = touching.iter().filter_map(|k| r.map.get(k)).map(Vec::len).sum();
        let start = touching.first().map_or(off, |k| off.min(*k));
        let last_end = touching.last().and_then(|k| r.map.get(k).map(|v| k.saturating_add(v.len() as u64)));
        let stop = last_end.map_or(end, |e| e.max(end));
        let Ok(len) = usize::try_from(stop.saturating_sub(start)) else { return };
        let growth = len.saturating_sub(held);
        if growth == 0 || r.bytes.saturating_add(growth) > self.limit {
            return;
        }
        // The first range grows in place: a parser reading forward in small steps stays linear.
        let mut merged = match touching.first() {
            Some(k) if *k == start => r.map.remove(k).unwrap_or_default(),
            _ => Vec::new(),
        };
        merged.resize(len, 0);
        let mut put = |at: u64, piece: &[u8]| {
            let from = usize::try_from(at.saturating_sub(start)).unwrap_or(usize::MAX);
            if let Some(dest) = from.checked_add(piece.len()).and_then(|e| merged.get_mut(from..e)) {
                dest.copy_from_slice(piece);
            }
        };
        for k in &touching {
            if let Some(v) = r.map.remove(k) {
                put(*k, &v);
            }
        }
        put(off, data);
        r.bytes = r.bytes.saturating_add(growth);
        r.map.insert(start, merged);
        drop(r);
        self.changed.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn keep_is_sealed(&self) -> bool {
        self.lock().sealed
    }

    /// Nothing more is kept: what reads from now on is the film.
    pub fn seal(&self) {
        self.lock().sealed = true;
    }

    fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }

    fn encode(&self, out: &mut Vec<u8>) {
        let r = self.lock();
        put_u32(out, r.map.len());
        for (off, data) in &r.map {
            out.extend_from_slice(&off.to_le_bytes());
            put_u32(out, data.len());
            out.extend_from_slice(data);
        }
    }

    fn decode(c: &mut Cursor<'_>, limit: usize) -> Option<Self> {
        let tape = Tape::new(limit);
        let mut r = Ranges::default();
        let mut next = 0u64;
        for _ in 0..c.u32()? {
            let off = c.u64()?;
            let len = c.u32()? as usize;
            let data = c.take(len)?;
            if len == 0 || off < next {
                return None;
            }
            next = off.checked_add(len as u64)?.checked_add(1)?;
            r.bytes = r.bytes.saturating_add(len);
            r.map.insert(off, data.to_vec());
        }
        if r.bytes > limit {
            return None;
        }
        *tape.lock() = r;
        Some(tape)
    }
}

/// A source whose reads are served from, and kept on, a tape.
pub struct Taped {
    inner: Arc<dyn ReadAt>,
    tape: Arc<Tape>,
}

impl Taped {
    pub fn new(inner: Arc<dyn ReadAt>, tape: Arc<Tape>) -> Self {
        Taped { inner, tape }
    }
}

impl ReadAt for Taped {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = clamp_read(off, buf.len(), self.len());
            if let Some(hit) = buf.get_mut(..n).filter(|b| !b.is_empty())
                && self.tape.read(off, hit)
            {
                return Ok(n);
            }
            let got = self.inner.read_at(off, buf).await?;
            self.tape.keep(off, buf.get(..got).unwrap_or_default());
            Ok(got)
        })
    }

    fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
        // What begins on the tape was read before in the same steps, so the reads end there too.
        if self.tape.read(off, &mut [0u8]) {
            return Box::pin(std::future::ready(()));
        }
        self.inner.warm(off, len)
    }
}

/// A posted file as its first articles described it.
#[derive(Clone)]
pub struct KnownFile {
    pub size: u64,
    pub part_size: u64,
    /// The name in the yEnc header.
    pub yenc_name: String,
    pub tape: Arc<Tape>,
}

/// Everything remembered about a release. The files are numbered by their place in the NZB, which the
/// record belongs to: its seal is bound to the NZB's digest.
pub struct Recall {
    files: Mutex<BTreeMap<u32, KnownFile>>,
    /// The media file, as the container reader saw it.
    pub media: Arc<Tape>,
    mbps: AtomicU64,
    /// Came from the database, so this start is a known one.
    remembered: bool,
    changed: AtomicBool,
}

impl Default for Recall {
    fn default() -> Self {
        Recall {
            files: Mutex::new(BTreeMap::new()),
            media: Arc::new(Tape::new(MEDIA_LIMIT)),
            mbps: AtomicU64::new(0),
            remembered: false,
            changed: AtomicBool::new(false),
        }
    }
}

impl Recall {
    pub fn is_remembered(&self) -> bool {
        self.remembered
    }

    pub fn file(&self, index: usize) -> Option<KnownFile> {
        let index = u32::try_from(index).ok()?;
        self.files.lock().unwrap_or_else(PoisonError::into_inner).get(&index).cloned()
    }

    pub fn add_file(&self, index: usize, file: KnownFile) {
        let Ok(index) = u32::try_from(index) else { return };
        self.files.lock().unwrap_or_else(PoisonError::into_inner).insert(index, file);
        self.changed.store(true, Ordering::Relaxed);
    }

    /// The posted files' tapes stop keeping: assembling is over.
    pub fn seal_files(&self) {
        self.files.lock().unwrap_or_else(PoisonError::into_inner).values().for_each(|f| f.tape.seal());
    }

    pub fn mbps(&self) -> f64 {
        f64::from_bits(self.mbps.load(Ordering::Relaxed))
    }

    pub fn set_mbps(&self, mbps: f64) {
        self.mbps.store(mbps.to_bits(), Ordering::Relaxed);
        self.changed.store(true, Ordering::Relaxed);
    }

    /// Whether anything is new since the last call, so the stored record is behind.
    pub fn take_changed(&self) -> bool {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        // Every tape is asked: `any` would leave the later ones flagged for the next call.
        let tapes = files.values().fold(false, |any, f| f.tape.take_changed() | any);
        drop(files);
        self.changed.swap(false, Ordering::Relaxed) | self.media.take_changed() | tapes
    }

    /// The record for the database; `None` if it is larger than [`MAX_ENCODED`].
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&self.mbps().to_bits().to_le_bytes());
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        put_u32(&mut out, files.len());
        for (index, f) in files.iter() {
            out.extend_from_slice(&index.to_le_bytes());
            out.extend_from_slice(&f.size.to_le_bytes());
            out.extend_from_slice(&f.part_size.to_le_bytes());
            put_str(&mut out, &f.yenc_name);
            f.tape.encode(&mut out);
        }
        drop(files);
        self.media.encode(&mut out);
        (out.len() <= MAX_ENCODED).then_some(out)
    }

    /// A record [`Self::encode`] wrote; `None` for another version or anything malformed.
    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() > MAX_ENCODED {
            return None;
        }
        let mut c = Cursor(data);
        if c.take(1)? != [VERSION] {
            return None;
        }
        let mbps = f64::from_bits(c.u64()?);
        let mut files = BTreeMap::new();
        for _ in 0..c.u32()? {
            let index = c.u32()?;
            let (size, part_size) = (c.u64()?, c.u64()?);
            let yenc_name = c.string()?;
            let tape = Arc::new(Tape::decode(&mut c, FILE_LIMIT)?);
            files.insert(index, KnownFile { size, part_size, yenc_name, tape });
        }
        let media = Arc::new(Tape::decode(&mut c, MEDIA_LIMIT)?);
        if !c.0.is_empty() {
            return None;
        }
        Some(Recall {
            files: Mutex::new(files),
            media,
            mbps: AtomicU64::new((if mbps.is_finite() && mbps > 0.0 { mbps } else { 0.0 }).to_bits()),
            remembered: true,
            changed: AtomicBool::new(false),
        })
    }
}

fn put_u32(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use crate::vfs::read::MemFile;

    fn read(t: &Tape, off: u64, n: usize) -> Option<Vec<u8>> {
        let mut b = vec![0xEE; n];
        t.read(off, &mut b).then_some(b)
    }

    #[test]
    fn a_read_hits_only_when_the_tape_holds_all_of_it() {
        let t = Tape::new(100);
        t.keep(10, b"abcd");
        assert_eq!(read(&t, 11, 2).unwrap(), b"bc");
        assert_eq!(read(&t, 10, 4).unwrap(), b"abcd");
        assert!(read(&t, 9, 2).is_none());
        assert!(read(&t, 12, 3).is_none());
        assert!(read(&t, 50, 1).is_none());
    }

    #[test]
    fn ranges_that_touch_or_overlap_become_one() {
        let t = Tape::new(100);
        t.keep(10, b"cd");
        t.keep(14, b"gh");
        t.keep(12, b"ef");
        assert_eq!(read(&t, 10, 6).unwrap(), b"cdefgh");
        t.keep(8, b"abcdefghij");
        assert_eq!(read(&t, 8, 10).unwrap(), b"abcdefghij");
        assert_eq!(t.lock().map.len(), 1);
        assert_eq!(t.lock().bytes, 10);
        t.keep(9, b"bc");
        assert_eq!(t.lock().bytes, 10, "nothing new");
        t.keep(30, b"zz");
        assert_eq!(t.lock().map.len(), 2);
    }

    #[test]
    fn random_keeps_read_back_like_the_source() {
        let source: Vec<u8> = (0..4000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        let t = Tape::new(1 << 20);
        let mut covered = vec![false; source.len()];
        let mut s = 7u64;
        for _ in 0..400 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let off = (s % 3900) as usize;
            let n = ((s >> 20) % 90 + 1) as usize;
            t.keep(off as u64, &source[off..off + n]);
            covered[off..off + n].iter_mut().for_each(|c| *c = true);
        }
        let r = t.lock();
        assert_eq!(r.bytes, covered.iter().filter(|c| **c).count());
        for (k, v) in &r.map {
            assert_eq!(v.as_slice(), &source[*k as usize..*k as usize + v.len()]);
        }
        let ends: Vec<u64> = r.map.iter().map(|(k, v)| k + v.len() as u64).collect();
        assert!(r.map.keys().skip(1).zip(&ends).all(|(next, end)| next > end), "no two ranges touch");
    }

    #[test]
    fn a_tape_stops_at_its_limit_and_once_sealed() {
        let t = Tape::new(4);
        t.keep(0, b"abc");
        t.keep(10, b"de");
        assert!(read(&t, 10, 2).is_none(), "past the limit");
        t.keep(10, b"d");
        t.seal();
        t.keep(20, b"e");
        assert!(read(&t, 20, 1).is_none());
        assert_eq!(read(&t, 10, 1).unwrap(), b"d", "what it holds still reads");
    }

    #[tokio::test]
    async fn a_taped_source_goes_to_its_source_once() {
        let tape = Arc::new(Tape::new(100));
        let source: Arc<dyn ReadAt> = Arc::new(MemFile(b"0123456789".to_vec()));
        let f = Taped::new(source, Arc::clone(&tape));
        let mut b = [0u8; 4];
        assert_eq!(f.read_at(8, &mut b).await.unwrap(), 2);
        assert_eq!(&b[..2], b"89");
        assert_eq!(read(&tape, 8, 2).unwrap(), b"89", "only what was there is kept");
        // The same read over a source that has changed its mind comes from the tape.
        let gone: Arc<dyn ReadAt> = Arc::new(MemFile(vec![0; 10]));
        let f = Taped::new(gone, tape);
        assert_eq!(f.read_at(8, &mut b).await.unwrap(), 2);
        assert_eq!(&b[..2], b"89");
        assert_eq!(f.read_at(10, &mut b).await.unwrap(), 0);
    }

    fn sample() -> Recall {
        let r = Recall::default();
        let tape = Arc::new(Tape::new(FILE_LIMIT));
        tape.keep(0, b"Rar!");
        tape.keep(900, b"tail");
        r.add_file(3, KnownFile { size: 9000, part_size: 700, yenc_name: "f.rar".into(), tape });
        r.media.keep(5, b"moov");
        r.set_mbps(6.5);
        r
    }

    #[test]
    fn a_record_comes_back_as_it_went_in() {
        let data = sample().encode().unwrap();
        let back = Recall::decode(&data).unwrap();
        assert!(back.is_remembered() && !sample().is_remembered());
        let f = back.file(3).unwrap();
        assert_eq!((f.size, f.part_size, f.yenc_name.as_str()), (9000, 700, "f.rar"));
        assert_eq!(f.tape.head(2), b"Ra");
        assert_eq!(read(&f.tape, 900, 4).unwrap(), b"tail");
        assert!(back.file(0).is_none());
        assert_eq!(read(&back.media, 5, 4).unwrap(), b"moov");
        assert_eq!(back.mbps(), 6.5);
        assert!(!back.take_changed(), "nothing new to store");
        assert_eq!(back.encode().unwrap(), data, "stable");
    }

    #[test]
    fn something_new_makes_a_record_stale_once() {
        let r = Recall::decode(&sample().encode().unwrap()).unwrap();
        r.media.keep(100, b"x");
        assert!(r.take_changed());
        assert!(!r.take_changed());
        r.file(3).unwrap().tape.keep(2000, b"y");
        assert!(r.take_changed());
    }

    #[test]
    fn anything_malformed_is_refused_not_trusted() {
        let data = sample().encode().unwrap();
        // Cut anywhere, it does not decode, and nothing panics.
        for n in 0..data.len() {
            assert!(Recall::decode(&data[..n]).is_none(), "cut at {n}");
        }
        let mut longer = data.clone();
        longer.push(0);
        assert!(Recall::decode(&longer).is_none());
        let mut other = data.clone();
        other[0] = VERSION + 1;
        assert!(Recall::decode(&other).is_none(), "another version is written anew");
        // Any flipped byte: decoded or refused, never a panic.
        for i in 0..data.len() {
            let mut d = data.clone();
            d[i] ^= 0xFF;
            drop(Recall::decode(&d));
        }
        // A claimed count far past the data stops at the data.
        let mut huge = vec![VERSION];
        huge.extend_from_slice(&[0; 8]);
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Recall::decode(&huge).is_none());
    }

    #[test]
    fn overlapping_or_oversized_ranges_in_a_record_are_refused() {
        let mut one = Vec::new();
        put_u32(&mut one, 2);
        for off in [10u64, 12] {
            one.extend_from_slice(&off.to_le_bytes());
            put_u32(&mut one, 4);
            one.extend_from_slice(b"abcd");
        }
        assert!(Tape::decode(&mut Cursor(&one), 100).is_none());
        let mut big = Vec::new();
        put_u32(&mut big, 1);
        big.extend_from_slice(&0u64.to_le_bytes());
        put_u32(&mut big, 10);
        big.extend_from_slice(&[1; 10]);
        assert!(Tape::decode(&mut Cursor(&big), 9).is_none());
        assert!(Tape::decode(&mut Cursor(&big), 10).is_some());
    }

    #[test]
    fn a_record_past_the_limit_is_not_written() {
        let r = Recall::default();
        for i in 0..40u64 {
            let t = Arc::new(Tape::new(FILE_LIMIT));
            t.keep(0, &vec![1; FILE_LIMIT]);
            r.add_file(i as usize, KnownFile { size: 1, part_size: 1, yenc_name: String::new(), tape: t });
        }
        assert!(r.encode().is_none());
    }
}
