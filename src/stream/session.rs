//! A streaming session: prepares a release in the background, serves its playlists and segments,
//! and is reaped when nobody asks for it. Failures carry a short fixed code for the user; the
//! detail goes to the log.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::future::Either;
use serde::Serialize;
use tokio::sync::OnceCell;
use tokio::task::AbortHandle;

use super::diag::{
    BrowseSummary, Counters, FailureDiag, HealthSummary, History, NzbSummary, PhaseStamp, ReleaseSummary, SessionDiag,
};
use super::sidesubs::{self, SideTrack};
use super::source::{Fetched, Keep, NzbSource, StorePassword, Unlocked};
use crate::remux::avi::AviError;
use crate::remux::chapters::{self, Chapter};
use crate::remux::codec::CodecError;
use crate::remux::flv::FlvError;
use crate::remux::mkv::{MkvError, Track};
use crate::remux::mp4::Mp4Error as Mp4ReadError;
use crate::remux::playlist;
use crate::remux::segmenter::{OpenOptions, Stream, StreamError};
use crate::remux::subfile;
use crate::usenet::cache::ByteLru;
use crate::usenet::fetch::{FetchSnapshot, Fetcher};
use crate::usenet::nzb::{Nzb, Password};
use crate::usenet::pool::Dialer;
use crate::vfs::article_file::Gaps;
use crate::vfs::contents::{Class, Contents, OpenError};
use crate::vfs::detect::Image;
use crate::vfs::epub::{Epub, EpubChapter, EpubError, EpubInfo};
use crate::vfs::health::{self, Health, Target, Verdict};
use crate::vfs::layout::FileLayout;
use crate::vfs::progress::{Counted, Progress, Stage, Work};
use crate::vfs::read::{ReadAt, aside};
use crate::vfs::recall::{Recall, Taped};
use crate::vfs::release::{self, Outcome, Release, ReleaseError};

/// Segments being built at this moment, in the whole process: a segment is built in memory (up to
/// 384 MiB), so three at once bound what hostile content can make the server hold.
static BUILDS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
/// Seek previews being read at this moment, in the whole process (docs/specs/streaming.md §44): they
/// are extras, and two at once leave the connections to the films that play.
static PREVIEWS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
/// How long a seek preview may take, waiting for its turn included: the pointer has moved on by then.
const PREVIEW_LIMIT: Duration = Duration::from_secs(10);
/// How long a subtitle request may take. hls.js gives up after 10 s to the first byte, and a subtitle
/// it gives up on ends the whole film (docs/specs/streaming.md §10).
const SUBTITLE_LIMIT: Duration = Duration::from_secs(8);
/// How long a subtitle request waits for the video to read its clusters before reading them itself.
const VIDEO_HEAD_START: Duration = Duration::from_secs(3);
const SUBTITLE_POLL: Duration = Duration::from_millis(50);

/// How long after a stream is ready the rest of its health check begins.
const CHECK_AFTER: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 3 });

/// Downloads at a time per session (docs/specs/streaming.md §20).
const MAX_DOWNLOADS: usize = 2;
/// Pictures and book parts being read at this moment, in the whole process (§22).
static VIEWS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
/// The largest picture opened in the page; it is read into memory whole.
pub const MAX_IMAGE: u64 = 32 << 20;
/// The largest book opened in the page. Only the parts asked for are read, but a book inside a
/// compressed archive is unpacked from its start to reach them.
const MAX_BOOK: u64 = 256 << 20;
const MAX_BOOK_COMPRESSED: u64 = 64 << 20;
/// How long reading a picture or a part of a book may take.
const VIEW_LIMIT: Duration = Duration::from_secs(60);
/// Books kept open per session.
const MAX_BOOKS: usize = 4;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub per_user: usize,
    pub total: usize,
    pub idle: Duration,
    /// How long a stream whose page was closed or reloaded stays alive for the same user to come back
    /// (docs/specs/streaming.md §29).
    pub detach_grace: Duration,
    /// Bytes of built segments kept per session.
    pub segment_cache: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            per_user: 1,
            total: 3,
            idle: Duration::from_secs(120),
            detach_grace: Duration::from_secs(30),
            segment_cache: 64 << 20,
        }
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
    /// What actually went wrong. Only the AI API shows it; the normal API never serialises it.
    #[serde(skip)]
    pub detail: Option<String>,
}

impl StreamFailure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        StreamFailure { code, message: message.into(), detail: None }
    }

    /// Adds the internal error text.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

impl From<&ReleaseError> for StreamFailure {
    fn from(e: &ReleaseError) -> Self {
        let failure = match e {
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
            ReleaseError::Unavailable(_) => StreamFailure::new(
                "usenet_unavailable",
                "Your Usenet provider did not answer or is limiting connections right now. The release may be fine: try again in a minute.",
            ),
            ReleaseError::NeedsPassword => {
                StreamFailure::new("needs_password", "The release is encrypted and the indexer offered no password.")
            }
            ReleaseError::WrongPassword => StreamFailure::new(
                "wrong_password",
                "The release is encrypted and the password the indexer offered does not open it.",
            ),
        };
        failure.with_detail(e.to_string())
    }
}

impl From<&StreamError> for StreamFailure {
    fn from(e: &StreamError) -> Self {
        // A codec the container reader met is the codec layer's refusal like any other.
        if let StreamError::Avi(AviError::Codec(c)) | StreamError::Flv(FlvError::Codec(c)) = e {
            return StreamFailure::from(&StreamError::Codec(c.clone()));
        }
        let failure = match e {
            StreamError::NoVideo => StreamFailure::new("no_video", "The file has no video track this player can use."),
            StreamError::Convert(what) => StreamFailure::new(
                "convert",
                "The video is converted for the browser on the server, and that failed. Try another result.",
            )
            .with_detail(what.clone()),
            StreamError::Mkv(MkvError::NoCues) => {
                StreamFailure::new("not_seekable", "The video has no seek index, so it cannot be streamed.")
            }
            StreamError::Mkv(MkvError::NotMatroska) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: only Matroska, MP4/MOV, AVI and FLV video is supported so far.",
            ),
            StreamError::Mp4Read(Mp4ReadError::NotMp4) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: only Matroska, MP4/MOV, AVI and FLV video is supported so far.",
            ),
            StreamError::Mp4Read(Mp4ReadError::Unsupported(what)) => StreamFailure::new(
                "unsupported",
                format!("This release cannot be streamed: {what} is not supported yet."),
            ),
            StreamError::Ts(what) => StreamFailure::new(
                "unsupported",
                format!("This release cannot be streamed: its MPEG transport stream is not supported ({what})."),
            ),
            StreamError::Avi(AviError::NotAvi | AviError::Corrupt(_)) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: the AVI file is damaged or built in an unusual way.",
            ),
            StreamError::Avi(AviError::Unsupported(what)) => StreamFailure::new(
                "unsupported",
                format!("This release cannot be streamed: {what} is not supported yet."),
            ),
            StreamError::Flv(FlvError::NotFlv | FlvError::Corrupt(_)) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: the FLV file is damaged or built in an unusual way.",
            ),
            StreamError::Flv(FlvError::Unsupported(what)) => StreamFailure::new(
                "unsupported",
                format!("This release cannot be streamed: {what} is not supported yet."),
            ),
            StreamError::Codec(CodecError::Unsupported(codec)) => StreamFailure::new(
                "unsupported",
                format!("This release cannot be streamed: its video codec ({codec}) cannot be played by a browser."),
            ),
            StreamError::Codec(_) => StreamFailure::new(
                "unsupported",
                "This release cannot be streamed: its codec settings are not supported.",
            ),
            _ => StreamFailure::new(
                "incomplete",
                "The video could not be read from your Usenet providers. Try another result.",
            ),
        };
        failure.with_detail(e.to_string())
    }
}

enum Phase {
    FetchingNzb,
    Probing,
    Checking,
    Opening,
    Ready(Arc<Ready>),
    Failed(StreamFailure),
    /// The release holds no video, or the user asked for its files (docs/specs/streaming.md §22).
    /// The failure of the last file the user tried to play, if any.
    Browsing(Option<StreamFailure>),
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
            Phase::Browsing(_) => "browse",
        }
    }
}

struct Ready {
    stream: Arc<Stream>,
    /// The media file itself, for a download.
    media: Arc<dyn ReadAt>,
    release_name: String,
    file_bytes: u64,
    gaps: Vec<Arc<Gaps>>,
    /// What the first look found, then what the full check found once it was done.
    health: Mutex<Health>,
    /// Text tracks that convert to WebVTT.
    subs: Vec<Track>,
    /// Image subtitle tracks (PGS, VobSub), decoded to pictures (docs/specs/streaming.md §25).
    pictures: Vec<Track>,
    /// Subtitle files of the release, offered after the text tracks (§38): track `subs.len() + j`.
    side: Vec<SideTrack>,
    /// Chapters of the video file, on the playlist's timeline (§39).
    chapters: Vec<Chapter>,
}

/// What image subtitle track `k` shows over one video segment.
pub struct PictureSegment {
    /// The segment, in milliseconds of the playlist.
    pub from_ms: u64,
    pub to_ms: u64,
    /// `Err` when the pictures could not be had in time: the player asks again.
    pub cues: Result<Vec<crate::remux::imgsub::Cue>, ()>,
}

type SegmentCell = Arc<OnceCell<Result<Arc<Vec<u8>>, ()>>>;

/// Most that is fetched beyond the segment the player asked for last (docs/specs/streaming.md §45),
/// but always one segment. About what thirty connections have on the wire at once, so the line stays
/// full while the player fills its buffer.
const AHEAD_BYTES: u64 = 24 << 20;

/// Segments being fetched ahead of the player.
struct Ahead {
    /// Asked for by the player next, if it goes on from here.
    segments: std::ops::RangeInclusive<usize>,
    job: AbortHandle,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        // The articles that have not begun to arrive go with it.
        self.job.abort();
    }
}

/// How the player goes through the film: the segment it asked for last and how many in a row before it.
/// The longer the row, the more is fetched ahead: after a seek the next segment must not share the
/// line with ten it may never want.
#[derive(Default)]
struct Row {
    last: Option<usize>,
    len: u32,
}

impl Row {
    fn asked(&mut self, n: usize) -> u32 {
        match self.last {
            Some(last) if last == n => {}
            Some(last) if last.checked_add(1) == Some(n) => self.len = self.len.saturating_add(1),
            _ => self.len = 0,
        }
        self.last = Some(n);
        self.len
    }
}

/// Takes a segment's cell out of the list of builds with the last request that waits for it, also
/// when that request is dropped (the viewer sought elsewhere, which hls.js answers by hanging up).
struct Building<'a> {
    session: &'a Session,
    key: &'a str,
    cell: SegmentCell,
}

impl<'a> Building<'a> {
    fn join(session: &'a Session, key: &'a str) -> Self {
        let cell = Arc::clone(lock(&session.building).entry(key.to_owned()).or_default());
        Building { session, key, cell }
    }
}

impl Drop for Building<'_> {
    fn drop(&mut self) {
        let mut building = lock(&self.session.building);
        // The list's own and this one: nobody else waits. Counted under the lock `join` takes.
        let mine = building.get(self.key).is_some_and(|c| Arc::ptr_eq(c, &self.cell));
        if mine && (self.cell.initialized() || Arc::strong_count(&self.cell) <= 2) {
            building.remove(self.key);
        }
    }
}

pub struct Session {
    pub id: String,
    owner: String,
    key: String,
    created: i64,
    last_access: AtomicI64,
    /// When the page said it was gone (closed or reloaded), or 0: the stream then lives for the
    /// grace period unless someone asks for it again.
    detached_at: AtomicI64,
    phase: Mutex<Phase>,
    cache: ByteLru<Vec<u8>>,
    building: Mutex<HashMap<String, SegmentCell>>,
    /// What is fetched ahead of the player.
    ahead: Mutex<Vec<Ahead>>,
    row: Mutex<Row>,
    worker: Mutex<Option<AbortHandle>>,
    pub served: AtomicU64,
    pub build_failures: AtomicU64,
    indexer_id: i64,
    started: Instant,
    timeline: Mutex<Vec<PhaseStamp>>,
    nzb_summary: Mutex<Option<NzbSummary>>,
    /// See [`StreamProgress::on_disk`].
    on_disk: Mutex<Option<&'static str>>,
    release_summary: Mutex<Option<ReleaseSummary>>,
    health_summary: Mutex<Option<HealthSummary>>,
    /// The rest of the health check, running beside a ready stream.
    late: Mutex<Option<AbortHandle>>,
    /// The NZB as it arrived, for saving it to the library.
    source: Mutex<Option<Arc<NzbSource>>>,
    progress: Arc<Progress>,
    /// The media file, once the release is assembled.
    file: Mutex<Option<(String, StreamFile)>>,
    last_build_ms: AtomicU64,
    /// Downloads running now.
    downloads: AtomicUsize,
    /// Stopped by its user while a download ran: it ends with the last download.
    leaving: AtomicBool,
    /// Stopped for good: a running download ends too.
    ended: AtomicBool,
    /// A download was cut because a gap appeared.
    download_stopped: AtomicBool,
    /// This start used what an earlier one learned.
    remembered: AtomicBool,
    /// What this start learned, once it is known to be clean.
    recall: Mutex<Option<Arc<Recall>>>,
    /// Every file of the release, once it is read.
    contents: Mutex<Option<Arc<Contents>>>,
    /// Books opened, by entry.
    books: Mutex<Vec<(usize, Arc<Epub>)>>,
    /// Pictures and book parts handed out.
    viewed: AtomicU64,
    /// The NZB of an encrypted release that no offered password opened, kept for a typed one.
    locked: Mutex<Option<Nzb>>,
    /// Passwords typed so far.
    typed: AtomicU32,
    /// Seek previews handed out.
    previews: AtomicU64,
    /// The place the player will start at was looked at ([`Session::expect_at`]).
    expected: AtomicBool,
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
    /// Samples per second; 0 when the file does not say.
    pub sample_rate: u32,
    pub default: bool,
    /// This track is that one, converted on the server for a browser that cannot decode it.
    pub converted_from: Option<usize>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamSubtitle {
    pub index: usize,
    pub language: String,
    pub name: String,
    pub default: bool,
    pub forced: bool,
    /// A subtitle file of the release, not a track of the video file (§38).
    pub external: bool,
}

/// A chapter of the video file, for the seek bar and the chapter menu (§39).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamChapter {
    pub start_ms: u64,
    pub end_ms: u64,
    /// Plain text from the file, cleaned: control and direction characters removed, 120 characters.
    pub title: String,
    /// `intro`, `recap` or `credits` when the title says so (a button offers to skip it).
    pub skip: Option<&'static str>,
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
    /// The video is converted to H.264 on the server (docs/specs/streaming.md §17): it costs CPU and
    /// the first picture may take longer.
    pub video_converted: bool,
    /// A picture of any moment can be had from `/preview/<n>.m4s` while the pointer is on the seek
    /// bar (§44). False where one picture would cost far more than it is worth: a file unpacked in
    /// sequence, or video the server converts.
    pub previews: bool,
    pub subtitles: Vec<StreamSubtitle>,
    /// Image subtitles (PGS, VobSub): pictures from `/pictures/{index}`, laid over the film by the
    /// player, since HLS carries text only.
    pub image_subtitles: Vec<StreamSubtitle>,
    pub chapters: Vec<StreamChapter>,
    pub release_name: String,
    /// What the place and the watched mark are kept under (`PUT /positions/{key}`): one key per
    /// film or episode when the name says which (§43), so every release of it shares them; per
    /// release otherwise. A keyed digest: it says nothing about the release.
    pub resume_key: String,
    /// This release's own digest, for what belongs to the release and not the film (subtitle
    /// timing, the picture shader); also the key places were kept under before §43.
    pub copy_key: String,
    pub duration_ms: u64,
    pub segments: usize,
    pub video_codec: String,
    pub width: u32,
    pub height: u32,
    /// Frames per second, when the file states it.
    pub frame_rate: Option<f64>,
    pub video_range: &'static str,
    pub audio: Vec<StreamAudio>,
    pub missing_articles: u64,
    pub unavailable_articles: u64,
    pub gap_bytes: u64,
    /// Frames of converted sound so far that are silence because the server lacks something to decode
    /// them (DTS frames that need the ADPCM or high frequency VQ table, docs/specs/streaming.md §26.5).
    /// Grows as segments are made; the player page says so. Frames lost to damage are not in it.
    pub silent_audio_frames: u64,
}

impl StreamReady {
    /// For the diagnostics: a track's name is free text from the file and often holds the title.
    fn without_names(mut self) -> Self {
        self.release_name.clear();
        self.copy_key.clear();
        self.audio.iter_mut().for_each(|a| a.name.clear());
        self.subtitles.iter_mut().for_each(|s| s.name.clear());
        self.chapters.iter_mut().for_each(|c| c.title.clear());
        self
    }
}

/// When a step began, in milliseconds since the stream was started.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamStep {
    pub phase: &'static str,
    pub at_ms: u64,
}

/// What the NZB lists.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamNzb {
    pub files: usize,
    pub articles: usize,
    pub encoded_bytes: u64,
}

/// What the media file is and how it is posted; known before it can play.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamFile {
    /// What its first bytes showed: `ebml`, `mp4`, `ts`, `avi` or `flv`.
    pub container: String,
    /// `file`, `split`, `rar`, `7z` or `zip`.
    pub packing: &'static str,
    /// Unpacked in sequence, so a seek reads its way there.
    pub compressed: bool,
    pub encrypted: bool,
    pub size: u64,
    /// The posted files it is read from (every RAR volume, every split piece).
    pub posted_files: usize,
}

/// What the check of the articles found, also on a stream it stopped.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamChecked {
    /// `ok`, `degraded` or `failed`.
    pub verdict: &'static str,
    pub missing: usize,
    pub sampled: usize,
    pub mbps: f64,
}

/// A provider as the stream sees it. Its last error stays with the AI API.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct StreamProvider {
    pub name: String,
    pub in_use: usize,
    pub max_connections: usize,
    /// `closed` (working), `open` (not asked for now) or `half_open` (trying again).
    pub breaker: &'static str,
    /// While open: milliseconds until it is tried again.
    pub retry_in_ms: Option<u64>,
    /// While a "try later" answer holds back new connections: milliseconds left.
    pub hold_ms: Option<u64>,
    pub dials_failed: u64,
}

/// How far a stream has come, on every answer (docs/specs/streaming.md §19). It names nothing.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamProgress {
    pub elapsed_ms: u64,
    /// When each step began; the last one is running unless the stream failed.
    pub timeline: Vec<StreamStep>,
    /// What the current step is doing.
    pub work: Option<Work>,
    /// Milliseconds since anything moved.
    pub quiet_ms: u64,
    /// Bytes taken from the media file so far.
    pub bytes_read: u64,
    pub nzb: Option<StreamNzb>,
    pub file: Option<StreamFile>,
    pub checked: Option<StreamChecked>,
    pub segments_built: u64,
    pub segments_failed: u64,
    pub segments_building: usize,
    /// How long the last segment took, queueing included; 0 before the first.
    pub last_build_ms: u64,
    pub providers: Vec<StreamProvider>,
    /// Where the articles come from: `all` are read from an offline copy on this server, `part` of
    /// them (the rest from Usenet) or `none`. Absent until the NZB is known. Looked at when the
    /// stream starts and again once it is ready.
    pub on_disk: Option<&'static str>,
    /// Articles the server is fetching right now, for every stream together.
    pub articles_in_flight: usize,
    /// The start used what an earlier one learned, so the speed is the one measured then.
    pub remembered: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamInfo {
    pub id: String,
    pub phase: &'static str,
    pub failure: Option<StreamFailure>,
    pub ready: Option<StreamReady>,
    /// The media file's name, once it is known.
    pub file_name: Option<String>,
    pub progress: StreamProgress,
    /// The NZB arrived, so it can be saved to the NZB Library.
    pub saveable: bool,
    /// The NZB Library entry holding this NZB, if it is saved.
    pub library_id: Option<i64>,
    /// That entry has a poster.
    pub library_poster: bool,
    /// A download was cut because the provider could not deliver part of the file.
    pub download_stopped: bool,
    /// The release was read, so its files can be listed (`GET /files`) and one of them played.
    pub browsable: bool,
    /// While browsing: why the file the user tried last did not play.
    pub notice: Option<StreamFailure>,
    /// The release is encrypted and waits for a password (`POST /stream/{id}/password`).
    pub unlockable: bool,
}

/// One file of a release as the page lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamEntry {
    pub id: usize,
    /// The path inside the release, `/` between folders.
    pub name: String,
    pub size: u64,
    /// `false` when the size is the encoded size of the file's articles, not the file's own.
    pub size_exact: bool,
    /// `video` (play it), `image` or `epub` (open it), `other` (listed only).
    pub kind: &'static str,
    /// Posted files it is made of (volumes of an archive, pieces of a split file).
    pub parts: usize,
    /// `file`, `split`, `rar`, `7z` or `zip`.
    pub packing: &'static str,
    pub encrypted: bool,
    /// For a video: the key its position is saved under (`PUT /positions/{key}`); empty otherwise.
    pub resume_key: String,
    /// For a video: marked watched.
    pub watched: bool,
    /// For a video: seconds to resume from, 0 if none.
    pub resume_seconds: i64,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StreamFiles {
    pub entries: Vec<StreamEntry>,
    /// The release holds more files than are listed.
    pub truncated: bool,
}

/// Why a file could not be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewError {
    /// The release has not been read yet.
    NotReady,
    /// No such file.
    Missing,
    /// The file is not what was asked for (not a picture, not a book).
    WrongKind,
    TooLarge,
    /// No provider has the file, or it came with parts missing.
    Incomplete,
    /// The file is damaged or built in a way this reader does not handle.
    Damaged,
    /// Took too long.
    Slow,
}

impl From<OpenError> for ViewError {
    fn from(e: OpenError) -> Self {
        match e {
            OpenError::Missing => ViewError::Missing,
            OpenError::Unavailable => ViewError::Incomplete,
        }
    }
}

impl From<EpubError> for ViewError {
    fn from(e: EpubError) -> Self {
        match e {
            EpubError::NotEpub | EpubError::NotPicture => ViewError::WrongKind,
            EpubError::TooLarge => ViewError::TooLarge,
            EpubError::Missing => ViewError::Missing,
            EpubError::Read => ViewError::Incomplete,
            EpubError::Unsupported(_) | EpubError::Corrupt(_) => ViewError::Damaged,
        }
    }
}

impl Session {
    /// Who started it (the principal's actor).
    pub fn owner(&self) -> &str {
        &self.owner
    }

    fn set(&self, p: Phase) {
        self.stamp(&p);
        *lock(&self.phase) = p;
    }

    /// Whether preparation ended in failure.
    pub fn is_failed(&self) -> bool {
        matches!(&*lock(&self.phase), Phase::Failed(_))
    }

    /// Everything the AI API shows about this session; `full` adds the per-file lists and the plan.
    pub fn diag(&self, full: bool) -> SessionDiag {
        let now = crate::now();
        let last_access = self.last_access.load(Ordering::Relaxed);
        let (failure, phase, plan_ms) = match &*lock(&self.phase) {
            Phase::Failed(f) => (
                Some(FailureDiag { code: f.code, message: f.message.clone(), detail: f.detail.clone() }),
                "failed",
                None,
            ),
            Phase::Ready(r) => {
                (None, "ready", Some((0..r.stream.segment_count()).filter_map(|n| r.stream.segment_ms(n)).collect()))
            }
            other => (None, other.name(), None),
        };
        // Outside the literal below: its lock guards live until it ends, and `info` takes the same locks.
        let ready = self.info().ready.map(StreamReady::without_names);
        let d = SessionDiag {
            id: self.id.clone(),
            owner: self.owner.clone(),
            indexer_id: self.indexer_id,
            remembered: self.remembered.load(Ordering::Relaxed),
            created_at: self.created,
            last_access_at: last_access,
            age_s: now.saturating_sub(self.created),
            idle_s: now.saturating_sub(last_access),
            phase,
            failure,
            timeline: lock(&self.timeline).clone(),
            work: self.progress.work(),
            bytes_read: self.progress.bytes_read(),
            quiet_ms: self.progress.quiet_ms(),
            nzb: lock(&self.nzb_summary).clone(),
            on_disk: *lock(&self.on_disk),
            release: lock(&self.release_summary).clone(),
            health: lock(&self.health_summary).clone(),
            ready,
            plan_ms,
            browse: lock(&self.contents).as_ref().map(|c| BrowseSummary::of(c, self.viewed.load(Ordering::Relaxed))),
            counters: Counters {
                segments_served: self.served.load(Ordering::Relaxed),
                build_failures: self.build_failures.load(Ordering::Relaxed),
                segment_cache_bytes: self.cache.bytes(),
                segment_cache_entries: self.cache.len(),
                segments_building: lock(&self.building).len(),
                last_build_ms: self.last_build_ms.load(Ordering::Relaxed),
                downloads: self.downloads.load(Ordering::Relaxed),
                download_stopped: self.download_stopped.load(Ordering::Relaxed),
                previews_served: self.previews.load(Ordering::Relaxed),
            },
        };
        if full { d } else { d.trimmed() }
    }

    fn progress(&self) -> StreamProgress {
        StreamProgress {
            elapsed_ms: u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
            timeline: lock(&self.timeline).iter().map(|t| StreamStep { phase: t.phase, at_ms: t.at_ms }).collect(),
            work: self.progress.work(),
            quiet_ms: self.progress.quiet_ms(),
            bytes_read: self.progress.bytes_read(),
            nzb: lock(&self.nzb_summary).as_ref().map(|n| StreamNzb {
                files: n.files,
                articles: n.segments,
                encoded_bytes: n.encoded_bytes,
            }),
            file: lock(&self.file).as_ref().map(|(_, f)| f.clone()),
            checked: lock(&self.health_summary).as_ref().map(|h| StreamChecked {
                verdict: h.verdict,
                missing: h.missing,
                sampled: h.sampled,
                mbps: h.mbps,
            }),
            segments_built: self.served.load(Ordering::Relaxed),
            segments_failed: self.build_failures.load(Ordering::Relaxed),
            segments_building: lock(&self.building).len(),
            last_build_ms: self.last_build_ms.load(Ordering::Relaxed),
            providers: Vec::new(),
            on_disk: *lock(&self.on_disk),
            articles_in_flight: 0,
            remembered: self.remembered.load(Ordering::Relaxed),
        }
    }

    pub fn touch(&self) {
        self.last_access.store(crate::now(), Ordering::Relaxed);
    }

    /// Somebody asked for it: a stop that waited for a download is off.
    fn resume(&self) {
        self.leaving.store(false, Ordering::Release);
        self.detached_at.store(0, Ordering::Release);
        self.touch();
    }

    /// What this start learned, once it is ready and met no gap.
    pub fn recall(&self) -> Option<Arc<Recall>> {
        lock(&self.recall).clone()
    }

    /// A typed password opened the release: saving the NZB from now on keeps it.
    fn adopt_password(&self, password: &Password) {
        let mut source = lock(&self.source);
        *source = source.as_ref().map(|o| {
            Arc::new(NzbSource {
                bytes: o.bytes.clone(),
                digest: o.digest,
                title: o.title.clone(),
                title_password: Some(password.clone()),
                indexer: o.indexer.clone(),
                files: o.files,
                posted_bytes: o.posted_bytes,
            })
        });
    }

    /// What the video's timeline is shifted by, in milliseconds (subtitle files are moved by it, §38).
    /// `None` until the stream is ready.
    pub fn shift_ms(&self) -> Option<u64> {
        self.ready().map(|r| r.stream.shift_ticks() / 90)
    }

    /// The NZB behind this stream, once it arrived.
    pub fn source(&self) -> Option<Arc<NzbSource>> {
        lock(&self.source).clone()
    }

    pub fn info(&self) -> StreamInfo {
        let saveable = lock(&self.source).is_some();
        let unlockable = lock(&self.locked).is_some() && self.typed.load(Ordering::Acquire) < MAX_TYPED;
        let file_name = lock(&self.file).as_ref().map(|(name, _)| name.clone());
        let compressed = self.compressed();
        let progress = self.progress();
        let phase = lock(&self.phase);
        let mut info = StreamInfo {
            id: self.id.clone(),
            phase: phase.name(),
            failure: None,
            ready: None,
            file_name,
            progress,
            saveable,
            library_id: None,
            library_poster: false,
            download_stopped: self.download_stopped.load(Ordering::Relaxed),
            browsable: false,
            notice: None,
            unlockable,
        };
        info.browsable = lock(&self.contents).is_some()
            && matches!(&*phase, Phase::Browsing(_) | Phase::Ready(_) | Phase::Failed(_));
        match &*phase {
            Phase::Browsing(notice) => info.notice = notice.clone(),
            Phase::Failed(f) => info.failure = Some(f.clone()),
            Phase::Ready(r) => {
                let v = r.stream.video().video.as_ref();
                let bitrate = r.file_bytes as f64 / (r.stream.duration_ms().max(1) as f64 / 1000.0) / 1_000_000.0;
                let h = lock(&r.health).clone();
                info.ready = Some(StreamReady {
                    health: StreamHealth {
                        verdict: if h.verdict == Verdict::Ok { "ok" } else { "degraded" },
                        missing: h.missing,
                        sampled: h.sampled,
                        mbps: h.mbps,
                        bitrate_mbps: bitrate,
                        // Some headroom: a stream that only just keeps up stalls on any hiccup.
                        slow: h.mbps > 0.0 && h.mbps < bitrate * 1.2,
                    },
                    subtitles: r
                        .subs
                        .iter()
                        .enumerate()
                        .map(|(index, t)| subtitle_info(index, t))
                        .chain(r.side.iter().enumerate().map(|(j, t)| side_info(r.subs.len().saturating_add(j), t)))
                        .collect(),
                    chapters: r.chapters.iter().map(stream_chapter).collect(),
                    image_subtitles: r.pictures.iter().enumerate().map(|(index, t)| subtitle_info(index, t)).collect(),
                    release_name: r.release_name.clone(),
                    resume_key: String::new(),
                    copy_key: String::new(),
                    duration_ms: r.stream.duration_ms(),
                    segments: r.stream.segment_count(),
                    video_codec: r.stream.video_entry().codec_string.clone(),
                    video_converted: r.stream.converted(),
                    previews: previews_offered(r, compressed),
                    width: v.map_or(0, |v| v.width),
                    height: v.map_or(0, |v| v.height),
                    frame_rate: r
                        .stream
                        .video()
                        .default_duration_ns
                        .filter(|ns| *ns > 0)
                        .map(|ns| 1_000_000_000.0 / ns as f64),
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
                            sample_rate: a.track.audio.as_ref().map_or(0, |x| x.sample_rate as u32),
                            default: a.track.default,
                            converted_from: r.stream.converted_from(index),
                        })
                        .collect(),
                    silent_audio_frames: r.stream.conversion_stats().1,
                    missing_articles: r.gaps.iter().map(|g| g.missing_articles.load(Ordering::Relaxed)).sum(),
                    unavailable_articles: r.gaps.iter().map(|g| g.unavailable_articles.load(Ordering::Relaxed)).sum(),
                    gap_bytes: r.gaps.iter().map(|g| g.bytes.load(Ordering::Relaxed)).sum(),
                });
            }
            _ => {}
        }
        info
    }

    /// The release's files for the page, or `None` until it is read.
    pub fn files(&self) -> Option<StreamFiles> {
        let contents = lock(&self.contents).clone()?;
        Some(StreamFiles {
            entries: contents
                .entries
                .iter()
                .take(crate::vfs::contents::MAX_LISTED)
                .enumerate()
                .map(|(id, e)| StreamEntry {
                    id,
                    name: e.name.clone(),
                    size: e.size,
                    size_exact: e.exact,
                    kind: e.class.name(),
                    parts: e.parts,
                    packing: e.packed.packing.name(),
                    encrypted: e.packed.encrypted,
                    resume_key: String::new(),
                    watched: false,
                    resume_seconds: 0,
                })
                .collect(),
            truncated: contents.truncated || contents.len() > crate::vfs::contents::MAX_LISTED,
        })
    }

    fn contents(&self) -> Result<Arc<Contents>, ViewError> {
        lock(&self.contents).clone().ok_or(ViewError::NotReady)
    }

    /// Entry `id` of class `class`, opened for reading.
    async fn opened(
        &self,
        id: usize,
        class: Class,
        limit: u64,
        compressed_limit: u64,
    ) -> Result<crate::vfs::contents::Opened, ViewError> {
        let contents = self.contents()?;
        let entry = contents.get(id).ok_or(ViewError::Missing)?;
        if entry.class != class {
            return Err(ViewError::WrongKind);
        }
        if entry.size > limit || (entry.packed.compressed && entry.size > compressed_limit) {
            return Err(ViewError::TooLarge);
        }
        let opened = contents.open(id).await?;
        // A file not looked into has its real size only now.
        if opened.reader.len() > limit || (entry.packed.compressed && opened.reader.len() > compressed_limit) {
            return Err(ViewError::TooLarge);
        }
        self.touch();
        Ok(opened)
    }

    /// The picture `id`, whole. A picture with a part missing is never handed out.
    pub async fn image(&self, id: usize) -> Result<(Vec<u8>, Image), ViewError> {
        let _permit = VIEWS.acquire().await.map_err(|_| ViewError::Slow)?;
        let opened = self.opened(id, Class::Image, MAX_IMAGE, MAX_IMAGE).await?;
        let before = opened.gap_bytes();
        let mut bytes = vec![0u8; usize::try_from(opened.reader.len()).map_err(|_| ViewError::TooLarge)?];
        let read = tokio::time::timeout(VIEW_LIMIT, opened.reader.read_at(0, &mut bytes))
            .await
            .map_err(|_| ViewError::Slow)?
            .map_err(|_| ViewError::Damaged)?;
        if read != bytes.len() || opened.gap_bytes() != before {
            return Err(ViewError::Incomplete);
        }
        let kind = crate::vfs::detect::sniff_image(&bytes).ok_or(ViewError::WrongKind)?;
        self.viewed.fetch_add(1, Ordering::Relaxed);
        Ok((bytes, kind))
    }

    /// The book `id`, opened once and kept for its chapters.
    async fn book(&self, id: usize) -> Result<Arc<Epub>, ViewError> {
        if let Some((_, b)) = lock(&self.books).iter().find(|(i, _)| *i == id) {
            return Ok(Arc::clone(b));
        }
        let opened = self.opened(id, Class::Epub, MAX_BOOK, MAX_BOOK_COMPRESSED).await?;
        let epub = tokio::time::timeout(VIEW_LIMIT, Epub::open(opened.reader)).await.map_err(|_| ViewError::Slow)??;
        let epub = Arc::new(epub);
        let mut books = lock(&self.books);
        if books.len() >= MAX_BOOKS {
            books.remove(0);
        }
        books.push((id, Arc::clone(&epub)));
        Ok(epub)
    }

    pub async fn book_info(&self, id: usize) -> Result<EpubInfo, ViewError> {
        let _permit = VIEWS.acquire().await.map_err(|_| ViewError::Slow)?;
        Ok(self.book(id).await?.info())
    }

    pub async fn book_chapter(&self, id: usize, n: usize) -> Result<EpubChapter, ViewError> {
        let _permit = VIEWS.acquire().await.map_err(|_| ViewError::Slow)?;
        let book = self.book(id).await?;
        let chapter = tokio::time::timeout(VIEW_LIMIT, book.chapter(n)).await.map_err(|_| ViewError::Slow)??;
        self.viewed.fetch_add(1, Ordering::Relaxed);
        Ok(chapter)
    }

    pub async fn book_picture(&self, id: usize, r: usize) -> Result<(Vec<u8>, Image), ViewError> {
        let _permit = VIEWS.acquire().await.map_err(|_| ViewError::Slow)?;
        let book = self.book(id).await?;
        let picture = tokio::time::timeout(VIEW_LIMIT, book.picture(r)).await.map_err(|_| ViewError::Slow)??;
        self.viewed.fetch_add(1, Ordering::Relaxed);
        Ok(picture)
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
            .chain(r.side.iter().enumerate().map(|(j, t)| {
                let k = r.subs.len().saturating_add(j);
                playlist::SubRendition {
                    name: t.name.clone(),
                    language: t.language.clone(),
                    default: false,
                    forced: t.forced,
                    uri: format!("subs/{k}.m3u8"),
                }
            }))
            .collect();
        let subs = playlist::distinct_renditions(subs);
        Some(playlist::master_playlist(&playlist::variant_for(&r.stream, r.file_bytes, audio), audio, &subs))
    }

    /// The playlist of subtitle track `k`, one document per video segment.
    pub fn subtitle_playlist(&self, k: usize) -> Option<String> {
        let r = self.ready()?;
        let durations: Vec<u64> = (0..r.stream.segment_count()).filter_map(|n| r.stream.segment_ms(n)).collect();
        (k < r.subs.len().saturating_add(r.side.len())).then(|| playlist::subtitle_playlist(&durations, k))
    }

    /// Subtitle track `k` over segment `n` as a WebVTT document, or `Err` if it cannot be had in
    /// time. `None` if there is no such thing.
    pub async fn subtitle_segment(&self, k: usize, n: usize) -> Option<Result<String, ()>> {
        let r = self.ready()?;
        if n >= r.stream.segment_count() {
            return None;
        }
        if k >= r.subs.len() {
            // A subtitle file: its cues are in memory, nothing is read.
            let side = r.side.get(k.saturating_sub(r.subs.len()))?;
            let from: u64 = (0..n).filter_map(|i| r.stream.segment_ms(i)).sum();
            let to = if n.saturating_add(1) >= r.stream.segment_count() {
                u64::MAX
            } else {
                from.saturating_add(r.stream.segment_ms(n)?)
            };
            let from = if n == 0 { 0 } else { from };
            return Some(Ok(subfile::to_webvtt(&side.cues, from, to, r.stream.shift_ticks() / 90)));
        }
        let track = r.subs.get(k)?;
        let built = in_time(SUBTITLE_LIMIT, async {
            // The video is usually on its way through the same clusters: reading them here too
            // would fetch them twice.
            let began = Instant::now();
            while !r.stream.subtitle_ready(n) && began.elapsed() < VIDEO_HEAD_START {
                tokio::time::sleep(SUBTITLE_POLL).await;
            }
            // Reading them counts as a build.
            let _permit = if r.stream.subtitle_ready(n) {
                None
            } else {
                Some(BUILDS.acquire().await.map_err(|e| e.to_string())?)
            };
            r.stream.subtitle_segment(track, n).await.map_err(|e| e.to_string())
        });
        Some(built.await.map_err(|error| {
            tracing::warn!(session = %self.id, track = k, segment = n, error, "subtitle segment left out");
        }))
    }

    /// Image subtitle track `k` over the segment that plays at `at_ms`. `None` if there is no
    /// such track or time.
    pub async fn picture_segment(&self, k: usize, at_ms: u64) -> Option<PictureSegment> {
        let r = self.ready()?;
        let track = r.pictures.get(k)?;
        let mut from_ms = 0u64;
        let mut found = None;
        for n in 0..r.stream.segment_count() {
            let ms = r.stream.segment_ms(n)?;
            let to_ms = from_ms.saturating_add(ms);
            if at_ms < to_ms {
                found = Some((n, to_ms));
                break;
            }
            from_ms = to_ms;
        }
        let (n, to_ms) = found?;
        let built = in_time(SUBTITLE_LIMIT, async {
            // As for text: the video is usually reading the same clusters right now.
            let began = Instant::now();
            while !r.stream.subtitle_ready(n) && began.elapsed() < VIDEO_HEAD_START {
                tokio::time::sleep(SUBTITLE_POLL).await;
            }
            let _permit = if r.stream.subtitle_ready(n) {
                None
            } else {
                Some(BUILDS.acquire().await.map_err(|e| e.to_string())?)
            };
            r.stream.image_segment(track, n).await.map_err(|e| e.to_string())
        });
        let cues = built.await.map_err(|error| {
            tracing::warn!(session = %self.id, track = k, segment = n, error, "image subtitle segment left out");
        });
        Some(PictureSegment { from_ms, to_ms, cues })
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
    pub async fn segment(&self, n: usize, audio: Option<usize>) -> Option<Result<Arc<Vec<u8>>, SegmentError>> {
        let r = self.ready()?;
        if n >= r.stream.segment_count() || audio.is_some_and(|a| a >= r.stream.audio().len()) {
            return Some(Err(SegmentError::Missing));
        }
        // The player is somewhere else now: what was fetched for the old place gives way.
        lock(&self.ahead).retain(|a| a.segments.contains(&n));
        let row = lock(&self.row).asked(n);
        let key = format!("{n}/{}", audio.map_or(-1, |a| a as i64));
        let hit = self.cache.get(&key);
        // After a seek the line belongs to the segment the viewer waits for, and to the next, until each
        // is there; from then on the player has some seconds in hand.
        let filling = row > 1 || hit.is_some();
        if filling {
            self.fetch_ahead(&r, n, row);
        }
        if let Some(hit) = hit {
            return Some(Ok(hit));
        }
        let building = Building::join(self, &key);
        let built = building
            .cell
            .get_or_init(|| async {
                let began = Instant::now();
                let Ok(_permit) = BUILDS.acquire().await else { return Err(()) };
                match r.stream.segment(n, audio).await {
                    Ok(bytes) => {
                        let bytes = Arc::new(bytes);
                        self.cache.insert(&key, Arc::clone(&bytes), bytes.len());
                        self.served.fetch_add(1, Ordering::Relaxed);
                        let ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
                        self.last_build_ms.store(ms, Ordering::Relaxed);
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
        drop(building);
        if !filling && built.is_ok() {
            self.fetch_ahead(&r, n, row);
        }
        Some(built.map_err(|()| SegmentError::Failed))
    }

    /// Fetches what follows segment `n`, which the player has now: it asks for the next one at once
    /// while it fills its buffer. One segment after a seek, twice as many with each one in a `row`. Only
    /// the articles are fetched; the segment is built when asked for.
    fn fetch_ahead(&self, r: &Arc<Ready>, n: usize, row: u32) {
        let most = n.saturating_add(1usize.checked_shl(row.min(16)).unwrap_or(1));
        let mut to = n;
        let mut bytes = 0u64;
        while let Some((_, len)) = r.stream.span(to.saturating_add(1)).filter(|_| to < most) {
            bytes = bytes.saturating_add(len);
            if to > n && bytes > AHEAD_BYTES {
                break;
            }
            to = to.saturating_add(1);
        }
        let mut ahead = lock(&self.ahead);
        if to == n || self.ended.load(Ordering::Relaxed) {
            return;
        }
        let before = std::mem::take(&mut *ahead);
        ahead.push(warm_segments(r, n.saturating_add(1), to, before));
    }

    /// Whether the player has not asked for anything yet, and nobody has said where it will start.
    pub fn start_unknown(&self) -> bool {
        !self.expected.load(Ordering::Relaxed) && self.served.load(Ordering::Relaxed) == 0
    }

    /// The player will probably start at `at_ms`: fetches the segment there before it asks. Once per
    /// stream, and only until it has asked for something.
    pub fn expect_at(&self, at_ms: u64) {
        let Some(r) = self.ready().filter(|_| self.start_unknown()) else { return };
        self.expected.store(true, Ordering::Relaxed);
        let mut start = 0u64;
        let at = (0..r.stream.segment_count()).find(|n| {
            start = start.saturating_add(r.stream.segment_ms(*n).unwrap_or(0));
            at_ms < start
        });
        if let Some(n) = at {
            lock(&self.ahead).push(warm_segments(&r, n, n, Vec::new()));
        }
    }
}

/// Fetches the articles of segments `from..=to` behind the player's own reads. `before` is what this
/// replaces: it is let go once the new job has joined what they share.
fn warm_segments(r: &Arc<Ready>, from: usize, to: usize, before: Vec<Ahead>) -> Ahead {
    let stream = Arc::clone(&r.stream);
    let work = aside(async move {
        let mut warm = std::pin::pin!(stream.warm(from, to));
        let done = std::future::poll_fn(|cx| std::task::Poll::Ready(warm.as_mut().poll(cx).is_ready())).await;
        drop(before);
        if !done {
            warm.await;
        }
    });
    Ahead { segments: from..=to, job: tokio::spawn(crate::panics::catch_async(work)).abort_handle() }
}

/// Whether a seek preview is offered (§44): the file must be readable at any place without
/// disturbing whoever reads it in sequence, and the picture must not need converting.
fn previews_offered(r: &Ready, compressed: bool) -> bool {
    r.stream.previews() && !compressed && r.media.own_reader().is_none()
}

impl Session {
    /// Whether the media file is unpacked in sequence.
    fn compressed(&self) -> bool {
        lock(&self.file).as_ref().is_some_and(|(_, f)| f.compressed)
    }

    /// The picture segment `n` starts with, for a seek preview (§44): a media segment of that one
    /// keyframe. Read beside the film ([`aside`]), never kept in the segment cache, and not counted
    /// as a served segment. `Missing` also where previews are not offered.
    pub async fn preview(&self, n: usize) -> Option<Result<Vec<u8>, SegmentError>> {
        let r = self.ready()?;
        if n >= r.stream.segment_count() || !previews_offered(&r, self.compressed()) {
            return Some(Err(SegmentError::Missing));
        }
        let work = async {
            let _permit = PREVIEWS.acquire().await.map_err(|_| "closed".to_owned())?;
            aside(r.stream.preview(n)).await.map_err(|e| e.to_string())
        };
        Some(match in_time(PREVIEW_LIMIT, work).await {
            Ok(bytes) => {
                self.previews.fetch_add(1, Ordering::Relaxed);
                Ok(bytes)
            }
            Err(error) => {
                tracing::debug!(session = %self.id, segment = n, error, "seek preview failed");
                Err(SegmentError::Failed)
            }
        })
    }
}

/// `work`'s result, or an error once `limit` has passed.
async fn in_time<T>(limit: Duration, work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(limit, work).await.unwrap_or_else(|_| Err("timed out".to_owned()))
}

/// One download of a stream's media file (docs/specs/streaming.md §20). While it lives the session
/// outlives a stop by its user.
pub struct Download {
    session: Arc<Session>,
    media: Arc<dyn ReadAt>,
    gaps: Vec<Arc<Gaps>>,
    gap_bytes: u64,
    /// The file's name inside the release, and its container.
    pub file_name: String,
    pub container: String,
}

/// Why a typed password was not tried.
#[derive(Debug, PartialEq, Eq)]
pub enum UnlockError {
    /// The stream is not waiting for one.
    NotLocked,
    /// Enough guesses for one stream: each costs a key derivation on the server.
    TooManyTries,
    Limit(CreateError),
}

/// Most passwords typed for one stream.
const MAX_TYPED: u32 = 10;

/// Why a file of the release cannot be downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileDownloadError {
    /// The release has not been read yet.
    NotReady,
    Missing,
    /// No provider has its first article.
    Unavailable,
    /// The session allows no more at a time.
    Limit,
}

/// Why a download was not started or could not go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadError {
    /// The session allows no more at a time.
    Limit,
    /// The file has a part nobody can deliver.
    Gap,
    /// The source is damaged.
    Failed,
    /// The session ended for good.
    Ended,
}

fn gap_bytes(gaps: &[Arc<Gaps>]) -> u64 {
    gaps.iter().map(|g| g.bytes.load(Ordering::Relaxed)).sum()
}

impl Session {
    /// A download of the media file, once the stream is ready. Holding it is holding a slot.
    pub fn download(self: &Arc<Self>) -> Option<Result<Download, DownloadError>> {
        let r = self.ready()?;
        if !self.take_download_slot() {
            return Some(Err(DownloadError::Limit));
        }
        let (file_name, container) =
            lock(&self.file).as_ref().map(|(name, f)| (name.clone(), f.container.clone())).unwrap_or_default();
        Some(Ok(Download {
            session: Arc::clone(self),
            media: r.media.own_reader().unwrap_or_else(|| Arc::clone(&r.media)),
            gap_bytes: gap_bytes(&r.gaps),
            gaps: r.gaps.clone(),
            file_name,
            container,
        }))
    }

    fn take_download_slot(&self) -> bool {
        self.downloads
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < MAX_DOWNLOADS).then_some(n.saturating_add(1)))
            .is_ok()
    }

    /// A download of file `id` of the release as it is posted, whether or not it can be played.
    pub async fn download_file(self: &Arc<Self>, id: usize) -> Result<Download, FileDownloadError> {
        let contents = lock(&self.contents).clone().ok_or(FileDownloadError::NotReady)?;
        let name = contents.entries.get(id).ok_or(FileDownloadError::Missing)?.name.clone();
        let opened = contents.open(id).await.map_err(|e| match e {
            OpenError::Missing => FileDownloadError::Missing,
            OpenError::Unavailable => FileDownloadError::Unavailable,
        })?;
        if !self.take_download_slot() {
            return Err(FileDownloadError::Limit);
        }
        let media = opened.reader.own_reader().unwrap_or_else(|| Arc::clone(&opened.reader));
        Ok(Download {
            session: Arc::clone(self),
            media,
            gap_bytes: gap_bytes(&opened.gaps),
            gaps: opened.gaps,
            file_name: name,
            container: String::new(),
        })
    }
}

impl Download {
    pub fn len(&self) -> u64 {
        self.media.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fills `buf` from `off`. Bytes the provider could not deliver are never handed out as a
    /// film: they end the download, which the browser then reports as failed.
    pub async fn read(&self, off: u64, buf: &mut [u8]) -> Result<usize, DownloadError> {
        if self.session.ended.load(Ordering::Relaxed) {
            return Err(DownloadError::Ended);
        }
        let read = self.media.read_at(off, buf).await.map_err(|e| {
            tracing::warn!(session = %self.session.id, error = %e, "a download read failed");
            DownloadError::Failed
        })?;
        if gap_bytes(&self.gaps) != self.gap_bytes {
            self.session.download_stopped.store(true, Ordering::Relaxed);
            tracing::warn!(session = %self.session.id, off, "a download stopped at a gap in the file");
            return Err(DownloadError::Gap);
        }
        self.session.touch();
        Ok(read)
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let s = &self.session;
        // The last download of a stopped session: the next reap takes it.
        if s.downloads.fetch_sub(1, Ordering::AcqRel) == 1 && s.leaving.load(Ordering::Acquire) {
            s.last_access.store(0, Ordering::Relaxed);
        }
    }
}

/// Why a segment was not served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentError {
    /// The stream has no such segment or audio track.
    Missing,
    /// Building it failed (a provider, a missing article, a damaged file); trying again may work.
    Failed,
}

pub struct Sessions<D: Dialer> {
    fetcher: Arc<Fetcher<D>>,
    convert_video: AtomicBool,
    limits: std::sync::RwLock<Limits>,
    readahead: u32,
    map: Mutex<HashMap<String, Arc<Session>>>,
    history: Arc<History>,
}

impl<D: Dialer> Sessions<D> {
    /// `history` receives every session that ends; it can outlive this registry.
    pub fn new(fetcher: Arc<Fetcher<D>>, limits: Limits, readahead: u32, history: Arc<History>) -> Arc<Self> {
        Arc::new(Sessions {
            fetcher,
            limits: std::sync::RwLock::new(limits),
            readahead,
            convert_video: AtomicBool::new(true),
            map: Mutex::new(HashMap::new()),
            history,
        })
    }

    /// The limits in force now.
    pub fn limits(&self) -> Limits {
        *self.limits.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Changes the limits for what starts and is reaped from now on; running streams are not cut.
    pub fn set_limits(&self, limits: Limits) {
        *self.limits.write().unwrap_or_else(std::sync::PoisonError::into_inner) = limits;
    }

    /// Caps what is downloaded from the providers, in bytes per second (0 = no cap).
    pub fn set_download_limit(&self, bytes_per_second: u64) {
        self.fetcher.throttle.set_rate(bytes_per_second);
    }

    /// Whether streams started from now on convert MPEG-4 part 2 video (docs/specs/streaming.md §17.4).
    pub fn set_convert_video(&self, on: bool) {
        self.convert_video.store(on, Ordering::Relaxed);
    }

    /// The providers' pools and the fetcher's counters.
    pub fn fetch_snapshot(&self) -> FetchSnapshot {
        self.fetcher.snapshot()
    }

    /// The running sessions, newest first, as the AI API lists them.
    pub fn diagnostics(&self) -> Vec<SessionDiag> {
        let mut all: Vec<Arc<Session>> = lock(&self.map).values().cloned().collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.created));
        all.iter().map(|s| s.diag(false)).collect()
    }

    /// One running session in full.
    pub fn diagnose(&self, id: &str) -> Option<SessionDiag> {
        lock(&self.map).get(id).cloned().map(|s| s.diag(true))
    }

    /// Records an ended session and stops its work.
    fn retire(&self, s: &Arc<Session>, by: &'static str) {
        self.history.push(s.diag(true), by);
        stop(s);
    }

    /// Starts preparing the release `key` for `owner`, or returns the one already running.
    /// `nzb` fetches the NZB; it runs inside the session so the caller does not wait for it.
    pub fn create<F, T>(
        self: &Arc<Self>,
        owner: &str,
        indexer_id: i64,
        key: &str,
        nzb: F,
    ) -> Result<Arc<Session>, CreateError>
    where
        F: Future<Output = Result<T, StreamFailure>> + Send + 'static,
        T: Into<Fetched> + Send + 'static,
    {
        let mut map = lock(&self.map);
        if let Some(existing) = map.values().find(|s| s.owner == owner && s.key == key).cloned() {
            if !existing.is_failed() {
                existing.resume();
                return Ok(existing);
            }
            // A failed one is not handed out again: after fixing a provider or an indexer the same
            // release must start afresh.
            map.remove(&existing.id);
            self.retire(&existing, "retried");
        }
        // A stream whose page was left is the user's no longer: starting another frees it at once,
        // rather than making them wait out the grace period.
        let left: Vec<String> = map
            .values()
            .filter(|s| s.owner == owner && s.detached_at.load(Ordering::Acquire) != 0)
            .map(|s| s.id.clone())
            .collect();
        for id in left {
            if let Some(gone) = map.remove(&id) {
                self.retire(&gone, "replaced");
            }
        }
        // A failed session holds nothing, so it does not count toward the limits. One that only
        // finishes its downloads is the user's no longer, but it still loads the server.
        let live = |s: &&Arc<Session>| !s.is_failed();
        let kept = |s: &&Arc<Session>| !s.leaving.load(Ordering::Acquire);
        if map.values().filter(live).filter(kept).filter(|s| s.owner == owner).count() >= self.limits().per_user {
            return Err(CreateError::UserLimit);
        }
        if map.values().filter(live).count() >= self.limits().total {
            return Err(CreateError::TotalLimit);
        }
        let now = crate::now();
        let session = Arc::new(Session {
            id: crate::secrets::random_token(),
            owner: owner.to_owned(),
            key: key.to_owned(),
            created: now,
            last_access: AtomicI64::new(now),
            detached_at: AtomicI64::new(0),
            phase: Mutex::new(Phase::FetchingNzb),
            cache: ByteLru::new(self.limits().segment_cache),
            building: Mutex::new(HashMap::new()),
            ahead: Mutex::new(Vec::new()),
            row: Mutex::default(),
            worker: Mutex::new(None),
            served: AtomicU64::new(0),
            build_failures: AtomicU64::new(0),
            indexer_id,
            started: Instant::now(),
            timeline: Mutex::new(vec![PhaseStamp { phase: "fetching_nzb", at_ms: 0 }]),
            nzb_summary: Mutex::new(None),
            on_disk: Mutex::new(None),
            release_summary: Mutex::new(None),
            health_summary: Mutex::new(None),
            late: Mutex::new(None),
            source: Mutex::new(None),
            progress: Arc::new(Progress::default()),
            file: Mutex::new(None),
            last_build_ms: AtomicU64::new(0),
            downloads: AtomicUsize::new(0),
            leaving: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            download_stopped: AtomicBool::new(false),
            remembered: AtomicBool::new(false),
            recall: Mutex::new(None),
            contents: Mutex::new(None),
            books: Mutex::new(Vec::new()),
            viewed: AtomicU64::new(0),
            locked: Mutex::new(None),
            typed: AtomicU32::new(0),
            previews: AtomicU64::new(0),
            expected: AtomicBool::new(false),
        });
        map.insert(session.id.clone(), Arc::clone(&session));
        drop(map);
        self.start(&session, nzb);
        Ok(session)
    }

    /// Runs the preparation of `session` in the background.
    fn start<F, T>(self: &Arc<Self>, session: &Arc<Session>, nzb: F)
    where
        F: Future<Output = Result<T, StreamFailure>> + Send + 'static,
        T: Into<Fetched> + Send + 'static,
    {
        let fetcher = Arc::clone(&self.fetcher);
        let readahead = self.readahead;
        let worker = Arc::clone(session);
        let opts = OpenOptions { convert_video: self.convert_video.load(Ordering::Relaxed) };
        // Caught here: a task does not inherit the request's catch, and the panic hook would exit.
        let job =
            tokio::spawn(crate::panics::catch_async(
                async move { prepare(&worker, &fetcher, readahead, nzb, opts).await },
            ));
        *lock(&session.worker) = Some(job.abort_handle());
        // A panic in the job fails this session only.
        let watched = Arc::clone(session);
        tokio::spawn(async move {
            if matches!(job.await, Ok(None)) {
                tracing::error!(session = %watched.id, "stream preparation panicked");
                watched.set(Phase::Failed(
                    StreamFailure::new("internal", "Something went wrong preparing the stream.")
                        .with_detail("the preparation task panicked"),
                ));
            }
        });
    }

    /// The session `id`, if it belongs to `owner`.
    /// Who owns session `id`; for a cast link, which names no user.
    pub fn owner_of(&self, id: &str) -> Option<String> {
        lock(&self.map).get(id).map(|s| s.owner.clone())
    }

    pub fn get(&self, id: &str, owner: &str) -> Option<Arc<Session>> {
        let s = lock(&self.map).get(id).filter(|s| s.owner == owner).cloned()?;
        s.resume();
        Some(s)
    }

    /// Stops a session at once, or with its last download: a page that is left must not break what
    /// the browser shows as running.
    pub fn remove(&self, id: &str, owner: &str) -> bool {
        let removed = {
            let mut map = lock(&self.map);
            let Some(s) = map.get(id).filter(|s| s.owner == owner) else { return false };
            s.leaving.store(true, Ordering::Release);
            if s.downloads.load(Ordering::Acquire) > 0 {
                return true;
            }
            map.remove(id)
        };
        match removed {
            Some(s) => {
                self.retire(&s, "stopped");
                true
            }
            None => false,
        }
    }

    /// The page of session `id` is gone (closed, reloaded, sent to the background): the stream lives
    /// on for the grace period, so the same user can come back to it by its id, and ends then.
    /// Anything that asks for it again, the page included, takes this back. A stop that is meant
    /// (leaving by navigation) is [`Self::remove`], which frees it at once.
    pub fn detach(&self, id: &str, owner: &str) -> bool {
        let map = lock(&self.map);
        let Some(s) = map.get(id).filter(|s| s.owner == owner) else { return false };
        // The first report counts: a second one must not push the end further out.
        let _ = s.detached_at.compare_exchange(0, crate::now().max(1), Ordering::AcqRel, Ordering::Acquire);
        true
    }

    /// Drops sessions nobody has asked about for the idle time, and those whose page is gone for the
    /// grace period.
    pub fn reap(&self) -> usize {
        let now = crate::now();
        let idle = i64::try_from(self.limits().idle.as_secs()).unwrap_or(i64::MAX);
        let grace = i64::try_from(self.limits().detach_grace.as_secs()).unwrap_or(i64::MAX);
        let dead: Vec<Arc<Session>> = {
            let mut map = lock(&self.map);
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, s)| {
                    let last = s.last_access.load(Ordering::Relaxed);
                    let detached = s.detached_at.load(Ordering::Acquire);
                    now.saturating_sub(last) >= idle
                        // Someone else still asking (a cast link) keeps it: `last` moves with them.
                        || (detached != 0 && now.saturating_sub(last.max(detached)) >= grace)
                })
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| map.remove(id)).collect()
        };
        for s in &dead {
            let left = s.detached_at.load(Ordering::Acquire) != 0;
            self.retire(s, if left { "left" } else { "idle" });
        }
        dead.len()
    }

    /// Stops every session of `owner`, downloads included: they may no longer use predatarr, or not
    /// under this name. Names compare as users do, without regard to case.
    pub fn stop_owner(&self, owner: &str) {
        let theirs: Vec<Arc<Session>> = {
            let mut map = lock(&self.map);
            let ids: Vec<String> =
                map.values().filter(|s| s.owner.eq_ignore_ascii_case(owner)).map(|s| s.id.clone()).collect();
            ids.iter().filter_map(|id| map.remove(id)).collect()
        };
        for s in &theirs {
            self.retire(s, "access_ended");
        }
    }

    /// Stops and forgets every session; `by` is why, for the history.
    pub fn stop_all(&self, by: &'static str) {
        let all: Vec<Arc<Session>> = lock(&self.map).drain().map(|(_, s)| s).collect();
        for s in &all {
            self.retire(s, by);
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.map).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Runs [`Self::reap`] every 15 seconds for as long as the registry lives, and closes idle
    /// connections.
    pub fn spawn_reaper(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(15));
            loop {
                tick.tick().await;
                let Some(me) = weak.upgrade() else { return };
                me.reap();
                me.fetcher.reap();
            }
        });
    }
}

/// Why a video of the list could not be started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayError {
    /// The session is not showing its files.
    NotBrowsing,
    Missing,
    /// The file is not a video the player opens.
    NotVideo,
}

/// Why a session could not go back to its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowseError {
    /// The release was not read, or it is being opened right now.
    NotSettled,
    Limit(CreateError),
}

impl<D: Dialer> Sessions<D> {
    /// Starts opening the video `id` of a session that shows its files.
    pub fn play(self: &Arc<Self>, s: &Arc<Session>, id: usize) -> Result<(), PlayError> {
        let contents = lock(&s.contents).clone().ok_or(PlayError::NotBrowsing)?;
        let entry = contents.get(id).ok_or(PlayError::Missing)?;
        if entry.class != crate::vfs::contents::Class::Video {
            return Err(PlayError::NotVideo);
        }
        let release = release::playable(&contents, id).ok_or(PlayError::NotVideo)?;
        if !s.leave_browsing(Phase::Checking) {
            return Err(PlayError::NotBrowsing);
        }
        *lock(&s.recall) = None;
        let fetcher = Arc::clone(&self.fetcher);
        let opts = OpenOptions { convert_video: self.convert_video.load(Ordering::Relaxed) };
        let worker = Arc::clone(s);
        let job = tokio::spawn(crate::panics::catch_async(async move {
            match open_release(&worker, &fetcher, release, Arc::default(), &opts, false).await {
                Opening::Ready => {}
                Opening::Stopped(f) | Opening::Failed(f) => {
                    *lock(&worker.file) = None;
                    worker.progress.enter(Stage::Idle, 0);
                    worker.set(Phase::Browsing(Some(f)));
                }
            }
        }));
        if let Some(old) = lock(&s.worker).replace(job.abort_handle()) {
            old.abort();
        }
        let watched = Arc::clone(s);
        tokio::spawn(async move {
            if matches!(job.await, Ok(None)) {
                tracing::error!(session = %watched.id, "opening a file panicked");
                watched.set(Phase::Browsing(Some(
                    StreamFailure::new("internal", "Something went wrong opening the file.")
                        .with_detail("the opening task panicked"),
                )));
            }
        });
        Ok(())
    }

    /// Takes a stream that is ready, failed or already listing back to the list of its files.
    /// A failed stream holds nothing and counts toward no limit: whether `s` may go live again.
    fn room_for(&self, s: &Session) -> Result<(), CreateError> {
        let map = lock(&self.map);
        let live = |o: &&Arc<Session>| !o.is_failed() && o.id != s.id;
        let kept = |o: &&Arc<Session>| !o.leaving.load(Ordering::Acquire);
        if map.values().filter(live).filter(kept).filter(|o| o.owner == s.owner).count() >= self.limits().per_user {
            return Err(CreateError::UserLimit);
        }
        if map.values().filter(live).count() >= self.limits().total {
            return Err(CreateError::TotalLimit);
        }
        Ok(())
    }

    /// Prepares an encrypted release again with a password typed by its owner. It replaces what
    /// the indexer offered, which has already failed. `keep` and `store` hand what this start
    /// learned and a password that worked to the NZB's library entry, if it has one.
    pub fn unlock(
        self: &Arc<Self>,
        s: &Arc<Session>,
        password: Password,
        keep: Option<Keep>,
        store: Option<StorePassword>,
    ) -> Result<(), UnlockError> {
        if lock(&s.locked).is_none() {
            return Err(UnlockError::NotLocked);
        }
        if s.typed.load(Ordering::Acquire) >= MAX_TYPED {
            return Err(UnlockError::TooManyTries);
        }
        self.room_for(s).map_err(UnlockError::Limit)?;
        // Only one try gets the NZB: another waits for this one's answer.
        let Some(mut nzb) = lock(&s.locked).take() else { return Err(UnlockError::NotLocked) };
        if !s.leave_failed(Phase::Probing) {
            return Err(UnlockError::NotLocked);
        }
        s.typed.fetch_add(1, Ordering::AcqRel);
        nzb.passwords = vec![password.clone()];
        let unlocked = Some(Unlocked { password, store });
        let source = s.source();
        self.start(s, async move { Ok::<_, StreamFailure>(Fetched { nzb, source, recall: None, keep, unlocked }) });
        Ok(())
    }

    pub fn browse(&self, s: &Arc<Session>) -> Result<(), BrowseError> {
        if lock(&s.contents).is_none() {
            return Err(BrowseError::NotSettled);
        }
        if s.is_failed() {
            self.room_for(s).map_err(BrowseError::Limit)?;
        }
        if !s.back_to_browsing() {
            return Err(BrowseError::NotSettled);
        }
        if let Some(old) = lock(&s.worker).take() {
            old.abort();
        }
        s.cache.clear();
        lock(&s.building).clear();
        lock(&s.ahead).clear();
        s.expected.store(false, Ordering::Relaxed);
        *lock(&s.file) = None;
        *lock(&s.recall) = None;
        Ok(())
    }
}

impl Session {
    /// Moves from the file list to `next` in one step; `false` when the session is not listing.
    fn leave_browsing(&self, next: Phase) -> bool {
        let mut phase = lock(&self.phase);
        if !matches!(&*phase, Phase::Browsing(_)) {
            return false;
        }
        self.stamp(&next);
        *phase = next;
        true
    }

    /// Moves from a failed stream to `next` in one step; `false` when it did not fail.
    fn leave_failed(&self, next: Phase) -> bool {
        let mut phase = lock(&self.phase);
        if !matches!(&*phase, Phase::Failed(_)) {
            return false;
        }
        self.stamp(&next);
        *phase = next;
        true
    }

    /// Moves from a ready or failed stream to its file list in one step.
    fn back_to_browsing(&self) -> bool {
        let mut phase = lock(&self.phase);
        let notice = match &*phase {
            Phase::Ready(_) => None,
            Phase::Failed(f) => Some(f.clone()),
            Phase::Browsing(n) => n.clone(),
            _ => return false,
        };
        let next = Phase::Browsing(notice);
        self.stamp(&next);
        *phase = next;
        true
    }

    fn stamp(&self, p: &Phase) {
        let at_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        lock(&self.timeline).push(PhaseStamp { phase: p.name(), at_ms });
    }
}

fn stop(s: &Session) {
    if let Some(h) = lock(&s.worker).take() {
        h.abort();
    }
    if let Some(h) = lock(&s.late).take() {
        h.abort();
    }
    s.ended.store(true, Ordering::Relaxed);
    lock(&s.ahead).clear();
    s.cache.clear();
    *lock(&s.source) = None;
    *lock(&s.recall) = None;
    *lock(&s.contents) = None;
    *lock(&s.locked) = None;
    lock(&s.books).clear();
}

/// Notes beside the stream how much of it is held on this server.
fn locate<D: Dialer>(s: &Arc<Session>, fetcher: &Arc<Fetcher<D>>, ids: &Arc<Vec<String>>) {
    let (s, fetcher, ids) = (Arc::clone(s), Arc::clone(fetcher), Arc::clone(ids));
    tokio::spawn(async move {
        let found = fetcher.on_disk(ids).await;
        *lock(&s.on_disk) = Some(found);
    });
}

async fn prepare<D: Dialer, F, T>(
    s: &Arc<Session>,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    nzb: F,
    opts: OpenOptions,
) where
    F: Future<Output = Result<T, StreamFailure>>,
    T: Into<Fetched>,
{
    let Fetched { nzb, source, recall, keep, unlocked } = match nzb.await {
        Ok(n) => n.into(),
        Err(f) => return s.set(Phase::Failed(f)),
    };
    *lock(&s.source) = source;
    *lock(&s.nzb_summary) = Some(NzbSummary::of(&nzb));
    let ids = Arc::new(nzb.article_ids());
    if !fetcher.has_providers() && fetcher.on_disk(Arc::clone(&ids)).await == "none" {
        return s.set(Phase::Failed(StreamFailure::new(
            "copy_missing",
            "The copy of this video on this server cannot be found, and no Usenet provider can be asked for it.",
        )));
    }
    locate(s, fetcher, &ids);
    s.set(Phase::Probing);
    let mut outcome = Err(StreamFailure::new("internal", "Something went wrong preparing the stream."));
    if let Some(known) = recall {
        s.remembered.store(known.is_remembered(), Ordering::Relaxed);
        outcome = attempt(s, fetcher, readahead, &nzb, &opts, Arc::new(known)).await;
        if outcome.is_err() {
            // What is remembered must never be able to keep an entry from playing.
            tracing::warn!(session = %s.id, "a remembered start failed, starting over without it");
            s.remembered.store(false, Ordering::Relaxed);
            s.set(Phase::Probing);
        }
    }
    if outcome.is_err() {
        outcome = attempt(s, fetcher, readahead, &nzb, &opts, Arc::default()).await;
    }
    if let Err(mut f) = outcome {
        // An encrypted release waits here for a password its owner may know.
        if matches!(f.code, "needs_password" | "wrong_password") {
            if s.typed.load(Ordering::Acquire) > 0 {
                f.message = "That password does not open the release.".to_owned();
            }
            *lock(&s.locked) = Some(nzb);
        }
        return s.set(Phase::Failed(f));
    }
    // A copy that was still being downloaded may be whole by now.
    locate(s, fetcher, &ids);
    if let Some(Unlocked { password, store }) = unlocked {
        s.adopt_password(&password);
        if let Some(store) = store {
            tokio::spawn(store(password));
        }
    }
    // Beside the stream, which waits for no database.
    if let (Some(recall), Some(keep)) = (s.recall(), keep)
        && recall.take_changed()
    {
        tokio::spawn(keep(recall));
    }
}

/// One way through the preparation. An `Err` is a failure that may lie in what was remembered; a
/// release the providers lack ends the stream here, since starting over cannot bring it back.
async fn attempt<D: Dialer>(
    s: &Arc<Session>,
    fetcher: &Arc<Fetcher<D>>,
    readahead: u32,
    nzb: &Nzb,
    opts: &OpenOptions,
    recall: Arc<Recall>,
) -> Result<(), StreamFailure> {
    let release = match release::assemble_outcome(nzb, fetcher, readahead, &s.progress, &recall).await {
        Ok(Outcome::Playable(r)) => r,
        Ok(Outcome::Browse(contents)) => {
            tracing::info!(session = %s.id, files = contents.len(), "release holds no video, listing its files");
            *lock(&s.contents) = Some(contents);
            s.progress.enter(Stage::Idle, 0);
            s.set(Phase::Browsing(None));
            return Ok(());
        }
        Err(e) => {
            tracing::info!(session = %s.id, error = %e, "release cannot be streamed");
            return Err((&e).into());
        }
    };
    recall.seal_files();
    *lock(&s.contents) = Some(Arc::clone(&release.contents));
    match open_release(s, fetcher, release, Arc::clone(&recall), opts, true).await {
        Opening::Ready => Ok(()),
        Opening::Stopped(f) => {
            s.set(Phase::Failed(f));
            Ok(())
        }
        Opening::Failed(f) => Err(f),
    }
}

/// The rest of the health check, run beside a stream that is already playing: the full sample and
/// the speed test. It only ever adds to what the first look said: a release found to be missing
/// too much now is shown as degraded (it is playing, and a gap is handled where it is read).
fn finish_check<D: Dialer>(s: &Arc<Session>, fetcher: &Arc<Fetcher<D>>, layouts: Vec<FileLayout>, ready: &Arc<Ready>) {
    let (session, fetcher, ready) = (Arc::clone(s), Arc::clone(fetcher), Arc::clone(ready));
    let job = tokio::spawn(crate::panics::catch_async(async move {
        // The first seconds belong to the first picture, and a line that is filling the player's buffer
        // would be measured as slow.
        tokio::time::sleep(CHECK_AFTER).await;
        let targets: Vec<Target<'_>> = layouts.iter().map(|layout| Target { layout }).collect();
        let mut full = health::check_with(&fetcher, &targets, &Progress::default()).await;
        if full.verdict == Verdict::Failed {
            full.verdict = Verdict::Degraded;
            full.reasons.push("found after the stream had begun".to_owned());
        }
        if let Some(recall) = session.recall() {
            recall.set_mbps(full.mbps);
        }
        *lock(&session.health_summary) = Some(HealthSummary::of(&full));
        *lock(&ready.health) = full;
    }));
    *lock(&s.late) = Some(job.abort_handle());
}

/// How opening a release's video ended.
enum Opening {
    Ready,
    /// The release cannot be played and starting over would not help.
    Stopped(StreamFailure),
    /// The video could not be opened; what was remembered may be at fault.
    Failed(StreamFailure),
}

/// The steps from a chosen video to a stream that is ready: the check of its articles, then its index.
/// `remember`: what this learned is kept for the next start of the same NZB.
async fn open_release<D: Dialer>(
    s: &Arc<Session>,
    fetcher: &Arc<Fetcher<D>>,
    release: Release,
    recall: Arc<Recall>,
    opts: &OpenOptions,
    remember: bool,
) -> Opening {
    let summary = ReleaseSummary::of(&release);
    let file = StreamFile {
        container: summary.kind.clone(),
        packing: summary.packing,
        compressed: summary.compressed,
        encrypted: summary.encrypted,
        size: release.media.len(),
        posted_files: release.media_files.len(),
    };
    *lock(&s.file) = Some((release.name.clone(), file));
    *lock(&s.release_summary) = Some(summary);
    s.set(Phase::Checking);
    let targets: Vec<Target<'_>> = release.media_files.iter().map(|m| Target { layout: &m.layout }).collect();
    let file_bytes = release.media.len();
    let taped = Arc::new(Taped::new(Arc::clone(&release.media), Arc::clone(&recall.media)));
    let media: Arc<dyn ReadAt> = Arc::new(Counted::new(taped, Arc::clone(&s.progress)));
    let look = async {
        let quick = match recall.is_remembered() {
            true => health::still_there(fetcher, &targets, &s.progress).await,
            false => None,
        };
        match quick {
            Some(sampled) => {
                let mbps = recall.mbps();
                (Health { verdict: Verdict::Ok, missing: 0, sampled, mbps, reasons: Vec::new() }, true)
            }
            // A release not played before is looked at, not checked through: the rest of the sample and
            // the speed test run beside the stream (below), not in front of it.
            None => (health::first_look(fetcher, &targets, &s.progress).await, false),
        }
    };
    // The index is read while the providers answer for the articles: neither needs the other, and a
    // release that fails the check costs the few articles that were read of it.
    let opening = Box::pin(Stream::open_with(media, opts));
    let (health, quick, opening) = match futures_util::future::select(Box::pin(look), opening).await {
        Either::Left(((health, quick), opening)) => (health, quick, Either::Left(opening)),
        Either::Right((opened, look)) => {
            let (health, quick) = look.await;
            (health, quick, Either::Right(opened))
        }
    };
    let late = !quick && health.verdict != Verdict::Failed;
    *lock(&s.health_summary) = Some(HealthSummary::of(&health));
    if health.verdict == Verdict::Failed {
        tracing::info!(session = %s.id, missing = health.missing, sampled = health.sampled, reasons = ?health.reasons, "release failed the health check");
        return Opening::Stopped(
            StreamFailure::new(
                "incomplete",
                format!(
                    "The release is incomplete on your Usenet providers ({} of {} checked articles are missing). Try another result.",
                    health.missing, health.sampled
                ),
            )
            .with_detail(health.reasons.join("; ")),
        );
    }
    s.progress.enter(Stage::Index, 0);
    s.set(Phase::Opening);
    let opened = match opening {
        Either::Left(running) => running.await,
        Either::Right(opened) => opened,
    };
    match opened {
        Ok(stream) => {
            recall.media.seal();
            // Zeros standing in for a lost article must not become the film's index.
            let clean = gap_bytes(&release.gaps) == 0;
            let subs = stream.subtitle_tracks();
            let pictures = stream.image_tracks();
            let side = Box::pin(sidesubs::collect(&release.contents, &release.name)).await;
            let chapters = stream.chapters();
            s.progress.enter(Stage::Idle, 0);
            if clean && remember {
                *lock(&s.recall) = Some(recall);
            }
            let layouts: Vec<FileLayout> = release.media_files.iter().map(|m| m.layout.clone()).collect();
            let ready = Arc::new(Ready {
                stream: Arc::new(stream),
                media: release.media,
                release_name: release.name,
                file_bytes,
                gaps: release.gaps,
                health: Mutex::new(health),
                subs,
                pictures,
                side,
                chapters,
            });
            // The player asks for the first segment next, wherever it goes from there.
            lock(&s.ahead).push(warm_segments(&ready, 0, 0, Vec::new()));
            s.set(Phase::Ready(Arc::clone(&ready)));
            if late {
                finish_check(s, fetcher, layouts, &ready);
            }
            Opening::Ready
        }
        Err(e) => {
            tracing::info!(session = %s.id, error = %e, "video cannot be streamed");
            Opening::Failed((&e).into())
        }
    }
}

fn subtitle_info(index: usize, t: &Track) -> StreamSubtitle {
    StreamSubtitle {
        index,
        language: t.language.clone(),
        name: t.name.clone(),
        default: t.default,
        forced: t.forced,
        external: false,
    }
}

fn side_info(index: usize, t: &SideTrack) -> StreamSubtitle {
    StreamSubtitle {
        index,
        language: t.language.clone(),
        name: t.name.clone(),
        default: false,
        forced: t.forced,
        external: true,
    }
}

fn stream_chapter(c: &Chapter) -> StreamChapter {
    StreamChapter {
        start_ms: c.start_ms,
        end_ms: c.end_ms,
        title: c.title.clone(),
        skip: c.skip.map(chapters::Skip::name),
    }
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
    use crate::usenet::nzb::Nzb;
    use crate::usenet::pool::{Pool, PoolConfig};
    use crate::vfs::testkit::post_file;

    fn rig(limits: Limits) -> (Arc<MockServer>, Arc<Sessions<MockDialer>>) {
        let s = MockServer::new();
        let slot = ProviderSlot { name: "p".into(), pool: Pool::new(MockDialer::new(&s), PoolConfig::new(6)) };
        let f = Fetcher::new(
            vec![slot],
            FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 32 << 20,
            },
        );
        (s, Sessions::new(f, limits, 2, Arc::new(History::default())))
    }

    fn film_nzb(s: &Arc<MockServer>, prefix: &str) -> Nzb {
        Nzb::new(vec![post_file(s, prefix, "Film.2020.mkv", H264, 20_000)])
    }

    /// The ready stream once the full health check, which runs beside it, has finished.
    async fn wait_checked(s: &Session) -> StreamReady {
        for _ in 0..1200 {
            if let Some(r) = s.info().ready
                && r.health.mbps > 0.0
            {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the full check never finished");
    }

    async fn wait_ready(s: &Session) -> StreamInfo {
        for _ in 0..3000 {
            let i = s.info();
            if matches!(i.phase, "ready" | "failed" | "browse") {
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
        let s = sessions.create("alice", 1, "rel-1", async move { Ok(nzb) }).unwrap();
        let info = wait_ready(&s).await;
        assert_eq!(info.phase, "ready", "{:?}", info.failure);
        let r = info.ready.unwrap();
        assert_eq!((r.release_name.as_str(), r.segments, r.audio.len()), ("Film.2020.mkv", 2, 3));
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

    #[test]
    fn a_row_grows_with_every_next_segment_and_ends_with_a_seek() {
        let mut row = Row::default();
        let lens: Vec<u32> = [0, 1, 2, 2, 3, 9, 10, 4, 5].into_iter().map(|n| row.asked(n)).collect();
        assert_eq!(lens, [0, 1, 2, 2, 3, 0, 1, 0, 1]);
    }

    #[tokio::test]
    async fn a_segment_nobody_waits_for_any_more_is_no_longer_being_built() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", 1, "rel-1", async move { Ok(nzb) }).unwrap();
        assert_eq!(wait_ready(&s).await.phase, "ready");
        let building = || lock(&s.building).len();
        // Building waits for its turn; the viewer seeks away meanwhile, which hls.js says by hanging up.
        let turns = BUILDS.acquire_many(3).await.unwrap();
        let mut one = Box::pin(s.segment(1, Some(0)));
        let mut two = Box::pin(s.segment(1, Some(0)));
        for f in [&mut one, &mut two] {
            assert!(tokio::time::timeout(Duration::from_millis(5), f).await.is_err());
        }
        assert_eq!(building(), 1, "both wait for the same build");
        drop(one);
        assert_eq!(building(), 1, "one still waits");
        drop(two);
        assert_eq!(building(), 0);
        drop(turns);
        assert!(s.segment(1, Some(0)).await.unwrap().is_ok());
        assert_eq!(building(), 0);
    }

    #[tokio::test]
    async fn the_next_segment_is_on_its_way_before_the_player_asks() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", 1, "rel-1", async move { Ok(nzb) }).unwrap();
        wait_checked(&s).await;
        let r = s.ready().unwrap();
        let (off, len) = r.stream.span(1).unwrap();
        s.segment(0, Some(0)).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let bodies = || srv.stats.bodies.load(Ordering::SeqCst);
        let before = bodies();
        let mut film = vec![0u8; len as usize];
        r.media.read_at(off, &mut film).await.unwrap();
        s.segment(1, Some(0)).await.unwrap().unwrap();
        assert_eq!(bodies(), before, "nothing of it was left to fetch");
    }

    /// Plays `nzb`, keeps what the start learned, and plays it again from that record.
    /// Returns the articles and the connections the second start needed, and its answer.
    async fn second_start(srv: &Arc<MockServer>, nzb: Nzb) -> (usize, Recall, StreamInfo) {
        let (a, b) = (nzb.clone(), nzb);
        let dial = |srv: &Arc<MockServer>| {
            let slot = ProviderSlot { name: "p".into(), pool: Pool::new(MockDialer::new(srv), PoolConfig::new(6)) };
            let cfg = FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 32 << 20,
            };
            Sessions::new(Fetcher::new(vec![slot], cfg), Limits::default(), 2, Arc::new(History::default()))
        };
        let first = dial(srv).create("u", 1, "k", async move { Ok(a) }).unwrap();
        let info = wait_ready(&first).await;
        assert_eq!(info.phase, "ready", "{:?}", info.failure);
        assert!(!info.progress.remembered);
        let record = first.recall().unwrap().encode().unwrap();
        let ready = info.ready.unwrap();
        let before = srv.stats.bodies.load(Ordering::SeqCst);
        // A new registry: nothing of the first run is left in the article cache.
        let recall = Recall::decode(&record).unwrap();
        let second = dial(srv)
            .create("u", 1, "k", async move {
                Ok::<_, StreamFailure>(Fetched {
                    nzb: b,
                    source: None,
                    recall: Some(recall),
                    keep: None,
                    unlocked: None,
                })
            })
            .unwrap();
        let again = wait_ready(&second).await;
        assert_eq!(again.phase, "ready", "{:?}", again.failure);
        assert!(again.progress.remembered);
        let same = again.ready.as_ref().unwrap();
        assert_eq!((same.duration_ms, same.segments), (ready.duration_ms, ready.segments));
        assert_eq!(same.health.mbps, ready.health.mbps, "the speed measured the first time");
        assert_eq!(same.release_name, ready.release_name);
        assert_eq!(second.init_segment(Some(0)).unwrap().unwrap(), first.init_segment(Some(0)).unwrap().unwrap());
        let spent = srv.stats.bodies.load(Ordering::SeqCst) - before;
        // And it plays: the film's articles are still fetched, only the start's are not.
        let (x, y) = (first.segment(0, Some(0)).await, second.segment(0, Some(0)).await);
        assert_eq!(*x.unwrap().unwrap(), *y.unwrap().unwrap());
        (spent, Recall::decode(&record).unwrap(), again)
    }

    #[tokio::test]
    async fn a_second_start_downloads_nothing() {
        let (srv, _) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let (articles, _, info) = second_start(&srv, nzb).await;
        assert_eq!(articles, 0, "no first article, no index, no speed test");
        let health = info.ready.unwrap().health;
        assert!(health.sampled <= 16 && health.sampled >= 1 && health.verdict == "ok", "{}", health.sampled);
    }

    #[tokio::test]
    async fn a_second_start_of_an_archive_downloads_nothing_and_needs_no_new_decoding() {
        use crate::vfs::testkit::{piece, volume5};
        // Stored RAR volumes: first article, headers at each end.
        let srv = MockServer::new();
        let names = ["F.part1.rar", "F.part2.rar", "F.part3.rar"];
        let cut = H264.len().div_ceil(3);
        let mut files = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let part = &H264[i * cut..((i + 1) * cut).min(H264.len())];
            let p = piece("Film.mkv", H264.len() as u64, part, i > 0, i < 2);
            let vol = volume5(if i == 0 { None } else { Some(i as u64) }, &[p], i < 2);
            files.push(post_file(&srv, &format!("v{i}-"), name, &vol, 20_000));
        }
        files.push(post_file(&srv, "x-", "obfuscated.bin", b"not a film, not an archive", 700));
        let (articles, recall, _) = second_start(&srv, Nzb::new(files)).await;
        assert_eq!(articles, 0);
        assert!(recall.file(3).is_some(), "the file that is neither is known as well");

        // Compressed and encrypted: the index comes out of the decoder, which must not run over Usenet
        // again, and the record holds what the password opened.
        for (archive, name, password) in
            [("7z-enc/film_lzma2_aes.7z", "f.7z", "s3cret-ü"), ("rar-enc/rar5_hp_m3.rar", "f.rar", "Pässwört-ß1")]
        {
            let srv = MockServer::new();
            let bytes = std::fs::read(format!("{}/tests/fixtures/{archive}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let mut nzb = Nzb::new(vec![post_file(&srv, "a-", name, &bytes, 5000)]);
            nzb.passwords = vec![crate::usenet::nzb::Password::new(password).unwrap()];
            let (articles, ..) = second_start(&srv, nzb).await;
            assert_eq!(articles, 0, "{archive}");
        }
    }

    #[tokio::test]
    async fn a_lost_article_stops_a_known_start_from_passing_the_quick_check() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let (again, last) = (nzb.clone(), nzb.files[0].segments.last().unwrap().id.clone());
        // Its own registry below: this one's cache holds the article the provider is about to lose.
        let first = sessions.create("u", 1, "a", async move { Ok(nzb) }).unwrap();
        wait_ready(&first).await;
        let recall = Recall::decode(&first.recall().unwrap().encode().unwrap()).unwrap();
        srv.fault(&last, crate::usenet::mock::Fault::Missing);
        let slot = ProviderSlot { name: "p".into(), pool: Pool::new(MockDialer::new(&srv), PoolConfig::new(6)) };
        let cfg = FetchConfig {
            attempts: 2,
            backoff: Duration::from_millis(10),
            wait: Duration::from_millis(100),
            cache_bytes: 32 << 20,
        };
        let sessions = Sessions::new(Fetcher::new(vec![slot], cfg), Limits::default(), 2, Arc::new(History::default()));
        let s = sessions
            .create("u", 1, "b", async move {
                Ok::<_, StreamFailure>(Fetched {
                    nzb: again,
                    source: None,
                    recall: Some(recall),
                    keep: None,
                    unlocked: None,
                })
            })
            .unwrap();
        let info = wait_ready(&s).await;
        assert_eq!((info.phase, info.failure.unwrap().code), ("failed", "incomplete"), "the full check decided");
        assert_eq!(sessions.len(), 1);
    }

    #[tokio::test]
    async fn a_start_that_met_a_gap_is_not_remembered() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        // Not an end of the file, so the health check passes, and the head reads over it.
        let lost = nzb.files[0].segments.get(1).unwrap().id.clone();
        srv.fault(&lost, crate::usenet::mock::Fault::Missing);
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let info = wait_ready(&s).await;
        // A gap in the index usually stops the stream, which keeps nothing either.
        let gaps = info.ready.map_or(1, |r| r.gap_bytes);
        assert_eq!(s.recall().is_some(), gaps == 0, "{gaps} bytes lost");
    }

    #[tokio::test]
    async fn a_record_that_misleads_never_keeps_a_release_from_playing() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        // A sealed record cannot be forged, but a parser bug could leave one like this: wrong index bytes.
        let bad = Recall::default();
        bad.media.keep(0, &[0xFF; 4096]);
        let record = Recall::decode(&bad.encode().unwrap()).unwrap();
        let s = sessions
            .create("u", 1, "k", async move {
                Ok::<_, StreamFailure>(Fetched { nzb, source: None, recall: Some(record), keep: None, unlocked: None })
            })
            .unwrap();
        let info = wait_ready(&s).await;
        assert_eq!(info.phase, "ready", "{:?}", info.failure);
        assert!(!info.progress.remembered, "it started over");
        assert!(s.recall().unwrap().file(0).is_some(), "and this start's own findings replace the record");
    }

    #[tokio::test]
    async fn a_ready_stream_hands_over_what_it_learned_once() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let kept = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&kept);
        let keep: crate::stream::source::Keep = Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {})
        });
        let s = sessions
            .create("u", 1, "k", async move {
                Ok::<_, StreamFailure>(Fetched { nzb, source: None, recall: None, keep: Some(keep), unlocked: None })
            })
            .unwrap();
        wait_ready(&s).await;
        for _ in 0..6000 {
            if kept.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(kept.load(Ordering::SeqCst), 1);
        s.segment(0, Some(0)).await.unwrap().unwrap();
        assert!(s.recall().unwrap().media.keep_is_sealed(), "playing adds nothing to it");
    }

    #[tokio::test]
    async fn concurrent_requests_for_one_segment_build_it_once() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", 1, "k", async move { Ok(nzb) }).unwrap();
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
        let a = sessions.create("alice", 1, "rel", mk("a-")).unwrap();
        let again = sessions.create("alice", 1, "rel", mk("a2-")).unwrap();
        assert_eq!(a.id, again.id, "same user and release: the running session");
        assert_eq!(sessions.create("alice", 1, "other", mk("a3-")).err(), Some(CreateError::UserLimit));
        let b = sessions.create("bob", 1, "rel", mk("b-")).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(sessions.create("carol", 1, "rel", mk("c-")).err(), Some(CreateError::TotalLimit));
        // Ownership: another user cannot see or stop a session.
        assert!(sessions.get(&a.id, "bob").is_none() && sessions.get(&a.id, "alice").is_some());
        assert!(!sessions.remove(&a.id, "bob"));
        assert!(sessions.remove(&a.id, "alice"));
        assert!(sessions.create("alice", 1, "other", mk("a4-")).is_ok(), "the slot is free again");
    }

    #[tokio::test]
    async fn failures_have_fixed_codes_and_no_internal_detail() {
        let (srv, sessions) = rig(Limits::default());
        let s = sessions
            .create("u", 1, "1", async {
                Err::<Nzb, _>(StreamFailure::new("nzb_unreachable", "The indexer did not answer."))
            })
            .unwrap();
        let i = wait_ready(&s).await;
        assert_eq!((i.phase, i.failure.unwrap().code), ("failed", "nzb_unreachable"));

        let text = Nzb::new(vec![post_file(&srv, "t-", "readme.txt", b"just words here, no video", 700)]);
        let s = sessions.create("v", 1, "2", async move { Ok(text) }).unwrap();
        // No video is no failure any more: the files are listed (docs/specs/streaming.md §22).
        let i = wait_ready(&s).await;
        assert_eq!((i.phase, i.failure.is_none(), i.browsable), ("browse", true, true));
        assert!(!serde_json::to_string(&i).unwrap().contains("readme"), "no file names in the stream info");

        let mut broken = H264.to_vec();
        broken[0] = 0; // not Matroska any more
        let nzb = Nzb::new(vec![post_file(&srv, "x-", "Film.mkv", &broken, 20_000)]);
        let s = sessions.create("w", 1, "3", async move { Ok(nzb) }).unwrap();
        let files = {
            assert_eq!(wait_ready(&s).await.phase, "browse");
            s.files().unwrap()
        };
        assert_eq!(
            (files.entries.len(), files.entries[0].kind),
            (1, "other"),
            "a file that is no video is only listed"
        );
    }

    #[tokio::test]
    async fn avi_streams_and_a_codec_a_browser_cannot_play_is_refused_by_name() {
        let (srv, sessions) = rig(Limits::default());
        let good = Nzb::new(vec![post_file(
            &srv,
            "a-",
            "Film.avi",
            include_bytes!("../../tests/fixtures/avi/h264_aac_ac3.avi"),
            20_000,
        )]);
        let s = sessions.create("u", 1, "avi", async move { Ok(good) }).unwrap();
        let r = wait_ready(&s).await.ready.unwrap();
        assert_eq!(r.audio.len(), 3, "two tracks and the converted AC-3");
        let xvid = Nzb::new(vec![post_file(
            &srv,
            "b-",
            "Film.avi",
            include_bytes!("../../tests/fixtures/avi/xvid_mp3.avi"),
            20_000,
        )]);
        // With the setting off XviD is refused by name; on (the default) it plays, converted.
        sessions.set_convert_video(false);
        let s = sessions.create("v", 1, "xvid", async move { Ok(xvid) }).unwrap();
        let f = wait_ready(&s).await.failure.unwrap();
        assert_eq!(f.code, "unsupported");
        assert!(f.message.contains("MPEG-4 part 2"), "{}", f.message);
        sessions.set_convert_video(true);
        let again = Nzb::new(vec![post_file(
            &srv,
            "d-",
            "Film.avi",
            include_bytes!("../../tests/fixtures/avi/xvid_mp3.avi"),
            20_000,
        )]);
        let s = sessions.create("x", 1, "xvid-on", async move { Ok(again) }).unwrap();
        let r = wait_ready(&s).await.ready.unwrap();
        assert!(r.video_converted && r.video_codec.starts_with("avc1.42"), "{}", r.video_codec);

        let flv = Nzb::new(vec![post_file(
            &srv,
            "c-",
            "Film.flv",
            include_bytes!("../../tests/fixtures/flv/sorenson_mp3.flv"),
            20_000,
        )]);
        let s = sessions.create("w", 1, "flv", async move { Ok(flv) }).unwrap();
        let f = wait_ready(&s).await.failure.unwrap();
        assert_eq!(f.code, "unsupported");
        assert!(f.message.contains("Sorenson H.263"), "{}", f.message);
    }

    #[tokio::test]
    async fn a_panic_in_preparation_fails_only_that_session() {
        let (srv, sessions) = rig(Limits { per_user: 2, total: 5, ..Limits::default() });
        let bad = sessions.create::<_, Nzb>("u", 1, "boom", async { panic!("test panic") }).unwrap();
        let nzb = film_nzb(&srv, "f-");
        let good = sessions.create("u", 1, "fine", async move { Ok(nzb) }).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(bad.info().failure.unwrap().code, "internal");
        assert_eq!(wait_ready(&good).await.phase, "ready");
    }

    /// A release of a book, a picture, a text and a file nobody can open.
    fn library_nzb(srv: &Arc<MockServer>, prefix: &str) -> Nzb {
        let png = crate::vfs::epub::tests::PNG;
        Nzb::new(vec![
            post_file(srv, &format!("{prefix}b-"), "Shelf/book.epub", &crate::vfs::epub::tests::book(), 700),
            post_file(srv, &format!("{prefix}c-"), "cover.png", png, 700),
            post_file(srv, &format!("{prefix}r-"), "readme.txt", b"just words here", 700),
            post_file(srv, &format!("{prefix}d-"), "data.bin", &[7u8; 3000], 700),
            post_file(srv, &format!("{prefix}p-"), "repair.par2", b"PAR2\0PKT and so on", 700),
        ])
    }

    #[tokio::test]
    async fn a_release_without_video_lists_its_files_and_opens_pictures_and_books() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = library_nzb(&srv, "l-");
        let s = sessions.create("alice", 1, "lib", async move { Ok(nzb) }).unwrap();
        assert!(s.files().is_none(), "nothing to list before the release is read");
        let info = wait_ready(&s).await;
        assert_eq!((info.phase, info.browsable, info.failure.is_none()), ("browse", true, true));

        let files = s.files().unwrap();
        let rows: Vec<(&str, &str, bool)> =
            files.entries.iter().map(|e| (e.name.as_str(), e.kind, e.size_exact)).collect();
        assert_eq!(
            rows,
            [
                ("cover.png", "image", false),
                ("data.bin", "other", true),
                ("readme.txt", "other", false),
                ("repair.par2", "other", false),
                ("Shelf/book.epub", "epub", true),
            ],
            "sorted by name, a name decides the class only for files nobody read"
        );
        assert!(!files.truncated);

        // The picture, whole; a text is no picture; a missing number is nothing.
        let (id_png, id_txt, id_epub) = (0, 2, 4);
        let (bytes, kind) = s.image(id_png).await.unwrap();
        assert_eq!((bytes.as_slice(), kind), (crate::vfs::epub::tests::PNG, Image::Png));
        assert_eq!(s.image(id_txt).await.err(), Some(ViewError::WrongKind));
        assert_eq!(s.image(id_epub).await.err(), Some(ViewError::WrongKind));
        assert_eq!(s.image(99).await.err(), Some(ViewError::Missing));

        // The book, chapter by chapter, and its picture.
        let book = s.book_info(id_epub).await.unwrap();
        assert_eq!(book.title, "The & Book");
        assert_eq!(book.chapters.len(), 2);
        let chapter = s.book_chapter(id_epub, 0).await.unwrap();
        assert_eq!(chapter.blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), ["h1", "p", "image"]);
        let (_, kind) = s.book_picture(id_epub, chapter.blocks[2].resource.unwrap()).await.unwrap();
        assert_eq!(kind, Image::Png);
        assert_eq!(s.book_chapter(id_epub, 9).await.err(), Some(ViewError::Missing));
        assert_eq!(s.book_info(id_png).await.err(), Some(ViewError::WrongKind), "a picture is no book");

        // Nothing here plays.
        assert_eq!(sessions.play(&s, id_png), Err(PlayError::NotVideo));
        assert_eq!(sessions.play(&s, 99), Err(PlayError::Missing));

        // The AI API sees counts and no names.
        let d = s.diag(true);
        let b = d.browse.as_ref().unwrap();
        assert_eq!((b.videos, b.images, b.books, b.others, b.viewed), (0, 1, 1, 3, 3));
        let shown = serde_json::to_string(&d).unwrap();
        assert!(!shown.contains("cover") && !shown.contains("book.epub") && !shown.contains("Shelf"), "{shown}");
    }

    #[tokio::test]
    async fn a_picture_with_a_missing_article_is_never_handed_out_half() {
        let (srv, sessions) = rig(Limits::default());
        let png = [crate::vfs::epub::tests::PNG, &[1u8; 2000]].concat();
        let nzb = Nzb::new(vec![post_file(&srv, "g-", "picture.png", &png, 700)]);
        srv.fault("g-2@t", crate::usenet::mock::Fault::Missing);
        let s = sessions.create("alice", 1, "pic", async move { Ok(nzb) }).unwrap();
        assert_eq!(wait_ready(&s).await.phase, "browse");
        assert_eq!(s.image(0).await.err(), Some(ViewError::Incomplete));
    }

    #[tokio::test]
    async fn the_user_picks_which_video_plays_and_can_go_back_to_the_list() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = Nzb::new(vec![
            post_file(&srv, "a-", "Film.A.mkv", H264, 20_000),
            post_file(&srv, "b-", "Film.B.mkv", H264, 20_000),
            post_file(&srv, "n-", "notes.txt", b"hello", 700),
        ]);
        let s = sessions.create("alice", 1, "two", async move { Ok(nzb) }).unwrap();
        let info = wait_ready(&s).await;
        assert_eq!(info.phase, "ready", "a release with a video plays at once");
        assert!(info.browsable);
        let files = s.files().unwrap();
        let kinds: Vec<(&str, &str)> = files.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(kinds, [("Film.A.mkv", "video"), ("Film.B.mkv", "video"), ("notes.txt", "other")]);

        // Back to the list, then the other film.
        assert_eq!(s.info().file_name.as_deref(), Some("Film.A.mkv"));
        sessions.browse(&s).unwrap();
        let i = s.info();
        assert_eq!((i.phase, i.ready.is_none(), i.file_name), ("browse", true, None));
        assert_eq!(sessions.play(&s, 2), Err(PlayError::NotVideo));
        sessions.play(&s, 1).unwrap();
        assert_eq!(sessions.play(&s, 1), Err(PlayError::NotBrowsing), "it is opening now");
        let i = wait_ready(&s).await;
        assert_eq!((i.phase, i.file_name.as_deref()), ("ready", Some("Film.B.mkv")), "{:?}", i.notice);
        assert!(s.master_playlist(Some(0)).is_some());
        // Nothing of this is remembered for the NZB library.
        assert!(s.recall().is_none());
    }

    #[tokio::test]
    async fn a_video_that_cannot_be_opened_sends_the_user_back_to_the_list_with_the_reason() {
        let (srv, sessions) = rig(Limits::default());
        let mut broken = H264.to_vec();
        broken.truncate(60); // a Matroska header and nothing else
        let nzb = Nzb::new(vec![
            post_file(&srv, "a-", "Film.A.mkv", H264, 20_000),
            post_file(&srv, "b-", "Film.B.mkv", &broken, 20_000),
        ]);
        let s = sessions.create("alice", 1, "bad", async move { Ok(nzb) }).unwrap();
        assert_eq!(wait_ready(&s).await.phase, "ready");
        sessions.browse(&s).unwrap();
        sessions.play(&s, 1).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "browse", "{:?}", i.failure);
        assert!(i.notice.is_some() && i.failure.is_none());
        assert!(!serde_json::to_string(&i.notice).unwrap().contains("detail"));
        // And the good one still plays.
        sessions.play(&s, 0).unwrap();
        assert_eq!(wait_ready(&s).await.phase, "ready");
    }

    #[tokio::test]
    async fn a_failed_stream_can_be_browsed_unless_the_user_has_another() {
        let (srv, sessions) = rig(Limits::default());
        let mut broken = H264.to_vec();
        broken.truncate(60);
        let nzb = Nzb::new(vec![post_file(&srv, "a-", "Film.A.mkv", &broken, 20_000)]);
        let s = sessions.create("alice", 1, "f1", async move { Ok(nzb) }).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "failed");
        assert!(i.browsable, "the release was read");
        // Another stream of the same user is running.
        let other = film_nzb(&srv, "o-");
        let o = sessions.create("alice", 1, "f2", async move { Ok(other) }).unwrap();
        assert_eq!(wait_ready(&o).await.phase, "ready");
        assert_eq!(sessions.browse(&s), Err(BrowseError::Limit(CreateError::UserLimit)));
        sessions.remove(&o.id, "alice");
        sessions.browse(&s).unwrap();
        let i = s.info();
        assert_eq!(i.phase, "browse");
        assert!(i.notice.is_some(), "the failure is the notice");
        // A stream still being read cannot be browsed.
        let slow = sessions.create("bob", 1, "f3", std::future::pending::<Result<Nzb, StreamFailure>>()).unwrap();
        assert_eq!(sessions.browse(&slow), Err(BrowseError::NotSettled));
    }

    #[tokio::test]
    async fn idle_sessions_are_reaped() {
        let (srv, sessions) = rig(Limits { idle: Duration::from_secs(0), ..Limits::default() });
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        assert_eq!(sessions.reap(), 1);
        assert!(sessions.is_empty() && sessions.get(&s.id, "u").is_none());
    }

    #[tokio::test]
    async fn a_page_that_is_gone_leaves_the_stream_for_its_grace_and_a_return_takes_it_back() {
        // No grace: gone at the next sweep; idle time far away, so only the detach can end it.
        let (srv, sessions) =
            rig(Limits { idle: Duration::from_secs(3600), detach_grace: Duration::from_secs(0), ..Limits::default() });
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        assert_eq!(sessions.reap(), 0, "an attached stream stays");
        assert!(!sessions.detach(&s.id, "someone else"), "only its owner can");
        assert!(!sessions.detach("nope", "u"));
        // A reload: the page is gone, then asks for the stream by its id again.
        assert!(sessions.detach(&s.id, "u"));
        assert!(sessions.get(&s.id, "u").is_some());
        assert_eq!(sessions.reap(), 0, "coming back took the detach back");
        // Not coming back ends it with the reason "left" in the history.
        assert!(sessions.detach(&s.id, "u"));
        assert_eq!(sessions.reap(), 1);
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn a_stream_kept_for_a_return_gives_way_to_a_new_start_and_waits_out_a_long_grace() {
        let (srv, sessions) = rig(Limits {
            idle: Duration::from_secs(3600),
            detach_grace: Duration::from_secs(600),
            ..Limits::default()
        });
        let (a, b) = (film_nzb(&srv, "a-"), film_nzb(&srv, "b-"));
        let s = sessions.create("u", 1, "a", async move { Ok(a) }).unwrap();
        wait_ready(&s).await;
        assert!(sessions.detach(&s.id, "u"));
        assert_eq!(sessions.reap(), 0, "inside its grace");
        // The user starts something else: the stream they left is not in the way of their limit.
        let next = sessions.create("u", 1, "b", async move { Ok(b) });
        assert!(next.is_ok());
        assert!(sessions.get(&s.id, "u").is_none(), "the left stream was replaced");
        assert_eq!(sessions.len(), 1);
    }

    async fn whole(d: &Download) -> Vec<u8> {
        let mut out = vec![0u8; usize::try_from(d.len()).unwrap()];
        assert_eq!(d.read(0, &mut out).await.unwrap(), out.len());
        out
    }

    #[tokio::test]
    async fn a_download_is_the_posted_file_and_only_two_run_at_once() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        assert!(s.download().is_none(), "nothing to send before the stream is ready");
        wait_ready(&s).await;
        let one = s.download().unwrap().unwrap();
        assert_eq!((one.file_name.as_str(), one.container.as_str()), ("Film.2020.mkv", "ebml"));
        assert_eq!(whole(&one).await, H264);
        let two = s.download().unwrap().unwrap();
        assert_eq!(s.download().unwrap().err(), Some(DownloadError::Limit));
        assert_eq!(s.diag(false).counters.downloads, 2);
        drop(one);
        assert!(s.download().unwrap().is_ok(), "a slot comes back with its download");
        drop(two);
    }

    #[tokio::test]
    async fn a_stop_waits_for_the_download_and_lets_the_user_go_on() {
        let (srv, sessions) = rig(Limits { idle: Duration::from_secs(60), ..Limits::default() });
        let (a, b) = (film_nzb(&srv, "a-"), film_nzb(&srv, "b-"));
        let s = sessions.create("u", 1, "a", async move { Ok(a) }).unwrap();
        wait_ready(&s).await;
        let d = s.download().unwrap().unwrap();
        assert!(sessions.remove(&s.id, "u"));
        assert_eq!(sessions.reap(), 0);
        assert_eq!(whole(&d).await, H264, "the page was left, the download goes on");
        let next = sessions.create("u", 1, "b", async move { Ok(b) });
        assert!(next.is_ok(), "only the server's limit counts a stream that only finishes a download");
        drop(d);
        assert_eq!(sessions.reap(), 1, "the last download takes the stream with it");
        assert_eq!(sessions.len(), 1);
    }

    #[tokio::test]
    async fn coming_back_calls_off_the_stop() {
        let (srv, sessions) = rig(Limits { idle: Duration::from_secs(60), ..Limits::default() });
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let d = s.download().unwrap().unwrap();
        assert!(sessions.remove(&s.id, "u"));
        assert!(sessions.get(&s.id, "u").is_some(), "the page was reloaded");
        drop(d);
        assert_eq!(sessions.reap(), 0);
    }

    #[tokio::test]
    async fn a_gap_ends_a_download_instead_of_reaching_the_file() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let d = s.download().unwrap().unwrap();
        let mut buf = [0u8; 100];
        assert_eq!(d.read(0, &mut buf).await, Ok(100));
        s.ready().unwrap().gaps[0].bytes.fetch_add(1, Ordering::Relaxed);
        assert_eq!(d.read(100, &mut buf).await, Err(DownloadError::Gap));
        assert!(s.info().download_stopped && s.diag(false).counters.download_stopped);
        assert_eq!(s.download().unwrap().unwrap().read(0, &mut buf).await, Ok(100), "a new one may try again");
    }

    #[tokio::test]
    async fn ending_every_stream_ends_the_downloads() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let d = s.download().unwrap().unwrap();
        sessions.stop_all("settings_changed");
        let mut buf = [0u8; 100];
        assert_eq!(d.read(0, &mut buf).await, Err(DownloadError::Ended));
    }

    #[tokio::test]
    async fn health_and_subtitles_are_part_of_a_ready_session() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let r = wait_checked(&s).await;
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
        assert!(s.subtitle_playlist(0).unwrap().contains("0-0.vtt"));
        assert!(s.subtitle_playlist(5).is_none());
        let mut text = String::new();
        for n in 0..r.segments {
            let vtt = s.subtitle_segment(0, n).await.unwrap().unwrap();
            assert!(vtt.starts_with("WEBVTT"), "{vtt}");
            text.push_str(&vtt);
        }
        assert!(text.contains("Hello <i>world</i>") && text.contains("Second line\nwith a break"), "{text}");
        assert_eq!(text.matches("-->").count(), 2, "each cue in one segment: {text}");
        assert!(s.subtitle_segment(3, 0).await.is_none());
        assert!(s.subtitle_segment(0, r.segments).await.is_none());
    }

    const CHAPTERED: &[u8] = include_bytes!("../../tests/fixtures/chapters/chapters.mkv");

    #[tokio::test]
    async fn subtitle_files_of_the_release_are_extra_tracks_after_the_embedded_ones() {
        let (srv, sessions) = rig(Limits::default());
        let srt = "1\n00:00:00,500 --> 00:00:02,000\n<font color=\"red\">Hallo</font> Welt\n\n2\n00:00:04,500 --> 00:00:05,000\nSp\u{e4}t\n";
        let nzb = Nzb::new(vec![
            post_file(&srv, "f-", "Film.2020.mkv", H264, 20_000),
            post_file(&srv, "s-", "Film.2020.de.srt", srt.as_bytes(), 20_000),
            // another folder's file and a picture format are not offered
            post_file(&srv, "x-", "Film.2020.sub", b"not text", 20_000),
        ]);
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let r = wait_ready(&s).await.ready.unwrap();
        assert_eq!(r.subtitles.len(), 2, "{:?}", r.subtitles);
        assert!(!r.subtitles[0].external);
        let side = &r.subtitles[1];
        assert_eq!(
            (side.index, side.external, side.language.as_str(), side.name.as_str()),
            (1, true, "deu", "German (file)")
        );
        let master = s.master_playlist(Some(0)).unwrap();
        assert!(master.contains("URI=\"subs/1.m3u8\"") && master.contains("LANGUAGE=\"deu\""), "{master}");
        assert!(s.subtitle_playlist(1).unwrap().contains("1-0.vtt"));
        assert!(s.subtitle_playlist(2).is_none());
        let mut text = String::new();
        for n in 0..r.segments {
            let vtt = s.subtitle_segment(1, n).await.unwrap().unwrap();
            assert!(vtt.starts_with("WEBVTT"), "{vtt}");
            text.push_str(&vtt);
        }
        assert_eq!(text.matches("-->").count(), 2, "each cue in exactly one segment: {text}");
        assert!(text.contains("Hallo Welt") && !text.contains("font") && text.contains("Sp\u{e4}t"), "{text}");
        assert!(s.subtitle_segment(2, 0).await.is_none());
        // Names of tracks stay out of the diagnostics' copy.
        assert!(s.info().ready.unwrap().without_names().subtitles.iter().all(|t| t.name.is_empty()));
    }

    #[tokio::test]
    async fn chapters_of_the_film_reach_the_ready_info_without_names_in_the_diagnostics() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = Nzb::new(vec![post_file(&srv, "c-", "Film.2020.mkv", CHAPTERED, 20_000)]);
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let r = wait_ready(&s).await.ready.unwrap();
        let got: Vec<(&str, Option<&str>)> = r.chapters.iter().map(|c| (c.title.as_str(), c.skip)).collect();
        assert_eq!(
            got,
            [
                ("Recap", Some("recap")),
                ("Opening", Some("intro")),
                ("Episode <i>one</i>", None),
                ("End Credits", Some("credits"))
            ]
        );
        assert!(r.chapters.windows(2).all(|w| w[0].end_ms == w[1].start_ms), "{:?}", r.chapters);
        assert!(r.chapters.iter().all(|c| c.end_ms > c.start_ms));
        assert!(r.without_names().chapters.iter().all(|c| c.title.is_empty()));
    }

    #[tokio::test]
    async fn a_subtitle_that_takes_too_long_is_given_up() {
        let stuck = in_time(Duration::from_millis(20), std::future::pending::<Result<String, String>>());
        assert_eq!(stuck.await, Err("timed out".to_owned()));
        assert_eq!(in_time(Duration::from_secs(5), async { Ok(1) }).await, Ok(1));
        assert!(SUBTITLE_LIMIT < Duration::from_secs(10) && VIDEO_HEAD_START < SUBTITLE_LIMIT);
    }

    #[tokio::test]
    async fn a_release_missing_its_end_never_becomes_playable_and_costs_no_speed_test() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let parts = nzb.files[0].segments.len() as u32;
        srv.fault(&format!("f-{parts}@t"), crate::usenet::mock::Fault::Missing);
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "failed");
        assert_eq!(i.failure.unwrap().code, "incomplete");
        assert_eq!(i.progress.checked.as_ref().map(|c| c.mbps), Some(0.0), "no download for a release that is gone");
    }

    #[tokio::test]
    async fn a_release_missing_articles_the_first_look_skips_plays_and_is_then_flagged() {
        let (srv, sessions) = rig(Limits::default());
        // Many small parts, so that the first look asks about only some of them.
        let nzb = Nzb::new(vec![post_file(&srv, "f-", "Film.2020.mkv", H264, 1_000)]);
        let parts = nzb.files[0].segments.len() as u32;
        let looked: Vec<u32> = crate::vfs::health::first_look_parts(parts);
        let hidden: Vec<u32> = crate::vfs::health::sample_parts(parts)
            .into_iter()
            // Away from the head and the tail, which opening the file reads anyway.
            .filter(|n| !looked.contains(n) && *n > parts / 4 && *n < parts - parts / 4)
            .collect();
        let sample = crate::vfs::health::sample_parts(parts).len();
        assert!(hidden.len() * 10 > sample, "the first look sees too much for this test: {hidden:?} of {sample}");
        for n in &hidden {
            srv.fault(&format!("f-{n}@t"), crate::usenet::mock::Fault::Missing);
        }
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let first = wait_ready(&s).await;
        assert_eq!(first.phase, "ready", "{:?}", first.failure);
        let r = wait_checked(&s).await;
        assert_eq!(r.health.verdict, "degraded");
        assert_eq!(r.health.missing, hidden.len());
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
        let s = sessions.create("u", 1, "k", async move { Ok(nzb) }).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "failed");
        let f = i.failure.unwrap();
        assert_eq!(f.code, "incomplete");
        assert!(f.message.contains("checked articles are missing"), "{}", f.message);
        assert!(s.master_playlist(None).is_none() && s.segment(0, None).await.is_none());
        // What it had found stays, so the page can say where it stopped.
        let p = i.progress;
        let phases: Vec<&str> = p.timeline.iter().map(|t| t.phase).collect();
        assert_eq!(phases, ["fetching_nzb", "probing", "checking", "failed"]);
        assert_eq!(p.checked.as_ref().map(|c| (c.verdict, c.missing)), Some(("failed", 3)));
        assert_eq!(p.file.as_ref().map(|f| f.container.as_str()), Some("ebml"));
        assert_eq!(p.work.map(|w| w.what), Some("articles"));
    }

    #[tokio::test]
    async fn progress_says_what_a_stream_is_and_how_far_it_has_come() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let (articles, size) = (nzb.files[0].segments.len(), H264.len() as u64);
        let (release, wait) = tokio::sync::oneshot::channel::<Nzb>();
        let s = sessions.create("alice", 1, "k", async move { Ok(wait.await.unwrap()) }).unwrap();

        // Waiting for the indexer: nothing known yet, and the time keeps running.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let i = s.info();
        assert_eq!((i.phase, i.file_name.as_deref()), ("fetching_nzb", None));
        // Two clocks, read one after the other: under load the later reading can lead by a moment.
        assert!(i.progress.quiet_ms >= 15 && i.progress.elapsed_ms + 50 >= i.progress.quiet_ms, "{:?}", i.progress);
        assert!(i.progress.nzb.is_none() && i.progress.file.is_none() && i.progress.work.is_none());

        release.send(nzb).unwrap();
        let i = wait_ready(&s).await;
        assert_eq!(i.phase, "ready", "{:?}", i.failure);
        assert_eq!(i.file_name.as_deref(), Some("Film.2020.mkv"));
        let p = &i.progress;
        let phases: Vec<&str> = p.timeline.iter().map(|t| t.phase).collect();
        assert_eq!(phases, ["fetching_nzb", "probing", "checking", "opening", "ready"]);
        assert!(p.timeline.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
        assert!(p.work.is_none(), "nothing is being prepared any more");
        assert!(p.bytes_read > 0, "reading the index counts");
        assert_eq!(p.nzb.as_ref().map(|n| (n.files, n.articles)), Some((1, articles)));
        let f = p.file.as_ref().unwrap();
        assert_eq!((f.container.as_str(), f.packing, f.size, f.posted_files), ("ebml", "file", size, 1));
        assert!(!f.compressed && !f.encrypted);
        assert_eq!(p.checked.as_ref().map(|c| c.verdict), Some("ok"));
        assert_eq!(p.on_disk, Some("none"), "nothing is held on this server");
        assert_eq!((p.segments_built, p.segments_failed, p.segments_building), (0, 0, 0));
        let a = &i.ready.as_ref().unwrap().audio[0];
        assert!(a.sample_rate > 0, "{a:?}");

        s.segment(0, Some(0)).await.unwrap().unwrap();
        let p = s.info().progress;
        assert_eq!((p.segments_built, p.segments_building), (1, 0));
        // The diagnostics show the same counts, and no name.
        let d = s.diag(true);
        assert_eq!(d.release.as_ref().map(|r| r.packing), Some("file"));
        assert!(!serde_json::to_string(&d).unwrap().contains("Film.2020"));
    }

    #[tokio::test]
    async fn a_session_records_its_timeline_summaries_and_the_failure_detail() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", 7, "rel", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        let d = s.diag(true);
        assert_eq!((d.owner.as_str(), d.indexer_id, d.phase), ("alice", 7, "ready"));
        let phases: Vec<&str> = d.timeline.iter().map(|p| p.phase).collect();
        assert_eq!(phases, ["fetching_nzb", "probing", "checking", "opening", "ready"]);
        assert!(d.timeline.windows(2).all(|w| w[0].at_ms <= w[1].at_ms), "stamps never go backwards");
        let nzb = d.nzb.as_ref().unwrap();
        assert_eq!((nzb.files, nzb.listed.len()), (1, 1));
        assert!(nzb.listed[0].parts > 1);
        let r = d.release.as_ref().unwrap();
        assert_eq!(r.kind, "ebml");
        assert_eq!(r.media_files.len(), 1);
        let shown = serde_json::to_string(&d).unwrap();
        assert!(!shown.contains("Film"), "a stream's diagnostics name no release: {shown}");
        assert_eq!(s.info().ready.unwrap().release_name, "Film.2020.mkv", "its owner still sees the name");
        assert_eq!(d.health.as_ref().unwrap().verdict, "ok");
        assert_eq!(d.plan_ms.as_ref().unwrap().len(), 2);
        assert!(d.failure.is_none() && d.ready.is_some());
        // The list view leaves out the per-file lists and the plan.
        let short = s.diag(false);
        assert!(
            short.nzb.unwrap().listed.is_empty() && short.release.unwrap().files.is_empty() && short.plan_ms.is_none()
        );

        // A release without video shows as counts, never as names.
        let text = Nzb::new(vec![post_file(&srv, "t-", "readme.txt", b"just words here, no video", 700)]);
        let f = sessions.create("bob", 2, "txt", async move { Ok(text) }).unwrap();
        wait_ready(&f).await;
        let d = f.diag(true);
        assert_eq!((d.phase, d.failure.is_none()), ("browse", true));
        let browse = d.browse.as_ref().unwrap();
        assert_eq!((browse.videos, browse.images, browse.books, browse.others), (0, 0, 0, 1));
        assert!(d.nzb.is_some() && d.release.is_none(), "the NZB is shown even though no media was found");
        let shown = serde_json::to_string(&d).unwrap();
        assert!(!shown.contains("readme"), "{shown}");
        let public = serde_json::to_string(&f.info()).unwrap();
        assert!(!public.contains("readme.txt") && !public.contains("detail"), "{public}");

        // A failure keeps its internal detail for the AI API and never shows it in the normal one.
        let nothing = Nzb::new(vec![post_file(&srv, "gone-", "Film.mkv", H264, 20_000)]);
        for n in 1..=H264.len().div_ceil(20_000) {
            srv.fault(&format!("gone-{n}@t"), crate::usenet::mock::Fault::Missing);
        }
        let f = sessions.create("carol", 2, "gone", async move { Ok(nothing) }).unwrap();
        wait_ready(&f).await;
        let failure = f.diag(true).failure.unwrap();
        assert_eq!(failure.code, "incomplete");
        assert!(failure.detail.is_some() && !failure.detail.as_deref().unwrap().contains("Film.mkv"), "{failure:?}");
        let public = serde_json::to_string(&f.info()).unwrap();
        assert!(!public.contains("Film.mkv") && !public.contains("detail"), "{public}");
    }

    #[tokio::test]
    async fn ended_sessions_go_to_the_history_and_a_failed_one_does_not_block_a_retry() {
        let history = Arc::new(History::default());
        let srv = MockServer::new();
        let slot = ProviderSlot { name: "p".into(), pool: Pool::new(MockDialer::new(&srv), PoolConfig::new(6)) };
        let f = Fetcher::new(
            vec![slot],
            FetchConfig {
                attempts: 2,
                backoff: Duration::from_millis(10),
                wait: Duration::from_millis(100),
                cache_bytes: 32 << 20,
            },
        );
        let sessions = Sessions::new(f, Limits { per_user: 1, total: 1, ..Limits::default() }, 2, Arc::clone(&history));

        let bad = sessions
            .create::<_, Nzb>("u", 1, "rel", async {
                Err(StreamFailure::new("nzb_unreachable", "no").with_detail("grab failed: indexer_failed"))
            })
            .unwrap();
        wait_ready(&bad).await;
        // The same release again: a fresh session, not the failed one; the failed one is in the history.
        let nzb = film_nzb(&srv, "f-");
        let again = sessions.create("u", 1, "rel", async move { Ok(nzb) }).unwrap();
        assert_ne!(bad.id, again.id);
        assert_eq!(history.len(), 1);
        let first = &history.to_json()[0];
        assert_eq!(
            (first["ended_by"].as_str(), first["failure"]["detail"].as_str()),
            (Some("retried"), Some("grab failed: indexer_failed"))
        );
        wait_ready(&again).await;

        // The running session fills the only slot; a failed one holds none.
        let blocked = sessions.create("other", 1, "x", async { Err::<Nzb, _>(StreamFailure::new("bad_nzb", "no")) });
        assert_eq!(blocked.err(), Some(CreateError::TotalLimit));
        assert!(sessions.remove(&again.id, "u"));
        let failing =
            sessions.create("a", 1, "k1", async { Err::<Nzb, _>(StreamFailure::new("bad_nzb", "no")) }).unwrap();
        wait_ready(&failing).await;
        assert!(
            sessions.create("b", 1, "k2", async { Err::<Nzb, _>(StreamFailure::new("bad_nzb", "no")) }).is_ok(),
            "a failed session holds no slot"
        );

        // Stopping and a settings change both land in the history, newest first.
        sessions.stop_all("settings_changed");
        let by: Vec<String> = history.to_json().iter().map(|e| e["ended_by"].as_str().unwrap().to_owned()).collect();
        assert!(by.contains(&"stopped".to_owned()) && by.contains(&"settings_changed".to_owned()), "{by:?}");
        assert_eq!(by.last().map(String::as_str), Some("retried"), "oldest last");
        for _ in 0..(crate::stream::diag::HISTORY_CAP + 5) {
            history.push(failing.diag(false), "idle");
        }
        assert_eq!(history.len(), crate::stream::diag::HISTORY_CAP);
    }

    #[tokio::test]
    async fn at_most_three_segments_are_built_at_once() {
        let (srv, sessions) = rig(Limits::default());
        let nzb = film_nzb(&srv, "f-");
        let s = sessions.create("alice", 1, "k", async move { Ok(nzb) }).unwrap();
        wait_ready(&s).await;
        // All three build permits taken: a build has to wait for one.
        let held = [BUILDS.acquire().await.unwrap(), BUILDS.acquire().await.unwrap(), BUILDS.acquire().await.unwrap()];
        let waiting = tokio::time::timeout(Duration::from_millis(150), s.segment(0, Some(0))).await;
        assert!(waiting.is_err(), "the build waited for a permit");
        drop(held);
        let built =
            tokio::time::timeout(Duration::from_secs(30), s.segment(0, Some(0))).await.unwrap().unwrap().unwrap();
        assert!(built.windows(4).any(|w| w == b"moof"));
    }
}
