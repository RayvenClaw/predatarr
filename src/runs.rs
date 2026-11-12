//! How each run of the server ended (docs/SPEC.md §7.13). A restart leaves nothing behind by
//! itself: the log ring is memory, the stored log is written a second late, and a panic outside a
//! request aborts the process. Under `restart: unless-stopped` a crash then looks like any other
//! restart, and nobody can tell afterwards which it was.
//!
//! So the data directory holds a small journal, `runs.json`: one entry per start, marked `stopped`
//! when the server ends by itself (`failed` when it gives up with an error), with a sign of life a
//! minute. An entry still open at the next start ended some other way: with a `panic` when the panic hook left its note (`last-panic.json`,
//! written before the abort), else it is `lost` (killed, out of memory, power loss).
//!
//! It is a file, not a table: a restored database must not bring an old run back as a crash, and
//! the journal has to outlive whatever is wrong with the database.

use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The journal, in the data directory.
pub const FILE: &str = "runs.json";
/// What the panic hook leaves for the next start, in the data directory.
pub const PANIC_FILE: &str = "last-panic.json";
/// Runs kept, the newest first.
const KEEP: usize = 50;
/// How often a run says it is alive, so a lost one ended at most this long after `last_seen_at`.
const HEARTBEAT: Duration = Duration::from_secs(60);
/// Far past what [`KEEP`] runs take: a larger file is not this journal.
const MAX_FILE_BYTES: u64 = 256 * 1024;
const MESSAGE_MAX: usize = 400;
const LOCATION_MAX: usize = 120;
/// How long after a start the end of the run before it counts as a problem.
pub const UNCLEAN_SHOWN_SECS: i64 = 86_400;

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = RunEnding)]
pub enum Ending {
    /// The server stopped by itself: a stop signal, then everything written out.
    Stopped,
    /// The server gave up with an error of its own (a port in use, a migration that failed);
    /// `detail` has it.
    Failed,
    /// A panic outside a request ended the process; `detail` has its message.
    Panic,
    /// Nothing was written at the end: killed, out of memory, power loss, or a crash outside
    /// predatarr's own code.
    Lost,
}

impl Ending {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Panic => "panic",
            Self::Lost => "lost",
        }
    }
}

/// One run of the server, from its start to its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Run {
    pub started_at: i64,
    pub version: String,
    /// The commit the image was built from (12 characters), when the build said.
    pub commit: Option<String>,
    /// When it last said it was alive (once a minute).
    pub last_seen_at: i64,
    /// `null` while it runs. A `lost` run has its `last_seen_at` here: it ended within a minute of it.
    pub ended_at: Option<i64>,
    /// `null` while it runs.
    pub ending: Option<Ending>,
    /// A panic's message and where it happened, or the error a run gave up with; credentials replaced.
    pub detail: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct PanicNote {
    at: i64,
    message: String,
    location: String,
}

fn clip(s: &str, max: usize) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).take(max).collect();
    if s.chars().count() > max { format!("{clean}…") } else { clean }
}

fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    file.write_all(body)
}

/// At most `max` bytes of a small file; `None` when it is missing, larger or unreadable.
fn read_small(path: &Path, max: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut body = Vec::new();
    file.take(max + 1).read_to_end(&mut body).ok()?;
    (body.len() as u64 <= max).then_some(body)
}

/// Called by the panic hook right before the process aborts: leaves the panic where the next start
/// finds it. Nothing in here waits or can panic.
pub fn note_panic(path: &Path, message: &str, location: &str, now: i64) {
    let note = PanicNote { at: now, message: clip(message, MESSAGE_MAX), location: clip(location, LOCATION_MAX) };
    if let Ok(body) = serde_json::to_vec(&note) {
        let _ = write_private(path, &body);
    }
}

/// The note a panic left, removed once read. The text is a panic's own, so credentials in it are
/// replaced like in a stored log line.
fn take_panic(path: &Path) -> Option<(i64, String)> {
    let body = read_small(path, 16 * 1024);
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    let note: PanicNote = serde_json::from_slice(&body?).ok()?;
    let text = format!("{} ({})", clip(&note.message, MESSAGE_MAX), clip(&note.location, LOCATION_MAX));
    Some((note.at, crate::http::routes::ai::scrub(&text).into_owned()))
}

/// The journal of one data directory, the newest run first: `runs[0]` is this one.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    runs: Vec<Run>,
    /// The last write failed; said once, not every minute.
    write_failed: bool,
}

impl Journal {
    /// Read `data_dir`'s journal, close the run a process before this one left open and start a
    /// new one. A journal that cannot be read starts empty: it is evidence, never a reason not to
    /// start.
    pub fn begin(data_dir: &Path, version: &str, commit: Option<&str>, now: i64) -> Self {
        let path = data_dir.join(FILE);
        let mut runs: Vec<Run> =
            read_small(&path, MAX_FILE_BYTES).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut panic = take_panic(&data_dir.join(PANIC_FILE));
        for run in runs.iter_mut().filter(|r| r.ending.is_none()) {
            // Only the newest open run can be the one that panicked.
            match panic.take() {
                Some((at, text)) => {
                    run.ending = Some(Ending::Panic);
                    run.ended_at = Some(at.max(run.started_at));
                    run.detail = Some(text);
                }
                None => {
                    run.ending = Some(Ending::Lost);
                    run.ended_at = Some(run.last_seen_at.max(run.started_at));
                }
            }
        }
        runs.insert(
            0,
            Run {
                started_at: now,
                version: clip(version, 40),
                commit: commit.map(|c| clip(c, 40)),
                last_seen_at: now,
                ended_at: None,
                ending: None,
                detail: None,
            },
        );
        runs.truncate(KEEP);
        let mut journal = Self { path, runs, write_failed: false };
        journal.save();
        journal
    }

    /// The runs, the newest (this one) first.
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// The run before this one, when it did not end by itself and this one started less than
    /// [`UNCLEAN_SHOWN_SECS`] ago.
    pub fn unclean(&self, now: i64) -> Option<&Run> {
        let (this, before) = (self.runs.first()?, self.runs.get(1)?);
        let fresh = now - this.started_at < UNCLEAN_SHOWN_SECS;
        (fresh && matches!(before.ending, Some(Ending::Failed | Ending::Panic | Ending::Lost))).then_some(before)
    }

    /// This run is alive at `now`.
    pub fn seen(&mut self, now: i64) {
        if let Some(run) = self.runs.first_mut().filter(|r| r.ending.is_none()) {
            run.last_seen_at = now.max(run.last_seen_at);
            self.save();
        }
    }

    /// This run ends by itself at `now`.
    pub fn stop(&mut self, now: i64) {
        self.end(now, Ending::Stopped, None);
    }

    /// This run gives up at `now` with `error`.
    pub fn fail(&mut self, now: i64, error: &str) {
        let text = clip(error, MESSAGE_MAX);
        self.end(now, Ending::Failed, Some(crate::http::routes::ai::scrub(&text).into_owned()));
    }

    fn end(&mut self, now: i64, ending: Ending, detail: Option<String>) {
        if let Some(run) = self.runs.first_mut().filter(|r| r.ending.is_none()) {
            run.last_seen_at = now.max(run.last_seen_at);
            run.ended_at = Some(run.last_seen_at);
            run.ending = Some(ending);
            run.detail = detail;
            self.save();
        }
    }

    /// Written beside the journal and moved over it, so a reader never finds half a file.
    fn save(&mut self) {
        let tmp = self.path.with_extension("json.tmp");
        let written = serde_json::to_vec(&self.runs)
            .map_err(std::io::Error::other)
            .and_then(|body| write_private(&tmp, &body))
            .and_then(|()| std::fs::rename(&tmp, &self.path));
        match written {
            Ok(()) => self.write_failed = false,
            Err(e) if !self.write_failed => {
                self.write_failed = true;
                tracing::warn!(error = %e, "writing the run journal failed; how this run ends may go unrecorded");
            }
            Err(_) => {}
        }
    }
}

static JOURNAL: OnceLock<Mutex<Journal>> = OnceLock::new();

fn with<R>(f: impl FnOnce(&mut Journal) -> R) -> Option<R> {
    JOURNAL.get().map(|j| f(&mut j.lock().unwrap_or_else(|e| e.into_inner())))
}

/// Start this process's entry in `data_dir`'s journal (once per process) and tell the panic hook
/// where to leave its note. Called before the database is opened, so a start that dies in a
/// migration is on record too.
pub fn begin(data_dir: &Path) {
    crate::panics::note_to(data_dir.join(PANIC_FILE));
    let journal = Journal::begin(data_dir, crate::version::VERSION, crate::version::short_commit(), crate::now());
    let _ = JOURNAL.set(Mutex::new(journal));
}

/// Say in the log how the run before this one ended, when it did not end by itself. Called once the
/// stored log is running, so the line outlives this run too.
pub fn report() {
    let Some(Some(before)) = with(|j| j.runs().get(1).cloned()) else { return };
    match before.ending {
        Some(Ending::Panic) => tracing::error!(
            started_at = before.started_at,
            ended_at = before.ended_at,
            version = before.version,
            detail = before.detail,
            "the run before this one ended with a panic"
        ),
        Some(Ending::Failed) => tracing::warn!(
            started_at = before.started_at,
            ended_at = before.ended_at,
            version = before.version,
            detail = before.detail,
            "the run before this one gave up with an error"
        ),
        Some(Ending::Lost) => tracing::warn!(
            started_at = before.started_at,
            last_seen_at = before.last_seen_at,
            version = before.version,
            "the run before this one ended without a clean stop (killed, out of memory or power loss)"
        ),
        _ => {}
    }
}

/// Keep saying this run is alive.
pub fn start_heartbeat() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(HEARTBEAT);
        tick.tick().await;
        loop {
            tick.tick().await;
            let _ = tokio::task::spawn_blocking(|| with(|j| j.seen(crate::now()))).await;
        }
    });
}

/// The server ends by itself.
pub fn finish() {
    with(|j| j.stop(crate::now()));
}

/// The server gives up with `error`. Nothing happens before [`begin`]: an error in the
/// configuration never gets as far as a data directory.
pub fn fail(error: &str) {
    with(|j| j.fail(crate::now(), error));
}

/// The newest `limit` runs, this one first. Empty when no journal was started (the tests, the
/// command line tools).
pub fn recent(limit: usize) -> Vec<Run> {
    with(|j| j.runs().iter().take(limit).cloned().collect()).unwrap_or_default()
}

/// How the run before this one ended, while that is a problem to show (see [`Journal::unclean`]).
pub fn unclean(now: i64) -> Option<Run> {
    with(|j| j.unclean(now).cloned()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begin(dir: &Path, now: i64) -> Journal {
        Journal::begin(dir, "1.2.3", Some("abcdef012345"), now)
    }

    fn reread(dir: &Path) -> Vec<Run> {
        serde_json::from_slice(&std::fs::read(dir.join(FILE)).unwrap()).unwrap()
    }

    #[test]
    fn a_run_that_stops_by_itself_is_stopped_and_the_next_one_has_nothing_to_report() {
        let tmp = crate::testutil::tempdir().unwrap();
        let mut first = begin(tmp.path(), 1_000);
        assert_eq!(first.runs().len(), 1);
        assert_eq!((first.runs()[0].ending, first.runs()[0].ended_at), (None, None));
        first.seen(1_060);
        first.stop(1_100);
        let second = begin(tmp.path(), 1_200);
        let before = &second.runs()[1];
        assert_eq!((before.ending, before.ended_at, before.last_seen_at), (Some(Ending::Stopped), Some(1_100), 1_100));
        assert_eq!(second.unclean(1_300), None);
        assert_eq!(second.runs()[0].commit.as_deref(), Some("abcdef012345"));
        assert_eq!(reread(tmp.path()), second.runs());
    }

    #[test]
    fn a_run_nothing_ended_is_lost_at_its_last_sign_of_life() {
        let tmp = crate::testutil::tempdir().unwrap();
        let mut first = begin(tmp.path(), 1_000);
        first.seen(1_060);
        first.seen(1_120);
        drop(first);
        let second = begin(tmp.path(), 5_000);
        let before = second.unclean(5_001).expect("an unclean end");
        assert_eq!((before.ending, before.ended_at, &before.detail), (Some(Ending::Lost), Some(1_120), &None));
        // A day after this start it is history, not a problem.
        assert!(second.unclean(5_000 + UNCLEAN_SHOWN_SECS - 1).is_some());
        assert_eq!(second.unclean(5_000 + UNCLEAN_SHOWN_SECS), None);
        // And only the run right before counts.
        let third = begin(tmp.path(), 6_000);
        assert_eq!(third.runs()[1].ending, Some(Ending::Lost), "nobody stopped the second one either");
        let mut fourth = begin(tmp.path(), 7_000);
        fourth.stop(7_100);
        assert_eq!(begin(tmp.path(), 8_000).unclean(8_001), None);
    }

    #[test]
    fn a_panic_leaves_its_message_for_the_next_start_with_credentials_replaced() {
        let tmp = crate::testutil::tempdir().unwrap();
        let first = begin(tmp.path(), 1_000);
        let note = tmp.path().join(PANIC_FILE);
        note_panic(
            &note,
            "called `Result::unwrap()` on an `Err` value: https://indexer.test/api?apikey=0123456789abcdef0123456789abcdef\nsecond line",
            "src/hunt/cycle.rs:10:5",
            1_090,
        );
        drop(first);
        let second = begin(tmp.path(), 2_000);
        let before = second.unclean(2_001).expect("an unclean end");
        assert_eq!((before.ending, before.ended_at), (Some(Ending::Panic), Some(1_090)));
        let detail = before.detail.as_deref().unwrap();
        assert!(detail.contains("Result::unwrap()") && detail.ends_with("(src/hunt/cycle.rs:10:5)"), "{detail}");
        assert!(!detail.contains("0123456789abcdef") && !detail.contains('\n'), "{detail}");
        assert!(!note.exists(), "read once");
        // The note is gone, so the run after is not blamed for it.
        let third = begin(tmp.path(), 3_000);
        assert_eq!(third.runs()[1].ending, Some(Ending::Lost));
        assert_eq!(third.runs()[2].ending, Some(Ending::Panic));
    }

    #[test]
    fn a_run_that_gives_up_says_why_and_counts_as_unclean() {
        let tmp = crate::testutil::tempdir().unwrap();
        let mut first = begin(tmp.path(), 1_000);
        first.fail(1_005, "binding 0.0.0.0:9797: Address in use (http://user:hunter2@proxy.test/)");
        first.stop(1_010);
        assert_eq!(first.runs()[0].ending, Some(Ending::Failed), "an ended run stays as it ended");
        let second = begin(tmp.path(), 1_100);
        let before = second.unclean(1_101).expect("an unclean end");
        assert_eq!((before.ending, before.ended_at), (Some(Ending::Failed), Some(1_005)));
        let detail = before.detail.as_deref().unwrap();
        assert!(detail.starts_with("binding 0.0.0.0:9797") && !detail.contains("hunter2"), "{detail}");
    }

    #[test]
    fn the_journal_is_private_bounded_and_survives_a_file_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::testutil::tempdir().unwrap();
        for now in 0..(KEEP as i64 + 5) {
            begin(tmp.path(), 1_000 + now).stop(1_000 + now);
        }
        let runs = reread(tmp.path());
        assert_eq!(runs.len(), KEEP);
        assert_eq!(runs[0].started_at, 1_000 + KEEP as i64 + 4, "newest first");
        let mode = std::fs::metadata(tmp.path().join(FILE)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!tmp.path().join("runs.json.tmp").exists());

        // Not a journal, an over-long panic note, a note that is no JSON: each start still works.
        std::fs::write(tmp.path().join(FILE), b"{ not json").unwrap();
        std::fs::write(tmp.path().join(PANIC_FILE), b"nonsense").unwrap();
        let fresh = begin(tmp.path(), 9_000);
        assert_eq!(fresh.runs().len(), 1);
        assert!(!tmp.path().join(PANIC_FILE).exists());
        std::fs::write(tmp.path().join(FILE), vec![b' '; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert_eq!(begin(tmp.path(), 9_100).runs().len(), 1);
        note_panic(&tmp.path().join(PANIC_FILE), &"x".repeat(5_000), &"y".repeat(5_000), 9_150);
        let after = begin(tmp.path(), 9_200);
        let detail = after.runs()[1].detail.clone().unwrap();
        assert!(detail.chars().count() <= MESSAGE_MAX + LOCATION_MAX + 5, "{}", detail.len());
    }

    #[test]
    fn a_directory_that_cannot_be_written_does_not_stop_the_start() {
        let tmp = crate::testutil::tempdir().unwrap();
        let gone = tmp.path().join("missing");
        let mut journal = begin(&gone, 1_000);
        assert!(journal.write_failed);
        journal.seen(1_060);
        journal.stop(1_100);
        assert_eq!(journal.runs()[0].ending, Some(Ending::Stopped));
    }
}
