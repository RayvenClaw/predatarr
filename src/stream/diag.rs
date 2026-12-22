//! What a streaming session records about itself, for the read-only AI API
//! (docs/specs/streaming.md §13): how the NZB looked, what the release turned out to be, how the
//! health check went, when each phase began and why it failed, plus a ring of the sessions that
//! ended. Nothing here holds a secret or says what was watched: every stream comes from a manual
//! search, so counts, sizes, kinds and name-free error texts only (the AI layer scrubs its answers
//! as well).

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;

use super::session::StreamReady;
use crate::usenet::nzb::Nzb;
use crate::vfs::contents::Contents;
use crate::vfs::health::{Health, Verdict};
use crate::vfs::progress::Work;
use crate::vfs::release::Release;

/// Sessions kept in the history.
pub const HISTORY_CAP: usize = 100;
/// Files listed one by one in a summary; the counts always cover all of them.
pub const LISTED_FILES_CAP: usize = 200;
/// Longest health reason shown.
const TEXT_CAP: usize = 200;

fn cap(s: &str) -> String {
    s.chars().take(TEXT_CAP).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct NzbFileSummary {
    pub parts: usize,
    /// Segment numbers missing between 1 and the highest listed.
    pub missing_parts: usize,
    pub encoded_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NzbSummary {
    pub files: usize,
    pub segments: usize,
    pub encoded_bytes: u64,
    pub listed: Vec<NzbFileSummary>,
}

impl NzbSummary {
    pub fn of(nzb: &Nzb) -> Self {
        NzbSummary {
            files: nzb.files.len(),
            segments: nzb.files.iter().map(|f| f.segments.len()).sum(),
            encoded_bytes: nzb.files.iter().fold(0u64, |a, f| a.saturating_add(f.encoded_bytes())),
            listed: nzb
                .files
                .iter()
                .take(LISTED_FILES_CAP)
                .map(|f| NzbFileSummary {
                    parts: f.segments.len(),
                    missing_parts: f.missing(),
                    encoded_bytes: f.encoded_bytes(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseFileSummary {
    pub size: u64,
    /// What the first bytes said it is: `rar`, `ebml`, `mp4`, `par2`, `other`, …
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaFileSummary {
    pub size: u64,
    pub parts: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseSummary {
    /// What the media file chosen is.
    pub kind: String,
    /// How it is posted: `file`, `split`, `rar`, `7z` or `zip`.
    pub packing: &'static str,
    pub compressed: bool,
    pub encrypted: bool,
    /// Every NZB file that could be probed.
    pub files: Vec<ReleaseFileSummary>,
    /// The posted files the media is read from (the file, every RAR volume, every split piece).
    pub media_files: Vec<MediaFileSummary>,
}

impl ReleaseSummary {
    pub fn of(r: &Release) -> Self {
        ReleaseSummary {
            kind: format!("{:?}", r.kind).to_lowercase(),
            packing: r.packed.packing.name(),
            compressed: r.packed.compressed,
            encrypted: r.packed.encrypted,
            files: r
                .files
                .iter()
                .take(LISTED_FILES_CAP)
                .map(|f| ReleaseFileSummary { size: f.size, kind: format!("{:?}", f.kind).to_lowercase() })
                .collect(),
            media_files: r
                .media_files
                .iter()
                .take(LISTED_FILES_CAP)
                .map(|m| MediaFileSummary { size: m.layout.size(), parts: m.layout.parts() })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HealthSummary {
    pub verdict: &'static str,
    pub missing: usize,
    pub sampled: usize,
    pub mbps: f64,
    pub reasons: Vec<String>,
}

impl HealthSummary {
    pub fn of(h: &Health) -> Self {
        HealthSummary {
            verdict: match h.verdict {
                Verdict::Ok => "ok",
                Verdict::Degraded => "degraded",
                Verdict::Failed => "failed",
            },
            missing: h.missing,
            sampled: h.sampled,
            mbps: h.mbps,
            reasons: h.reasons.iter().map(|r| cap(r)).collect(),
        }
    }
}

/// When a phase began, in milliseconds since the session was created.
#[derive(Debug, Clone, Serialize)]
pub struct PhaseStamp {
    pub phase: &'static str,
    pub at_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct FailureDiag {
    pub code: &'static str,
    /// What the user was told.
    pub message: String,
    /// What actually went wrong (the error's text), which the normal API never returns.
    pub detail: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Counters {
    pub segments_served: u64,
    pub build_failures: u64,
    pub segment_cache_bytes: usize,
    pub segment_cache_entries: usize,
    pub segments_building: usize,
    /// How long the last segment took, queueing included.
    pub last_build_ms: u64,
    /// Downloads of the file running now.
    pub downloads: usize,
    /// Whether a download was cut because a gap appeared.
    pub download_stopped: bool,
    /// Seek previews handed out (docs/specs/streaming.md §44).
    pub previews_served: u64,
}

/// What a release holds, by class; no name.
#[derive(Debug, Clone, Serialize)]
pub struct BrowseSummary {
    pub videos: usize,
    pub images: usize,
    pub books: usize,
    pub others: usize,
    /// The release holds more files than were looked into.
    pub truncated: bool,
    /// Pictures and parts of books handed to the page.
    pub viewed: u64,
}

impl BrowseSummary {
    pub fn of(c: &Contents, viewed: u64) -> Self {
        let [videos, images, books, others] = c.counts();
        BrowseSummary { videos, images, books, others, truncated: c.truncated, viewed }
    }
}

/// One session as the AI API shows it. The list view leaves out the long lists.
#[derive(Debug, Serialize)]
pub struct SessionDiag {
    pub id: String,
    /// Who started it (`user:<name>` or `api_key:<id>`).
    pub owner: String,
    pub indexer_id: i64,
    /// This start used what an earlier one learned.
    pub remembered: bool,
    pub created_at: i64,
    pub last_access_at: i64,
    pub age_s: i64,
    pub idle_s: i64,
    pub phase: &'static str,
    pub failure: Option<FailureDiag>,
    pub timeline: Vec<PhaseStamp>,
    /// What the current step is doing; on a failed session, what it was doing when it stopped.
    pub work: Option<Work>,
    /// Bytes taken from the media file so far.
    pub bytes_read: u64,
    /// Milliseconds since anything moved.
    pub quiet_ms: u64,
    pub nzb: Option<NzbSummary>,
    /// How much is read from an offline copy instead of Usenet: `all`, `part` or `none`.
    pub on_disk: Option<&'static str>,
    pub release: Option<ReleaseSummary>,
    /// The files of the release by class, once it is read.
    pub browse: Option<BrowseSummary>,
    pub health: Option<HealthSummary>,
    /// What the player got, with the release and track names left empty.
    pub ready: Option<StreamReady>,
    /// Duration of every segment in milliseconds (detail view only).
    pub plan_ms: Option<Vec<u64>>,
    pub counters: Counters,
}

impl SessionDiag {
    /// The list view: summaries without the per-file lists.
    pub fn trimmed(mut self) -> Self {
        if let Some(n) = self.nzb.as_mut() {
            n.listed.clear();
        }
        if let Some(r) = self.release.as_mut() {
            r.files.clear();
            r.media_files.clear();
        }
        self.plan_ms = None;
        self
    }
}

/// A session that is no longer running.
#[derive(Debug, Serialize)]
pub struct Ended {
    pub ended_at: i64,
    /// `stopped` (the user), `idle` (reaped), `left` (the page closed and its grace ran out),
    /// `replaced` (a left stream freed for a new one), `settings_changed`, `retried` (replaced by
    /// a new start of the same release after it failed).
    pub ended_by: &'static str,
    #[serde(flatten)]
    pub session: SessionDiag,
}

/// The sessions that ended, newest first; in memory only.
#[derive(Default)]
pub struct History {
    ring: Mutex<VecDeque<Ended>>,
}

impl History {
    pub fn push(&self, session: SessionDiag, ended_by: &'static str) {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        ring.push_front(Ended { ended_at: crate::now(), ended_by, session });
        ring.truncate(HISTORY_CAP);
    }

    /// Each ended session as `f` shows it, newest first.
    pub fn map<T>(&self, f: impl Fn(&Ended) -> T) -> Vec<T> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner).iter().map(f).collect()
    }

    pub fn to_json(&self) -> Vec<serde_json::Value> {
        let ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        ring.iter().filter_map(|e| serde_json::to_value(e).ok()).collect()
    }

    pub fn len(&self) -> usize {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
