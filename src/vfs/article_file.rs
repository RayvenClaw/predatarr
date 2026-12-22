//! A posted file as a [`ReadAt`]: reads are turned into article fetches through the layout.
//!
//! Articles nobody can deliver are zero-filled and counted in [`Gaps`], so playback glitches
//! instead of stopping. After a read that goes through the file the next `readahead` parts are
//! fetched in the background; prefetches from an earlier window that the new one no longer covers
//! (after a seek) are stopped. A small read that jumps (an archive's or a container's header) says
//! nothing about what is read next and moves no window.

use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::{BoxFuture, join_all};

use super::layout::{FileLayout, Span};
use super::read::{ReadAt, ReadError, clamp_read, is_aside};
use super::recall::Tape;
use crate::usenet::fetch::Fetcher;
use crate::usenet::pool::{Dialer, Priority};

/// What could not be delivered, for the UI and the diagnostics endpoint.
#[derive(Debug, Default)]
pub struct Gaps {
    /// Articles zero-filled because no provider had them.
    pub missing_articles: AtomicU64,
    /// Articles zero-filled because providers could not be asked.
    pub unavailable_articles: AtomicU64,
    /// Zero-filled bytes returned to readers.
    pub bytes: AtomicU64,
}

/// A read of this many bytes is taken for the start of more, wherever it is.
const LARGE_READ: u64 = 64 << 10;
/// Articles [`ReadAt::warm`] asks for at most (a segment is far below; a layout may claim tiny parts).
const MAX_WARM: u32 = 4096;

pub struct ArticleFile<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    layout: FileLayout,
    readahead: u32,
    window: Mutex<Option<RangeInclusive<u32>>>,
    /// The last part the last read touched; 0 before the first.
    last_part: AtomicU32,
    pub gaps: Arc<Gaps>,
    /// What earlier reads of this file returned (docs/specs/nzb-library.md).
    tape: Option<Arc<Tape>>,
}

impl<D: Dialer> ArticleFile<D> {
    /// `readahead` = parts to prefetch beyond a read.
    pub fn new(fetcher: Arc<Fetcher<D>>, layout: FileLayout, readahead: u32) -> Self {
        ArticleFile {
            fetcher,
            layout,
            readahead,
            window: Mutex::new(None),
            last_part: AtomicU32::new(0),
            gaps: Arc::new(Gaps::default()),
            tape: None,
        }
    }

    /// Reads are served from `tape` when it can, and kept on it otherwise.
    pub fn with_tape(mut self, tape: Arc<Tape>) -> Self {
        self.tape = Some(tape);
        self
    }

    pub fn layout(&self) -> &FileLayout {
        &self.layout
    }

    /// A large read that begins in `part`, outside the window and not just before it, is a seek: what
    /// waits to be prefetched for the old place makes room before the read asks for its own articles.
    fn leave_window(&self, part: u32) {
        let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        let near = |w: &RangeInclusive<u32>| (w.start().saturating_sub(1)..=*w.end()).contains(&part);
        if let Some(old) = window.take_if(|w| !near(w)) {
            self.layout.ids_between(*old.start(), *old.end()).for_each(|(_, id)| self.fetcher.cancel(id));
        }
    }

    /// Moves the readahead window to follow a read that ended in `last_part`.
    fn advance_window(&self, last_part: u32) {
        let from = last_part.saturating_add(1);
        let to = last_part.saturating_add(self.readahead);
        let new = from..=to;
        let old = self.window.lock().unwrap_or_else(PoisonError::into_inner).replace(new.clone());
        if let Some(old) = old {
            for (n, id) in self.layout.ids_between(*old.start(), *old.end()) {
                if !new.contains(&n) {
                    self.fetcher.cancel(id);
                }
            }
        }
        for (_, id) in self.layout.ids_between(from, to) {
            self.fetcher.prefetch(id);
        }
    }

    async fn fetch_span(&self, span: &Span<'_>) -> Result<Option<Arc<crate::usenet::fetch::Article>>, ReadError> {
        // A read beside the film (a seek preview) waits behind the film's own reads, and what it
        // cannot have is its own failure: the film has no gap there until it gets there itself.
        if is_aside() {
            let id = span.id.ok_or(ReadError::Corrupt("an article beside the film is not posted"))?;
            let a = self
                .fetcher
                .article(id, Priority::Readahead)
                .await
                .map_err(|_| ReadError::Corrupt("an article beside the film could not be had"))?;
            self.layout.check(span.part, a.begin, a.data.len())?;
            return Ok(Some(a));
        }
        let Some(id) = span.id else {
            self.gaps.missing_articles.fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        };
        match self.fetcher.article(id, Priority::Blocking).await {
            Ok(a) => {
                self.layout.check(span.part, a.begin, a.data.len())?;
                Ok(Some(a))
            }
            Err(crate::usenet::fetch::FetchError::Missing) => {
                self.gaps.missing_articles.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
            Err(crate::usenet::fetch::FetchError::Unavailable) => {
                self.gaps.unavailable_articles.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
        }
    }
}

impl<D: Dialer> ReadAt for ArticleFile<D> {
    fn len(&self) -> u64 {
        self.layout.size()
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = clamp_read(off, buf.len(), self.layout.size());
            if n == 0 {
                return Ok(0);
            }
            if let Some(t) = &self.tape
                && t.read(off, buf.get_mut(..n).ok_or(ReadError::Corrupt("span"))?)
            {
                return Ok(n);
            }
            let spans = self.layout.plan(off, n as u64);
            let large = n as u64 >= LARGE_READ.min(self.layout.part_size());
            if let Some(first) = spans.first().filter(|_| large && !is_aside()) {
                self.leave_window(first.part);
            }
            let mut whole = true;
            // All the articles this read needs, at once.
            let articles = join_all(spans.iter().map(|s| self.fetch_span(s))).await;
            for (span, article) in spans.iter().zip(articles) {
                let len = usize::try_from(span.len).map_err(|_| ReadError::Corrupt("span"))?;
                let end = span.dest.checked_add(len).ok_or(ReadError::Corrupt("span"))?;
                let dest = buf.get_mut(span.dest..end).ok_or(ReadError::Corrupt("span"))?;
                match article? {
                    Some(a) => {
                        let from = usize::try_from(span.part_off).map_err(|_| ReadError::Corrupt("span"))?;
                        let src = a.data.get(from..from.checked_add(len).ok_or(ReadError::Corrupt("span"))?);
                        dest.copy_from_slice(src.ok_or(ReadError::Corrupt("article shorter than its layout"))?);
                    }
                    None => {
                        dest.fill(0);
                        self.gaps.bytes.fetch_add(span.len, Ordering::Relaxed);
                        whole = false;
                    }
                }
            }
            // A read beside the film leaves the read-ahead where the film is, and is no part of a start.
            if is_aside() {
                return Ok(n);
            }
            // Zeros standing in for a lost article are not what the file says.
            if let Some(t) = self.tape.as_ref().filter(|_| whole) {
                t.keep(off, buf.get(..n).unwrap_or_default());
            }
            if let Some((first, last)) = spans.first().zip(spans.last()) {
                let before = self.last_part.swap(last.part, Ordering::Relaxed);
                // On into the next article: whoever reads in small steps goes through the file.
                let onward = before != 0 && last.part == before.saturating_add(1) && first.part >= before;
                if large || onward {
                    self.advance_window(last.part);
                }
            }
            Ok(n)
        })
    }

    fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Some(last) = off.checked_add(len.saturating_sub(1)).filter(|_| len > 0) else { return };
            let Some(from) = self.layout.part_at(off) else { return };
            let to = self.layout.part_at(last).unwrap_or(self.layout.parts()).min(from.saturating_add(MAX_WARM));
            let prio = if is_aside() { Priority::Readahead } else { Priority::Blocking };
            let arriving = self.layout.ids_between(from, to).map(|(_, id)| async move {
                // What cannot be had is found out, and counted, by the read.
                let _ = self.fetcher.article(id, prio).await;
            });
            join_all(arriving).await;
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{Fault, MockDialer, MockServer};
    use crate::usenet::nzb::Segment;
    use crate::usenet::pool::{Pool, PoolConfig};

    const PART: usize = 1000;
    const SIZE: usize = 9500;

    fn file_bytes() -> Vec<u8> {
        (0..SIZE as u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect()
    }

    /// A server holding `file_bytes()` posted as 10 parts, and a layout for it.
    fn setup(skip: &[u32]) -> (Arc<MockServer>, FileLayout, Arc<Fetcher<MockDialer>>) {
        let data = file_bytes();
        let s = MockServer::new();
        let mut segs = Vec::new();
        for n in 1..=10u32 {
            if skip.contains(&n) {
                continue;
            }
            let start = (n as usize - 1) * PART;
            let end = (start + PART).min(SIZE);
            s.add_part(&format!("p{n}@t"), "movie.mkv", SIZE as u64, (n, 10), start as u64, &data[start..end]);
            segs.push(Segment { number: n, bytes: 1, id: format!("p{n}@t") });
        }
        let layout = FileLayout::new(SIZE as u64, PART as u64, &segs).unwrap();
        let slot = ProviderSlot {
            name: "p".into(),
            pool: Pool::new(
                MockDialer::new(&s),
                PoolConfig { open_base: Duration::from_millis(50), ..PoolConfig::new(4) },
            ),
        };
        let fetcher = Fetcher::new(
            vec![slot],
            FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 8 << 20,
            },
        );
        (s, layout, fetcher)
    }

    async fn read(f: &impl ReadAt, off: u64, n: usize) -> Vec<u8> {
        let mut b = vec![0xEE; n];
        let got = f.read_at(off, &mut b).await.unwrap();
        b.truncate(got);
        b
    }

    #[tokio::test]
    async fn a_tape_answers_without_usenet_and_never_keeps_a_gap() {
        let (s, layout, fetcher) = setup(&[3]);
        let tape = Arc::new(Tape::new(1 << 20));
        let f = ArticleFile::new(fetcher, layout, 0).with_tape(Arc::clone(&tape));
        let data = file_bytes();
        assert_eq!(read(&f, 100, 500).await, data[100..600]);
        let bodies = || s.stats.bodies.load(Ordering::SeqCst);
        let seen = bodies();
        assert_eq!(read(&f, 100, 500).await, data[100..600], "the same read again");
        assert_eq!(bodies(), seen, "came off the tape");
        // Part 3 is lost: the reader gets zeros, the tape nothing.
        assert!(read(&f, 2100, 300).await.iter().all(|&b| b == 0));
        let mut b = [0u8; 300];
        assert!(!tape.read(2100, &mut b));
    }

    #[tokio::test]
    async fn random_reads_equal_the_original_file() {
        let (_s, layout, fetcher) = setup(&[]);
        let f = ArticleFile::new(fetcher, layout, 3);
        let data = file_bytes();
        let mut s = 11u64;
        for _ in 0..150 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let off = s % 10_000;
            let n = (s >> 24) as usize % 2500;
            let end = (off as usize + n).min(SIZE);
            let want: &[u8] = if off as usize >= SIZE { &[] } else { &data[off as usize..end] };
            assert_eq!(read(&f, off, n).await, want, "off {off} n {n}");
        }
        assert_eq!(f.gaps.bytes.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_missing_article_is_zero_filled_and_counted() {
        let (_s, layout, fetcher) = setup(&[3]);
        let f = ArticleFile::new(fetcher, layout, 0);
        let data = file_bytes();
        let got = read(&f, 1500, 2000).await;
        assert_eq!(&got[..500], &data[1500..2000]);
        assert!(got[500..1500].iter().all(|&b| b == 0), "part 3 is a gap");
        assert_eq!(&got[1500..], &data[3000..3500]);
        assert_eq!(f.gaps.bytes.load(Ordering::Relaxed), 1000);
        assert_eq!(f.gaps.missing_articles.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn an_article_that_every_provider_lacks_is_a_gap_too() {
        let (s, layout, fetcher) = setup(&[]);
        s.fault("p2@t", Fault::Missing);
        let f = ArticleFile::new(fetcher, layout, 0);
        let got = read(&f, 900, 300).await;
        assert!(got[100..].iter().all(|&b| b == 0));
        assert_eq!(f.gaps.missing_articles.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn an_article_that_does_not_fit_the_layout_is_an_error() {
        let (s, layout, fetcher) = setup(&[]);
        // Part 2 is posted with the wrong offset.
        s.add_part("p2@t", "movie.mkv", SIZE as u64, (2, 10), 5, &[1u8; PART]);
        let f = ArticleFile::new(fetcher, layout, 0);
        let mut b = vec![0u8; 100];
        assert!(f.read_at(1000, &mut b).await.is_err());
    }

    #[tokio::test]
    async fn reading_prefetches_the_next_parts() {
        let (s, layout, fetcher) = setup(&[]);
        let f = ArticleFile::new(Arc::clone(&fetcher), layout, 3);
        read(&f, 0, PART).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        for n in 2..=4 {
            assert!(fetcher.cached(&format!("p{n}@t")).is_some(), "part {n} is ahead of the playhead");
        }
        assert!(fetcher.cached("p5@t").is_none());
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_seek_stops_queued_prefetches_the_new_window_does_not_cover() {
        let (s, layout, fetcher) = setup(&[]);
        // Three connections prefetch at most: parts 2 to 4 are on the wire, 5 to 7 wait their turn.
        *s.body_delay.lock().unwrap() = Duration::from_millis(200);
        let f = ArticleFile::new(Arc::clone(&fetcher), layout, 6);
        read(&f, 0, PART).await;
        tokio::time::sleep(Duration::from_millis(130)).await;
        assert_eq!(fetcher.snapshot().in_flight, 6);
        read(&f, 8500, PART).await; // seek to the last parts: nothing lies ahead of them
        tokio::time::sleep(Duration::from_millis(300)).await;
        for n in 2..=4 {
            assert!(fetcher.cached(&format!("p{n}@t")).is_some(), "part {n} was arriving and is kept");
        }
        for n in 5..=7 {
            assert!(fetcher.cached(&format!("p{n}@t")).is_none(), "part {n} is no longer wanted");
        }
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), 6);
    }

    #[tokio::test]
    async fn a_header_read_starts_no_read_ahead_and_small_steps_through_the_file_do() {
        let (s, _, fetcher) = setup(&[]);
        let big = (1u64 << 20) as usize;
        let segs: Vec<Segment> = (1..=4).map(|n| Segment { number: n, bytes: 1, id: format!("b{n}@t") }).collect();
        for n in 0..4u32 {
            let data = vec![n as u8; big];
            s.add_part(&format!("b{}@t", n + 1), "v.rar", 4 << 20, (n + 1, 4), u64::from(n) << 20, &data);
        }
        let layout = FileLayout::new(4 << 20, 1 << 20, &segs).unwrap();
        let f = ArticleFile::new(Arc::clone(&fetcher), layout, 1);
        let bodies = || s.stats.bodies.load(Ordering::SeqCst);
        let settle = || tokio::time::sleep(Duration::from_millis(60));
        read(&f, 0, 8).await;
        read(&f, 8, 200).await;
        read(&f, (4 << 20) - 20, 20).await;
        settle().await;
        assert_eq!(bodies(), 2, "the first and the last article, as an archive's headers need");
        // Steps of 32 KiB: the second article is entered, so the third is fetched ahead.
        for step in 30..34u64 {
            read(&f, step * (32 << 10), 32 << 10).await;
        }
        settle().await;
        assert_eq!(bodies(), 4, "part 2 was read, part 3 came by itself");
    }

    #[tokio::test]
    async fn warming_fetches_a_range_at_once_and_giving_up_stops_what_waits() {
        let (s, layout, fetcher) = setup(&[4]);
        let f = ArticleFile::new(Arc::clone(&fetcher), layout, 0);
        f.warm(1500, 3000).await;
        for (n, held) in [(1, false), (2, true), (3, true), (5, true), (6, false)] {
            assert_eq!(fetcher.cached(&format!("p{n}@t")).is_some(), held, "part {n}");
        }
        assert_eq!(f.gaps.missing_articles.load(Ordering::Relaxed), 0, "a gap is the read's to count");
        f.warm(0, 0).await;
        f.warm(u64::MAX, 5).await;
        f.warm(9400, u64::MAX / 2).await;
        *s.body_delay.lock().unwrap() = Duration::from_millis(80);
        let before = s.stats.bodies.load(Ordering::SeqCst);
        // Three connections beside the one kept for reads: parts 6 to 9 want one more.
        let ahead = crate::vfs::read::aside(f.warm(5000, 4000));
        assert!(tokio::time::timeout(Duration::from_millis(30), ahead).await.is_err());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), before + 3);
    }

    /// A seek preview (docs/specs/streaming.md §44) reads somewhere else while the film plays.
    #[tokio::test]
    async fn a_read_beside_the_film_leaves_the_read_ahead_and_the_gaps_alone() {
        use crate::vfs::read::aside;
        let (s, layout, fetcher) = setup(&[]);
        // Part 3 stalls: the film's prefetch of it stays in flight for as long as nobody stops it.
        s.fault("p3@t", Fault::Stall);
        let f = ArticleFile::new(Arc::clone(&fetcher), layout, 2);
        let data = file_bytes();
        read(&f, 0, PART).await; // the film: window parts 2..=3
        tokio::time::sleep(Duration::from_millis(50)).await;
        let bodies = s.stats.bodies.load(Ordering::SeqCst);
        assert_eq!(aside(read(&f, 8200, 500)).await, data[8200..8700], "the preview reads part 9");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(s.stats.bodies.load(Ordering::SeqCst), bodies + 1, "and nothing ahead of it");
        assert!(fetcher.cached("p10@t").is_none() && fetcher.cached("p11@t").is_none());
        // The window did not move: the next read of the film stops nothing it had started.
        s.clear_fault("p3@t");
        assert_eq!(read(&f, 600, 100).await, data[600..700]);
        // What a preview cannot have fails the preview and is no gap of the film.
        s.fault("p6@t", Fault::Missing);
        let mut b = vec![0u8; 100];
        assert!(aside(f.read_at(5100, &mut b)).await.is_err());
        assert_eq!(f.gaps.missing_articles.load(Ordering::Relaxed), 0);
        assert_eq!(f.gaps.bytes.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn empty_and_out_of_range_reads_return_zero() {
        let (_s, layout, fetcher) = setup(&[]);
        let f = ArticleFile::new(fetcher, layout, 0);
        assert!(read(&f, 0, 0).await.is_empty());
        assert!(read(&f, SIZE as u64, 10).await.is_empty());
        assert!(read(&f, u64::MAX, 10).await.is_empty());
        assert_eq!(f.len(), SIZE as u64);
    }
}
