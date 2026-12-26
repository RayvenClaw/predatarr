//! Random access over a stream that can only be decoded front to back (docs/specs/streaming.md
//! §15.5): the decoder runs on a blocking thread, a window of the latest output serves nearby
//! re-reads, a forward seek decodes and discards, and a seek behind the window restarts the decoder.
//! A decoder that failed is never read from again: what lies past the damage is an error every time.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use tokio::runtime::Handle;

use super::read::{ReadAt, ReadError, clamp_read};

/// Output kept behind the read position, for the small backward jumps of a demuxer.
const WINDOW: usize = 8 << 20;
/// Decoded per step while skipping or filling.
const STEP: usize = 1 << 20;

/// A decoder that yields its output from the start, in order.
pub trait Producer: Send {
    /// Appends up to `want` bytes; fewer only at the end of the stream.
    fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError>;
}

/// Starts a decoder from the beginning; given the runtime handle it may block on.
pub type Factory = Arc<dyn Fn(Handle) -> Result<Box<dyn Producer>, ReadError> + Send + Sync>;

struct State {
    producer: Option<Box<dyn Producer>>,
    /// Output position of the producer (bytes handed out so far).
    pos: u64,
    /// The last `WINDOW` bytes ending at `pos`.
    window: Vec<u8>,
    /// How far the decoder came before it failed, and why. It would fail there again.
    broken: Option<(u64, ReadError)>,
}

struct Inner {
    make: Factory,
    window: usize,
    state: Mutex<State>,
}

/// A decoded file of `len` bytes.
pub struct SeqFile {
    len: u64,
    inner: Arc<Inner>,
}

impl SeqFile {
    pub fn new(len: u64, make: Factory) -> Self {
        Self::with_window(len, make, WINDOW)
    }

    /// Like [`SeqFile::new`] with a window of `window` bytes.
    pub fn with_window(len: u64, make: Factory, window: usize) -> Self {
        SeqFile {
            len,
            inner: Arc::new(Inner {
                make,
                window,
                state: Mutex::new(State { producer: None, pos: 0, window: Vec::new(), broken: None }),
            }),
        }
    }
}

impl Inner {
    fn read(&self, handle: Handle, off: u64, n: usize, cancelled: &AtomicBool) -> Result<Vec<u8>, ReadError> {
        let mut st = self.state.lock().map_err(|_| ReadError::Corrupt("decoder state"))?;
        let end = off.checked_add(n as u64).ok_or(ReadError::Corrupt("offset"))?;
        if let Some((at, why)) = st.broken
            && end > at
        {
            return Err(why);
        }
        let window_start = st.pos.saturating_sub(st.window.len() as u64);
        // Without a decoder (none yet, or it failed) the window still serves what it holds.
        if off < window_start || (st.producer.is_none() && end > st.pos) {
            st.producer = Some((self.make)(handle)?);
            st.pos = 0;
            st.window.clear();
        }
        let mut out = Vec::with_capacity(n);
        // the part already behind the position comes from the window
        if off < st.pos {
            let from = usize::try_from(off.saturating_sub(st.pos.saturating_sub(st.window.len() as u64)))
                .map_err(|_| ReadError::Corrupt("offset"))?;
            let to = usize::try_from(end.min(st.pos).saturating_sub(st.pos.saturating_sub(st.window.len() as u64)))
                .map_err(|_| ReadError::Corrupt("offset"))?;
            out.extend_from_slice(st.window.get(from..to).ok_or(ReadError::Corrupt("window"))?);
        }
        while st.pos < end {
            if cancelled.load(Ordering::Relaxed) {
                return Err(ReadError::Corrupt("the read was abandoned"));
            }
            let want = usize::try_from(end.saturating_sub(st.pos)).unwrap_or(usize::MAX).min(STEP);
            let mut chunk = Vec::with_capacity(want);
            let State { producer, .. } = &mut *st;
            let made = match producer.as_mut().ok_or(ReadError::Corrupt("decoder"))?.produce(want, &mut chunk) {
                Ok(()) if chunk.is_empty() => Err(ReadError::Corrupt("the decoded data ends early")),
                made => made,
            };
            if let Err(why) = made {
                // It stands somewhere inside this chunk, or in no valid state at all: going on with
                // it would serve bytes of another place.
                st.producer = None;
                st.broken = Some((st.pos.saturating_add(chunk.len() as u64), why));
                return Err(why);
            }
            let chunk_start = st.pos;
            st.pos = st.pos.saturating_add(chunk.len() as u64);
            if st.pos > off {
                let skip = usize::try_from(off.saturating_sub(chunk_start)).unwrap_or(0);
                let take = usize::try_from(end.min(st.pos).saturating_sub(chunk_start.max(off))).unwrap_or(0);
                out.extend_from_slice(chunk.get(skip..skip.saturating_add(take)).ok_or(ReadError::Corrupt("chunk"))?);
            }
            st.window.extend_from_slice(&chunk);
            if st.window.len() > self.window {
                let cut = st.window.len().saturating_sub(self.window);
                st.window.drain(..cut);
            }
        }
        Ok(out)
    }
}

/// Sets the flag when dropped: the read it belongs to ended or was cancelled.
struct Abandon(Arc<AtomicBool>);

impl Drop for Abandon {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl ReadAt for SeqFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = clamp_read(off, buf.len(), self.len);
            if n == 0 {
                return Ok(0);
            }
            let inner = Arc::clone(&self.inner);
            // Dropping this future (the client left) stops the decode at its next step.
            let flag = Arc::new(AtomicBool::new(false));
            let _abandon = Abandon(Arc::clone(&flag));
            let handle = Handle::current();
            let data = crate::panics::blocking(move || inner.read(handle, off, n, &flag))
                .await
                .ok_or(ReadError::Corrupt("decoder task"))??;
            if data.len() != n {
                return Err(ReadError::Corrupt("short decode"));
            }
            buf.get_mut(..n).ok_or(ReadError::Corrupt("range"))?.copy_from_slice(&data);
            Ok(n)
        })
    }

    fn own_reader(&self) -> Option<Arc<dyn ReadAt>> {
        Some(Arc::new(SeqFile::with_window(self.len, Arc::clone(&self.inner.make), self.inner.window)))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Yields `(i * 7 + i / 251) as u8` and counts how often it was started.
    struct Counter {
        at: usize,
        total: usize,
    }

    impl Producer for Counter {
        fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError> {
            let n = want.min(self.total - self.at).min(1000);
            out.extend((self.at..self.at + n).map(byte));
            self.at += n;
            Ok(())
        }
    }

    fn byte(i: usize) -> u8 {
        (i * 7 + i / 251) as u8
    }

    #[tokio::test]
    async fn an_own_reader_does_not_restart_the_other_one() {
        let starts = Arc::new(AtomicUsize::new(0));
        let total = 200_000;
        let player: Arc<dyn ReadAt> = Arc::new(file(total, 1000, &starts));
        let download = player.own_reader().unwrap();
        let mut buf = [0u8; 100];
        for round in 0..20 {
            player.read_at(100_000 + round * 100, &mut buf).await.unwrap();
            download.read_at(round * 100, &mut buf).await.unwrap();
            assert_eq!(buf[7], byte(round as usize * 100 + 7));
        }
        assert_eq!(starts.load(Ordering::SeqCst), 2, "one decoder each, started once");
    }

    fn file(total: usize, window: usize, starts: &Arc<AtomicUsize>) -> SeqFile {
        let starts = Arc::clone(starts);
        SeqFile::with_window(
            total as u64,
            Arc::new(move |_| {
                starts.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counter { at: 0, total }) as Box<dyn Producer>)
            }),
            window,
        )
    }

    async fn check(f: &SeqFile, off: usize, n: usize) {
        let mut buf = vec![0u8; n];
        let got = f.read_at(off as u64, &mut buf).await.unwrap();
        assert_eq!(got, n.min(f.len() as usize - off.min(f.len() as usize)));
        for (i, b) in buf[..got].iter().enumerate() {
            assert_eq!(*b, byte(off + i), "at {}", off + i);
        }
    }

    #[tokio::test]
    async fn reads_forward_skips_and_serves_nearby_rereads_from_the_window() {
        let starts = Arc::new(AtomicUsize::new(0));
        let f = file(100_000, 5000, &starts);
        check(&f, 0, 10).await;
        check(&f, 20_000, 3000).await; // forward skip
        check(&f, 21_000, 100).await; // behind the position, inside the window
        check(&f, 22_990, 10).await;
        check(&f, 99_990, 100).await; // clamped at the end
        assert_eq!(starts.load(Ordering::SeqCst), 1, "no restart so far");
        check(&f, 100, 50).await; // far behind the window
        assert_eq!(starts.load(Ordering::SeqCst), 2, "restarted once");
        check(&f, 0, 0).await;
        check(&f, 100_000, 5).await;
    }

    #[tokio::test]
    async fn concurrent_reads_all_see_the_right_bytes() {
        let starts = Arc::new(AtomicUsize::new(0));
        let f = Arc::new(file(200_000, 4000, &starts));
        let mut tasks = Vec::new();
        for t in 0..8usize {
            let f = Arc::clone(&f);
            tasks.push(tokio::spawn(async move {
                for k in 0..20usize {
                    let off = (t * 37_117 + k * 9_001) % 190_000;
                    let mut buf = vec![0u8; 777];
                    assert_eq!(f.read_at(off as u64, &mut buf).await.unwrap(), 777);
                    assert!(buf.iter().enumerate().all(|(i, b)| *b == byte(off + i)));
                }
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_decoder_that_ends_early_is_an_error() {
        let f = SeqFile::new(1000, Arc::new(|_| Ok(Box::new(Counter { at: 0, total: 10 }) as Box<dyn Producer>)));
        let mut buf = [0u8; 50];
        assert!(f.read_at(0, &mut buf).await.is_err());
    }

    /// A [`Counter`] over damaged data: it hands out the bytes before `fail_at`, then fails. Asked
    /// again, it goes on behind the damage, as a decoder does whose state is no longer right.
    struct Damaged {
        decoder: Counter,
        fail_at: usize,
    }

    impl Producer for Damaged {
        fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError> {
            let good = self.fail_at.saturating_sub(self.decoder.at);
            if self.decoder.at < self.fail_at && good < want.min(1000) {
                self.decoder.produce(good, out)?;
                return Err(ReadError::Corrupt("damaged"));
            }
            self.decoder.produce(want, out)
        }
    }

    #[tokio::test]
    async fn a_decoder_that_failed_is_not_read_from_again() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&starts);
        let f = SeqFile::with_window(
            100_000,
            Arc::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                let decoder = Counter { at: 0, total: 100_000 };
                Ok(Box::new(Damaged { decoder, fail_at: 50_500 }) as Box<dyn Producer>)
            }),
            5000,
        );
        let damaged = Err(ReadError::Corrupt("damaged"));
        let mut buf = [0u8; 2000];
        check(&f, 0, 50_000).await;
        assert_eq!(f.read_at(50_000, &mut buf).await, damaged, "across the damage");
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        // Everything past it stays an error, without decoding for nothing.
        for off in [50_000, 50_499, 50_500, 70_000, 99_999] {
            assert_eq!(f.read_at(off, &mut buf).await, damaged, "at {off}");
        }
        // What was decoded before it is still right: from the window, then decoded again.
        check(&f, 49_000, 900).await;
        assert_eq!(starts.load(Ordering::SeqCst), 1, "the window needs no decoder");
        check(&f, 50_000, 500).await;
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        check(&f, 100, 50).await;
        assert_eq!(f.read_at(50_400, &mut buf).await, damaged);
    }

    static STEPS: AtomicUsize = AtomicUsize::new(0);

    /// Endless and slow: every step counts.
    struct Slow;

    impl Producer for Slow {
        fn produce(&mut self, want: usize, out: &mut Vec<u8>) -> Result<(), ReadError> {
            STEPS.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            out.extend(std::iter::repeat_n(0u8, want.min(10)));
            Ok(())
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_read_stops_decoding() {
        let f = SeqFile::new(u64::MAX / 2, Arc::new(|_| Ok(Box::new(Slow) as Box<dyn Producer>)));
        let mut buf = [0u8; 4];
        let r = tokio::time::timeout(std::time::Duration::from_millis(100), f.read_at(1 << 40, &mut buf)).await;
        assert!(r.is_err(), "the far read is still running when the caller gives up");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let then = STEPS.load(Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(STEPS.load(Ordering::SeqCst), then, "no decoding after the read was dropped");
    }
}
