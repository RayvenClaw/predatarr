//! A streaming session: prepares a release in the background, serves its playlists and segments,
//! and is reaped when nobody asks for it. Failures carry a short fixed code for the user; the
//! detail goes to the log.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::OnceCell;
use tokio::task::AbortHandle;

use crate::remux::mkv::{MkvError, Track};
use crate::remux::segmenter::{Stream, StreamError};
use crate::remux::{playlist, vtt};
use crate::usenet::cache::ByteLru;
use crate::usenet::fetch::Fetcher;
use crate::usenet::nzb::Nzb;
use crate::usenet::pool::Dialer;
use crate::vfs::article_file::Gaps;
use crate::vfs::health::{self, Health, Target, Verdict};
use crate::vfs::release::{self, ReleaseError};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub per_user: usize,
    pub total: usize,
    pub idle: Duration,
    /// Bytes of built segments kept per session.
    pub segment_cache: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { per_user: 1, total: 3, idle: Duration::from_secs(120), segment_cache: 64 << 20 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CreateError {
    #[error("you already have a stream running; stop it first")]
    UserLimit,
    #[error("the server is already streaming as many releases as it is set to")]
    TotalLimit,
}

/// Why a session failed: a fixed code for programs and a text for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct StreamFailure {
    pub code: &'static str,
    pub message: String,
}

impl StreamFailure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        StreamFailure { code, message: message.into() }
    }
}

impl From<&ReleaseError> for StreamFailure {
    fn from(e: &ReleaseError) -> Self {
        match e {
            ReleaseError::NoMedia(_) => {
                StreamFailure::new("no_media", "The release has no video this player can open.")
            }
            ReleaseError::Unsupported(what) => {
                StreamFailure::new("unsupported", format!("This release cannot be streamed: {what}."))
            }
            ReleaseError::Incomplete(_) | ReleaseError::Corrupt(_) => StreamFailure::new(
                "incomplete",
                "The release is incomplete on your Usenet providers. Try another result.",
            ),
        }
    }
}

impl From<&StreamError> for StreamFailure {
    fn from(e: &StreamError) -> Self {
        match e {
            StreamError::NoVideo => StreamFailure::new("no_video", "The file has no video track this player can use."),
            StreamError::Mkv(MkvError::NoCues) => {
                StreamFailure::new("not_seekable", "The video has no seek index, so it cannot be streamed.")
            }
            StreamError::Mkv(MkvError::NotMatroska) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: only Matroska video is supported so far.",
            ),
            StreamError::Codec(_) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: its codec settings are not supported.",
            ),
            _ => StreamFailure::new(
                "incomplete",
                "The video could not be read from your Usenet providers. Try another result.",
            ),
        }
    }
}

enum Phase {
    FetchingNzb,
    Probing,
    Checking,
    Opening,
    Ready(Arc<Ready>),
    Failed(StreamFailure),
}

impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Phase::FetchingNzb => "fetching_nzb",
            Phase::Probing => "probing",
            Phase::Checking => "checking",
            Phase::Opening => "opening",
            Phase::Ready(_) => "ready",
            Phase::Failed(_) => "failed",
        }
    }
}

struct Ready {
    stream: Arc<Stream>,
    release_name: String,
    file_bytes: u64,
    gaps: Vec<Arc<Gaps>>,
    health: Health,
    /// Text tracks that convert to WebVTT, and their documents once built.
    subs: Vec<Track>,
    vtt: Vec<OnceCell<Result<Arc<String>, ()>>>,
}

type SegmentCell = Arc<OnceCell<Result<Arc<Vec<u8>>, ()>>>;

pub struct Session {
    pub id: String,
    owner: String,
    key: String,
    created: i64,
    last_access: AtomicI64,
    phase: Mutex<Phase>,
    cache: ByteLru<Vec<u8>>,
    building: Mutex<HashMap<String, SegmentCell>>,
    worker: Mutex<Option<AbortHandle>>,
    pub served: AtomicU64,
    pub build_failures: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamAudio {
    pub index: usize,
    pub codec: String,
    pub language: String,
    pub name: String,
    pub channels: u32,
    pub default: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamSubtitle {
    pub index: usize,
    pub language: String,
    pub name: String,
    pub default: bool,
    pub forced: bool,
}

/// What the pre-playback check found, for the player to show.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamHealth {
    /// `ok` or `degraded` (a failed check never reaches `ready`).
    pub verdict: &'static str,
    pub missing: usize,
    pub sampled: usize,
    /// Measured download speed, megabytes per second.
    pub mbps: f64,
    /// The film's average bitrate, megabytes per second.
    pub bitrate_mbps: f64,
    /// Measured speed is below what playback needs.
    pub slow: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamReady {
    pub health: StreamHealth,
    pub subtitles: Vec<StreamSubtitle>,
    pub release_name: String,
    pub duration_ms: u64,
    pub segments: usize,
    pub video_codec: String,
    pub width: u32,
    pub height: u32,
    pub video_range: &'static str,
    pub audio: Vec<StreamAudio>,
    pub missing_articles: u64,
    pub unavailable_articles: u64,
    pub gap_bytes: u64,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamInfo {
    pub id: String,
    pub phase: &'static str,
    pub failure: Option<StreamFailure>,
    pub ready: Option<StreamReady>,
}

impl Session {
    fn set(&self, p: Phase) {
        *lock(&self.phase) = p;
    }

    pub fn touch(&self) {
        self.last_access.store(crate::now(), Ordering::Relaxed);
    }

    pub fn info(&self) -> StreamInfo {
        let phase = lock(&self.phase);
        let mut info = StreamInfo { id: self.id.clone(), phase: phase.name(), failure: None, ready: None };
        match &*phase {
            Phase::Failed(f) => info.failure = Some(f.clone()),
            Phase::Ready(r) => {
                let v = r.stream.video().video.as_ref();
                let bitrate = r.file_bytes as f64 / (r.stream.duration_ms().max(1) as f64 / 1000.0) / 1_000_000.0;
                info.ready = Some(StreamReady {
                    health: StreamHealth {
                        verdict: if r.health.verdict == Verdict::Ok { "ok" } else { "degraded" },
                        missing: r.health.missing,
                        sampled: r.health.sampled,
                        mbps: r.health.mbps,
                        bitrate_mbps: bitrate,
                        // Some headroom: a stream that only just keeps up stalls on any hiccup.
                        slow: r.health.mbps > 0.0 && r.health.mbps < bitrate * 1.2,
                    },
                    subtitles: r.subs.iter().enumerate().map(|(index, t)| subtitle_info(index, t)).collect(),
                    release_name: r.release_name.clone(),
                    duration_ms: r.stream.duration_ms(),
                    segments: r.stream.segment_count(),
                    video_codec: r.stream.video_entry().codec_string.clone(),
                    width: v.map_or(0, |v| v.width),
                    height: v.map_or(0, |v| v.height),
                    video_range: playlist::video_range(v.and_then(|v| v.colour.transfer)),
                    audio: r
                        .stream
                        .audio()
                        .iter()
                        .enumerate()
                        .map(|(index, a)| StreamAudio {
                            index,
                            codec: a.entry.codec_string.clone(),
                            language: a.track.language.clone(),
                            name: a.track.name.clone(),
                            channels: a.track.audio.as_ref().map_or(0, |x| x.channels),
                            default: a.track.default,
                        })
                        .collect(),
                    missing_articles: r.gaps.iter().map(|g| g.missing_articles.load(Ordering::Relaxed)).sum(),
                    unavailable_articles: r.gaps.iter().map(|g| g.unavailable_articles.load(Ordering::Relaxed)).sum(),
                    gap_bytes: r.gaps.iter().map(|g| g.bytes.load(Ordering::Relaxed)).sum(),
                });
            }
            _ => {}
        }
        info
    }

    fn ready(&self) -> Option<Arc<Ready>> {
        match &*lock(&self.phase) {
            Phase::Ready(r) => Some(Arc::clone(r)),
            _ => None,
        }
    }

    /// `None` until the session is ready.
    pub fn master_playlist(&self, audio: Option<usize>) -> Option<String> {
        let r = self.ready()?;
        let audio = audio.filter(|a| *a < r.stream.audio().len());
        let subs: Vec<playlist::SubRendition> = r
            .subs
            .iter()
            .enumerate()
            .map(|(k, t)| {
                let i = subtitle_info(k, t);
                playlist::SubRendition {
                    name: if i.name.is_empty() { format!("Subtitles {}", k.saturating_add(1)) } else { i.name },
                    language: i.language,
                    default: i.default,
                    forced: i.forced,
                    uri: format!("subs/{k}.m3u8"),
                }
            })
            .collect();
        Some(playlist::master_playlist(&playlist::variant_for(&r.stream, r.file_bytes, audio), audio, &subs))
    }

    /// The one-segment playlist of subtitle track `k`.
    pub fn subtitle_playlist(&self, k: usize) -> Option<String> {
        let r = self.ready()?;
        (k < r.subs.len()).then(|| playlist::subtitle_playlist(r.stream.duration_ms(), &format!("{k}.vtt")))
    }

    /// Subtitle track `k` as a WebVTT document (built once).
    pub async fn subtitle_vtt(&self, k: usize) -> Option<Result<Arc<String>, ()>> {
        let r = self.ready()?;
        let track = r.subs.get(k)?;
        let cell = r.vtt.get(k)?;
        let built = cell
            .get_or_init(|| async {
                let frames =
                    vtt::read_frames(r.stream.source().as_ref(), r.stream.index(), track).await.map_err(|e| {
                        tracing::warn!(session = %self.id, track = k, error = %e, "subtitle track unreadable");
                    })?;
                let offset_ms = r.stream.shift_ticks() / 90;
                vtt::to_webvtt(&frames, track, r.stream.index().timecode_scale, offset_ms).map(Arc::new).map_err(|e| {
                    tracing::warn!(session = %self.id, track = k, error = %e, "subtitle conversion failed");
                })
            })
            .await
            .clone();
        Some(built)
    }

    pub fn media_playlist(&self, audio: Option<usize>) -> Option<String> {
        let r = self.ready()?;
        let audio = audio.filter(|a| *a < r.stream.audio().len());
        let durations: Vec<u64> = (0..r.stream.segment_count()).filter_map(|n| r.stream.segment_ms(n)).collect();
        Some(playlist::media_playlist(&durations, audio))
    }

    pub fn init_segment(&self, audio: Option<usize>) -> Option<Result<Vec<u8>, StreamError>> {
        let r = self.ready()?;
        Some(r.stream.init_segment(audio))
    }

    /// Segment `n`, built on demand; identical concurrent requests share one build.
    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Option<Result<Arc<Vec<u8>>, StreamError>> {
        let r = self.ready()?;
        if n >= r.stream.segment_count() || audio.is_some_and(|a| a >= r.stream.audio().len()) {
            return Some(Err(StreamError::NoSuchSegment(n)));
        }
        let key = format!("{n}/{}", audio.map_or(-1, |a| a as i64));
        if let Some(hit) = self.cache.get(&key) {
            return Some(Ok(hit));
        }
        let cell = Arc::clone(lock(&self.building).entry(key.clone()).or_default());
        let built = cell
            .get_or_init(|| async {
                match r.stream.segment(n, audio).await {
                    Ok(bytes) => {
                        let bytes = Arc::new(bytes);
                        self.cache.insert(&key, Arc::clone(&bytes), bytes.len());
                        self.served.fetch_add(1, Ordering::Relaxed);
                        Ok(bytes)
                    }
                    Err(e) => {
                        self.build_failures.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!(session = %self.id, segment = n, error = %e, "segment build failed");
                        Err(())
                    }
                }
            })
            .await
            .clone();
        lock(&self.building).remove(&key);
        Some(built.map_err(|()| StreamError::NoSuchSegment(n)))
    }
}

pub struct Sessions<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    limits: Limits,
    readahead: u32,
    map: Mutex<HashMap<String, Arc<Session>>>,
}

impl<D: Dialer> Sessions<D> {
    pub fn new(fetcher: Arc<Fetcher<D>>, limits: Limits, readahead: u32) -> Arc<Self> {
        Arc::new(Sessions { fetcher, limits, readahead, map: Mutex::new(HashMap::new()) })
    }

    /// Starts preparing the release `key` for `owner`, or returns the one already running.
    /// `nzb` fetches the NZB; it runs inside the session so the caller does not wait for it.
    pub fn create<F>(self: &Arc<Self>, owner: &str, key: &str, nzb: F) -> Result<Arc<Session>, CreateError>
    where
        F: Future<Output = Result<Nzb, StreamFailure>> + Send + 'static,
    {
        let mut map = lock(&self.map);
        if let Some(existing) = map.values().find(|s| s.owner == owner && s.key == key) {
            existing.touch();
            return Ok(Arc::clone(existing));
        }
        if map.values().filter(|s| s.owner == owner).count() >= self.limits.per_user {
            return Err(CreateError::UserLimit);
        }
        if map.len() >= self.limits.total {
            return Err(CreateError::TotalLimit);
        }
        let now = crate::now();
        let session = Arc::new(Session {
            id: crate::secrets::random_token(),
            owner: owner.to_owned(),
            key: key.to_owned(),
            created: now,
            last_access: AtomicI64::new(now),
            phase: Mutex::new(Phase::FetchingNzb),
            cache: ByteLru::new(self.limits.segment_cache),
            building: Mutex::new(HashMap::new()),
            worker: Mutex::new(None),
            served: AtomicU64::new(0),
            build_failures: AtomicU64::new(0),
        });
        map.insert(session.id.clone(), Arc::clone(&session));
        drop(map);

        let fetcher = Arc::clone(&self.fetcher);
        let readahead = self.readahead;
        let worker = Arc::clone(&session);
        let job = tokio::spawn(async move { prepare(&worker, &fetcher, readahead, nzb).await });
        *lock(&session.worker) = Some(job.abort_handle());
        // A panic in the job fails this session only.
        let watched = Arc::clone(&session);
        tokio::spawn(async move {
            if let Err(e) = job.await
                && e.is_panic()
            {
                tracing::error!(session = %watched.id, "stream preparation panicked");
                watched
                    .set(Phase::Failed(StreamFailure::new("internal", "Something went wrong preparing the stream.")));
            }
        });
        Ok(session)
    }

    /// The session `id`, if it belongs to `owner`.
    pub fn get(&self, id: &str, owner: &str) -> Option<Arc<Session>> {
        let s = lock(&self.map).get(id).filter(|s| s.owner == owner).cloned()?;
        s.touch();
        Some(s)
    }

    /// Stops a session at once.
    pub fn remove(&self, id: &str, owner: &str) -> bool {
        let removed = {
            let mut map = lock(&self.map);
            if map.get(id).is_some_and(|s| s.owner == owner) { map.remove(id) } else { None }
        };
        match removed {
            Some(s) => {
                stop(&s);
                true
            }
            None => false,
        }
    }

    /// Drops sessions nobody has asked about for the idle time.
    pub fn reap(&self) -> usize {
        let now = crate::now();
        let idle = i64::try_from(self.limits.idle.as_secs()).unwrap_or(i64::MAX);
        let dead: Vec<Arc<Session>> = {
            let mut map = lock(&self.map);
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, s)| now.saturating_sub(s.last_access.load(Ordering::Relaxed)) >= idle)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| map.remove(id)).collect()
        };
        for s in &dead {
            stop(s);
        }
        dead.len()
    }

    /// Stops and forgets every session.
    pub fn stop_all(&self) {
        let all: Vec<Arc<Session>> = lock(&self.map).drain().map(|(_, s)| s).collect();
        for s in &all {
            stop(s);
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.map).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Runs [`Self::reap`] every 15 seconds for as long as the registry lives.
    pub fn spawn_reaper(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            loop {
                tick.tick().await;
                let Some(me) = weak.upgrade() else { return };
                me.reap();
            }
        });
    }
}

fn stop(s: &Session) {
    if let Some(h) = lock(&s.worker).take() {
        h.abort();
    }
    s.cache.clear();
}

async fn prepare<D: Dialer, F>(s: &Arc<Session>, fetcher: &Arc<Fetcher<D>>, readahead: u32, nzb: F)
where
    F: Future<Output = Result<Nzb, StreamFailure>>,
{
    let nzb = match nzb.await {
        Ok(n) => n,
        Err(f) => return s.set(Phase::Failed(f)),
    };
    s.set(Phase::Probing);
    let release = match release::assemble(&nzb, fetcher, readahead).await {
        Ok(r) => r,
        Err(e) => {
            tracing::info!(session = %s.id, error = %e, "release cannot be streamed");
            return s.set(Phase::Failed((&e).into()));
        }
    };
    s.set(Phase::Checking);
    let targets: Vec<Target<'_>> =
        release.media_files.iter().map(|m| Target { name: &m.name, layout: &m.layout }).collect();
    let health = health::check(fetcher, &targets).await;
    if health.verdict == Verdict::Failed {
        tracing::info!(session = %s.id, missing = health.missing, sampled = health.sampled, reasons = ?health.reasons, "release failed the health check");
        return s.set(Phase::Failed(StreamFailure::new(
            "incomplete",
            format!(
                "The release is incomplete on your Usenet providers ({} of {} checked articles are missing). Try another result.",
                health.missing, health.sampled
            ),
        )));
    }
    s.set(Phase::Opening);
    let file_bytes = release.media.len();
    match Stream::open(Arc::clone(&release.media)).await {
        Ok(stream) => {
            let subs = stream.subtitle_tracks();
            let vtt = subs.iter().map(|_| OnceCell::new()).collect();
            s.set(Phase::Ready(Arc::new(Ready {
                stream: Arc::new(stream),
                release_name: release.name,
                file_bytes,
                gaps: release.gaps,
                health,
                subs,
                vtt,
            })));
        }
        Err(e) => {
            tracing::info!(session = %s.id, error = %e, "video cannot be streamed");
            s.set(Phase::Failed((&e).into()));
        }
    }
}

fn subtitle_info(index: usize, t: &Track) -> StreamSubtitle {
    StreamSubtitle { index, language: t.language.clone(), name: t.name.clone(), default: t.default, forced: t.forced }
}

impl Session {
    pub fn created(&self) -> i64 {
        self.created
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::remux::fixtures::H264;
    use crate::usenet::fetch::{FetchConfig, ProviderSlot};
    use crate::usenet::mock::{MockDialer, MockServer};
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::post_file;

    fn rig(limits: Limits) -> (Arc<MockServer>, Arc<Sessions<MockDialer>>) {
        let s = MockServer::new();
        let slot = ProviderSlot { name: "p".into(), pool: Pool::new(MockDialer::new(&s), PoolConfig::new(6)) };
        let f = Fetcher::new(
            vec![slot],
            FetchConfig { attempts: 2, backoff: Duration::from_millis(10), cache_bytes: 32 << 20 },
        );
        (s, Sessions::new(f, limits, 2))
    }

    fn film_nzb(s: &Arc<MockServer>, prefix: &str) -> Nzb {
        Nzb { files: vec![post_file(s, prefix, "Film.2020.mkv", H264, 20_000)] }
    }

    async fn wait_ready(s: &Session) -> StreamInfo {
        for _ in 0..400 {
            let i = s.info();
            if i.phase == "ready" || i.phase == "failed" {
                return i;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("session did not finish: {}", s.info().phase);
    }

    #[tokio::test]
    async fn a_session_prepares_a_release_and_serves_playlists_and_segments() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", "rel-1", async move { Ok(nzb) }).unwrap();
        let info = wait_ready(&s).await;
        assert_eq!(info.phase, "ready", "{:?}", info.failure);
        let r = info.ready.unwrap();
        assert_eq!((r.release_name.as_str(), r.segments, r.audio.len()), ("Film.2020.mkv", 2, 2));
        assert_eq!((r.width, r.height, r.video_codec.as_str()), (320, 180, "avc1.64000c"));
        let master = s.master_playlist(Some(0)).unwrap();
        assert!(master.contains("CODECS=\"avc1.64000c,mp4a.40.2\"") && master.contains("index.m3u8?audio=0"));
        let media = s.media_playlist(Some(0)).unwrap();
        assert_eq!(media.matches("seg/").count(), 2);
        assert!(s.init_segment(Some(0)).unwrap().unwrap().starts_with(&[0, 0, 0]));
        let seg = s.segment(1, Some(0)).await.unwrap().unwrap();
        assert!(seg.windows(4).any(|w| w == b"moof"));
        // Asked again: the cached bytes.
        assert!(Arc::ptr_eq(&seg, &s.segment(1, Some(0)).await.unwrap().unwrap()));
        assert_eq!(s.served.load(Ordering::Relaxed), 1);
        assert!(s.segment(7, Some(0)).await.unwrap().is_err());
        assert!(s.segment(0, Some(9)).await.unwrap().is_err());
    }

    #[tokio::test]
    async fn concurrent_requests_for_one_segment_build_it_once() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let s = Arc::clone(&s);
            tasks.push(tokio::spawn(async move { s.segment(0, Some(0)).await.unwrap().unwrap().len() }));
        }
        let sizes: Vec<usize> = futures_util::future::join_all(tasks).await.into_iter().map(Result::unwrap).collect();
        assert!(sizes.windows(2).all(|w| w[0] == w[1]));
        assert_eq!(s.served.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn creation_is_idempotent_and_limits_apply_per_user_and_in_total() {
        let (srv, sessions) = rig(Limits { per_user: 1, total: 2, ..Limits::default() });
        let mk = |p: &str| {
            let nzb = film_nzb(&srv, p);
            async move { Ok::<_, StreamFailure>(nzb) }
        };
        let a = sessions.create("alice", "rel", mk("a-")).unwrap();
        let again = sessions.create("alice", "rel", mk("a2-")).unwrap();
        assert_eq!(a.id, again.id, "same user and release: the running session");
        assert_eq!(sessions.create("alice", "other", mk("a3-")).err(), Some(CreateError::UserLimit));
        let b = sessions.create("bob", "rel", mk("b-")).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(sessions.create("carol", "rel", mk("c-")).err(), Some(CreateError::TotalLimit));
        // Ownership: another user cannot see or stop a session.
        assert!(sessions.get(&a.id, "bob").is_none() && sessions.get(&a.id, "alice").is_some());
        assert!(!sessions.remove(&a.id, "bob"));
        assert!(sessions.remove(&a.id, "alice"));
        assert!(sessions.create("alice", "other", mk("a4-")).is_ok(), "the slot is free again");
    }

    #[tokio::test]
    async fn failures_have_fixed_codes_and_no_internal_detail() {
        let (srv, sessions) = rig(Limits::default());
        let s = sessions
            .create("u", "1", async { Err(StreamFailure::new("nzb_unreachable", "The indexer did not answer.")) })
            .unwrap();
        let i = wait_ready(&s).await;
        assert_eq!((i.phase, i.failure.unwrap().code), ("failed", "nzb_unreachable"));

        let text = Nzb { files: vec![post_file(&srv, "t-", "readme.txt", b"just words here, no video", 700)] };
        let s = sessions.create("v", "2", async move { Ok(text) }).unwrap();
        let f = wait_ready(&s).await.failure.unwrap();
        assert_eq!(f.code, "no_media");
        assert!(!f.message.contains("readme"), "no file names or internals in the message");

        let mut broken = H264.to_vec();
        broken[0] = 0; // not Matroska any more
        let nzb = Nzb { files: vec![post_file(&srv, "x-", "Film.mkv", &broken, 20_000)] };
        let s = sessions.create("w", "3", async move { Ok(nzb) }).unwrap();
        assert_eq!(wait_ready(&s).await.failure.unwrap().code, "no_media");
    }

    #[tokio::test]
    async fn a_panic_in_preparation_fails_only_that_session() {
        let (srv, sessions) = rig(Limits { per_user: 2, total: 5, ..Limits::default() });
        let bad = sessions.create("u", "boom", async { panic!("test panic") }).unwrap();
        let nzb = film_nzb(&srv, "f-");
        let good = sessions.create("u", "fine", async move { Ok(nzb) }).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(bad.info().failure.unwrap().code, "internal");
        assert_eq!(wait_ready(&good).await.phase, "ready");
    }

    #[tokio::test]
    async fn idle_sessions_are_reaped() {
        let (srv, sessions) = rig(Limits { idle: Duration::from_secs(0), ..Limits::default() });
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        assert_eq!(sessions.reap(), 1);
        assert!(sessions.is_empty() && sessions.get(&s.id, "u").is_none());
    }

    #[tokio::test]
    async fn health_and_subtitles_are_part_of_a_ready_session() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", "k", async move { Ok(nzb) }).unwrap();
        let r = wait_ready(&s).await.ready.unwrap();
        assert_eq!(r.health.verdict, "ok");
        assert!(r.health.sampled >= 8 && r.health.missing == 0, "{:?}", r.health);
        assert!(r.health.mbps > 0.0 && r.health.bitrate_mbps > 0.0);
        assert_eq!(r.subtitles.len(), 1);
        assert_eq!(r.subtitles[0].language, "und");
        let master = s.master_playlist(Some(0)).unwrap();
        assert!(
            master.contains("TYPE=SUBTITLES")
                && master.contains("URI=\"subs/0.m3u8\"")
                && master.contains("SUBTITLES=\"subs\""),
            "{master}"
        );
        assert!(s.subtitle_playlist(0).unwrap().contains("0.vtt"));
        assert!(s.subtitle_playlist(5).is_none());
        let vtt = s.subtitle_vtt(0).await.unwrap().unwrap();
        assert!(vtt.starts_with("WEBVTT"), "{vtt}");
        assert!(vtt.contains("Hello <i>world</i>") && vtt.contains("Second line\nwith a break"), "{vtt}");
        assert!(Arc::ptr_eq(&vtt, &s.subtitle_vtt(0).await.unwrap().unwrap()), "built once");
        assert!(s.subtitle_vtt(3).await.is_none());
    }

    #[tokio::test]
    async fn a_release_that_fails_the_health_check_never_becomes_playable() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let parts = nzb.files[0].segments.len() as u32;
        let middle: Vec<u32> =
            crate::vfs::health::sample_parts(parts).into_iter().filter(|&n| n != 1 && n != parts).collect();
        assert!(middle.len() >= 3);
        for n in middle.iter().take(3) {
            srv.fault(&format!("f-{n}@t"), crate::usenet::mock::Fault::Missing);
        }
        let s = sessions.create("u", "k", async move { Ok(nzb) }).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "failed");
        let f = i.failure.unwrap();
        assert_eq!(f.code, "incomplete");
        assert!(f.message.contains("checked articles are missing"), "{}", f.message);
        assert!(s.master_playlist(None).is_none() && s.segment(0, None).await.is_none());
    }
}
