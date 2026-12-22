//! The random-access abstraction every layer implements, with an in-memory source and `Composite`
//! (split files and the pieces of an archive's volumes).

use std::sync::Arc;

use futures_util::future::{BoxFuture, join_all};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The data does not fit the layout it was described with.
    #[error("source data does not match its layout: {0}")]
    Corrupt(&'static str),
}

/// Random-access reads.
///
/// `read_at` fills `buf` from `off` and returns `min(buf.len(), len() - off)`; 0 at or past the
/// end. A read is complete or an error. Data that cannot be had is the implementation's business
/// (the article layer zero-fills and counts it), not a short read.
pub trait ReadAt: Send + Sync {
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>>;

    /// Brings `len` bytes at `off` closer, all at once, for reads that will take them piece by piece.
    /// Resolves once they are there or cannot be had (which the read then finds out); dropping it
    /// gives up what has not begun. Nothing to do for a source that is at hand or has to be decoded in
    /// sequence. Within [`aside`] it ranks with the read-ahead.
    fn warm(&self, _off: u64, _len: u64) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }

    /// The same bytes for a reader that goes its own way through the file, for a source that has a
    /// position to share (a sequential decoder). The others can be read by anyone as they are.
    fn own_reader(&self) -> Option<Arc<dyn ReadAt>> {
        None
    }
}

tokio::task_local! {
    static ASIDE: ();
}

/// Runs `work` as a read beside the film (a seek preview, docs/specs/streaming.md §44): what it
/// reads from Usenet ranks with the read-ahead, never moves the read-ahead away from where the film
/// plays, and an article it cannot have is an error for it alone, not a gap of the film.
pub async fn aside<F: std::future::Future>(work: F) -> F::Output {
    ASIDE.scope((), work).await
}

/// Runs `work` while `warm` ([`ReadAt::warm`]) fetches what it is about to read.
pub async fn while_warming<T>(warm: BoxFuture<'_, ()>, work: impl std::future::Future<Output = T>) -> T {
    tokio::pin!(work);
    tokio::select! {
        biased;
        () = warm => work.await,
        done = &mut work => done,
    }
}

/// Whether this task reads beside the film ([`aside`]).
pub fn is_aside() -> bool {
    ASIDE.try_with(|()| ()).is_ok()
}

/// How many bytes a read at `off` of up to `want` bytes returns from a source of `len` bytes.
pub fn clamp_read(off: u64, want: usize, len: u64) -> usize {
    let left = len.saturating_sub(off);
    usize::try_from(left).map_or(want, |l| l.min(want))
}

/// Bytes in memory.
pub struct MemFile(pub Vec<u8>);

impl ReadAt for MemFile {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = clamp_read(off, buf.len(), self.len());
            if n == 0 {
                return Ok(0);
            }
            let start = usize::try_from(off).map_err(|_| ReadError::Corrupt("offset"))?;
            let end = start.checked_add(n).ok_or(ReadError::Corrupt("offset"))?;
            let src = self.0.get(start..end).ok_or(ReadError::Corrupt("range"))?;
            buf.get_mut(..n).ok_or(ReadError::Corrupt("range"))?.copy_from_slice(src);
            Ok(n)
        })
    }
}

/// A piece of a source: `len` bytes from `start`.
#[derive(Clone)]
pub struct Extent {
    pub source: Arc<dyn ReadAt>,
    pub start: u64,
    pub len: u64,
}

/// Extents read back to back as one file.
pub struct Composite {
    extents: Vec<Extent>,
    /// Offset of each extent in the composite.
    starts: Vec<u64>,
    len: u64,
}

impl Composite {
    /// Fails when an extent reaches past the end of its source or the total overflows.
    pub fn new(extents: Vec<Extent>) -> Result<Self, ReadError> {
        let mut starts = Vec::with_capacity(extents.len());
        let mut total = 0u64;
        for e in &extents {
            let end = e.start.checked_add(e.len).ok_or(ReadError::Corrupt("extent overflows"))?;
            if end > e.source.len() {
                return Err(ReadError::Corrupt("extent reaches past its source"));
            }
            starts.push(total);
            total = total.checked_add(e.len).ok_or(ReadError::Corrupt("composite overflows"))?;
        }
        Ok(Composite { extents, starts, len: total })
    }

    /// One whole source after another (a split file).
    pub fn concat(parts: Vec<Arc<dyn ReadAt>>) -> Result<Self, ReadError> {
        Self::new(parts.into_iter().map(|source| Extent { len: source.len(), start: 0, source }).collect())
    }
}

impl ReadAt for Composite {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let want = clamp_read(off, buf.len(), self.len);
            let mut done = 0usize;
            let mut idx = self.starts.partition_point(|&s| s <= off).saturating_sub(1);
            while done < want {
                let ext = self.extents.get(idx).ok_or(ReadError::Corrupt("extent index"))?;
                let ext_start = *self.starts.get(idx).ok_or(ReadError::Corrupt("extent index"))?;
                let pos = off.checked_add(done as u64).ok_or(ReadError::Corrupt("offset"))?;
                let in_ext = pos.checked_sub(ext_start).ok_or(ReadError::Corrupt("offset"))?;
                let avail = ext.len.saturating_sub(in_ext);
                let left = want.saturating_sub(done);
                let take = usize::try_from(avail).map_or(left, |a| a.min(left));
                if take > 0 {
                    let end = done.checked_add(take).ok_or(ReadError::Corrupt("offset"))?;
                    let dest = buf.get_mut(done..end).ok_or(ReadError::Corrupt("range"))?;
                    let src_off = ext.start.checked_add(in_ext).ok_or(ReadError::Corrupt("offset"))?;
                    if ext.source.read_at(src_off, dest).await? != take {
                        return Err(ReadError::Corrupt("short read"));
                    }
                    done = end;
                }
                idx = idx.saturating_add(1);
            }
            Ok(done)
        })
    }

    fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
        let end = off.saturating_add(len);
        let first = self.starts.partition_point(|&s| s <= off).saturating_sub(1);
        let parts: Vec<_> = self
            .extents
            .iter()
            .zip(&self.starts)
            .skip(first)
            .take_while(|(_, start)| **start < end)
            .filter_map(|(ext, start)| {
                let from = off.saturating_sub(*start);
                let to = end.saturating_sub(*start).min(ext.len);
                let len = to.checked_sub(from).filter(|n| *n > 0)?;
                Some(ext.source.warm(ext.start.saturating_add(from), len))
            })
            .collect();
        Box::pin(async move {
            join_all(parts).await;
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn mem(data: &[u8]) -> Arc<dyn ReadAt> {
        Arc::new(MemFile(data.to_vec()))
    }

    async fn read(f: &dyn ReadAt, off: u64, n: usize) -> Vec<u8> {
        let mut b = vec![0xEE; n];
        let got = f.read_at(off, &mut b).await.unwrap();
        b.truncate(got);
        b
    }

    #[tokio::test]
    async fn memfile_reads_clamp_at_the_end() {
        let f = MemFile((0..10u8).collect());
        assert_eq!(read(&f, 0, 4).await, vec![0, 1, 2, 3]);
        assert_eq!(read(&f, 8, 10).await, vec![8, 9]);
        assert!(read(&f, 10, 4).await.is_empty());
        assert!(read(&f, u64::MAX, 4).await.is_empty());
        assert!(read(&f, 3, 0).await.is_empty());
    }

    #[tokio::test]
    async fn concat_joins_sources_across_boundaries() {
        let all: Vec<u8> = (0..30u8).collect();
        let c = Composite::concat(vec![mem(&all[..7]), mem(&all[7..8]), mem(&all[8..8]), mem(&all[8..30])]).unwrap();
        assert_eq!(c.len(), 30);
        for off in 0..30u64 {
            for n in [1usize, 2, 5, 31] {
                let want = &all[off as usize..(off as usize + n).min(30)];
                assert_eq!(read(&c, off, n).await, want, "off {off} n {n}");
            }
        }
    }

    /// A source that notes what it was asked to bring closer.
    struct Noted(u64, std::sync::Mutex<Vec<(u64, u64)>>);
    impl ReadAt for Noted {
        fn len(&self) -> u64 {
            self.0
        }
        fn read_at<'a>(&'a self, _off: u64, _buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
            Box::pin(std::future::ready(Ok(0)))
        }
        fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
            self.1.lock().unwrap().push((off, len));
            Box::pin(std::future::ready(()))
        }
    }

    #[tokio::test]
    async fn warming_a_composite_reaches_every_source_it_touches_and_no_other() {
        let noted: Vec<Arc<Noted>> = (0..3).map(|_| Arc::new(Noted(100, std::sync::Mutex::default()))).collect();
        let c = Composite::new(
            noted.iter().map(|n| Extent { source: Arc::clone(n) as Arc<dyn ReadAt>, start: 10, len: 50 }).collect(),
        )
        .unwrap();
        c.warm(40, 30).await;
        c.warm(100, 1000).await;
        c.warm(150, 5).await;
        c.warm(3, 0).await;
        let seen: Vec<Vec<(u64, u64)>> = noted.iter().map(|n| n.1.lock().unwrap().clone()).collect();
        assert_eq!(seen, [vec![(50, 10)], vec![(10, 20)], vec![(10, 50)]]);
    }

    #[tokio::test]
    async fn extents_select_slices_of_their_sources() {
        let a: Vec<u8> = (0..20u8).collect();
        let b: Vec<u8> = (100..120u8).collect();
        let c = Composite::new(vec![
            Extent { source: mem(&a), start: 15, len: 5 },
            Extent { source: mem(&b), start: 2, len: 4 },
        ])
        .unwrap();
        assert_eq!(read(&c, 0, 20).await, vec![15, 16, 17, 18, 19, 102, 103, 104, 105]);
    }

    #[test]
    fn bad_extents_are_rejected() {
        let a = mem(&[0; 10]);
        assert!(Composite::new(vec![Extent { source: Arc::clone(&a), start: 5, len: 6 }]).is_err());
        assert!(Composite::new(vec![Extent { source: Arc::clone(&a), start: u64::MAX, len: 2 }]).is_err());
        assert!(Composite::new(vec![Extent { source: a, start: 0, len: 10 }]).is_ok());
    }

    #[tokio::test]
    async fn random_reads_equal_the_reference() {
        let all: Vec<u8> = (0..5000u32).map(|i| (i * 31 % 251) as u8).collect();
        let cuts = [0usize, 100, 101, 1500, 1500, 3999, 5000];
        let parts: Vec<Arc<dyn ReadAt>> = cuts.windows(2).map(|w| mem(&all[w[0]..w[1]])).collect();
        let c = Composite::concat(parts).unwrap();
        let mut s = 5u64;
        for _ in 0..500 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let off = s % 5200;
            let n = (s >> 20) as usize % 700;
            let end = ((off as usize).saturating_add(n)).min(5000);
            let want: &[u8] = if (off as usize) >= 5000 { &[] } else { &all[off as usize..end] };
            assert_eq!(read(&c, off, n).await, want, "off {off} n {n}");
        }
    }
}
