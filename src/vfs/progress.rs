//! How far the slow work on a release has come (docs/specs/streaming.md §19): what is being done, how
//! much of it, and when anything last moved. Counts only: nothing here names a file.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use futures_util::future::BoxFuture;

use super::read::{ReadAt, ReadError};

/// The part of the work a [`Progress`] is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Nothing is counted now.
    Idle,
    /// The first article of each file.
    Files,
    /// The headers of each RAR volume.
    Volumes,
    /// A key derivation or a trial of the offered passwords.
    Password,
    /// The first bytes of each member of an archive.
    Contents,
    /// The sample of articles asked about.
    Articles,
    /// The test download.
    Speed,
    /// The container's index.
    Index,
}

impl Stage {
    fn name(self) -> Option<&'static str> {
        match self {
            Stage::Idle => None,
            Stage::Files => Some("files"),
            Stage::Volumes => Some("volumes"),
            Stage::Password => Some("password"),
            Stage::Contents => Some("contents"),
            Stage::Articles => Some("articles"),
            Stage::Speed => Some("speed"),
            Stage::Index => Some("index"),
        }
    }
}

/// What a stage has got through; `total` is 0 when it cannot be counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[schema(as = StreamWork)]
pub struct Work {
    /// `files`, `volumes`, `password`, `contents`, `articles`, `speed` or `index`.
    pub what: &'static str,
    pub done: u64,
    pub total: u64,
}

pub struct Progress {
    started: Instant,
    now: Mutex<(Stage, u64, u64)>,
    bytes: AtomicU64,
    last_ms: AtomicU64,
}

impl Default for Progress {
    fn default() -> Self {
        Progress {
            started: Instant::now(),
            now: Mutex::new((Stage::Idle, 0, 0)),
            bytes: AtomicU64::new(0),
            last_ms: AtomicU64::new(0),
        }
    }
}

impl Progress {
    fn ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn moved(&self) {
        self.last_ms.store(self.ms(), Ordering::Relaxed);
    }

    /// Begins `stage`, of `total` things when they can be counted.
    pub fn enter(&self, stage: Stage, total: usize) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = (stage, 0, total as u64);
        self.moved();
    }

    /// One thing of the stage is done.
    pub fn advance(&self) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        now.1 = now.1.saturating_add(1);
        drop(now);
        self.moved();
    }

    /// `n` bytes came out of the file.
    pub fn read(&self, n: usize) {
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        self.moved();
    }

    /// What is being done now.
    pub fn work(&self) -> Option<Work> {
        let (stage, done, total) = *self.now.lock().unwrap_or_else(PoisonError::into_inner);
        stage.name().map(|what| Work { what, done, total })
    }

    pub fn bytes_read(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// Milliseconds since anything moved.
    pub fn quiet_ms(&self) -> u64 {
        self.ms().saturating_sub(self.last_ms.load(Ordering::Relaxed))
    }
}

/// A source that tells a [`Progress`] what comes out of it.
pub struct Counted {
    inner: Arc<dyn ReadAt>,
    progress: Arc<Progress>,
}

impl Counted {
    pub fn new(inner: Arc<dyn ReadAt>, progress: Arc<Progress>) -> Self {
        Counted { inner, progress }
    }
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at<'a>(&'a self, off: u64, buf: &'a mut [u8]) -> BoxFuture<'a, Result<usize, ReadError>> {
        Box::pin(async move {
            let n = self.inner.read_at(off, buf).await?;
            self.progress.read(n);
            Ok(n)
        })
    }

    fn warm(&self, off: u64, len: u64) -> BoxFuture<'_, ()> {
        self.inner.warm(off, len)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::vfs::read::MemFile;

    #[test]
    fn a_stage_counts_what_it_got_through_and_idle_reports_nothing() {
        let p = Progress::default();
        assert_eq!(p.work(), None);
        p.enter(Stage::Files, 3);
        p.advance();
        p.advance();
        assert_eq!(p.work(), Some(Work { what: "files", done: 2, total: 3 }));
        p.enter(Stage::Password, 0);
        assert_eq!(p.work(), Some(Work { what: "password", done: 0, total: 0 }), "a new stage starts over");
        p.enter(Stage::Idle, 0);
        assert_eq!(p.work(), None);
    }

    #[tokio::test]
    async fn a_counted_source_reads_like_its_source_and_reports_the_bytes() {
        let p = Arc::new(Progress::default());
        let f = Counted::new(Arc::new(MemFile(vec![7; 10])), Arc::clone(&p));
        assert_eq!(f.len(), 10);
        let mut b = [0u8; 8];
        assert_eq!(f.read_at(6, &mut b).await.unwrap(), 4);
        assert_eq!(b[..4], [7; 4]);
        assert_eq!(p.bytes_read(), 4);
    }

    #[test]
    fn quiet_time_restarts_when_anything_moves() {
        let p = Progress::default();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let quiet = p.quiet_ms();
        assert!(quiet >= 30, "{quiet}");
        p.read(1);
        assert!(p.quiet_ms() < quiet);
    }
}
