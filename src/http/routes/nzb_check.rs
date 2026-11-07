//! Is a saved NZB still on Usenet? (docs/specs/nzb-library.md, availability). A sample of its articles
//! is asked about with `STAT` through the stream providers' pools: the first and last article of
//! every file and about one in fifty of the rest, at most [`MAX_SAMPLE`] in all, spaced out so the
//! check is slow and light. The answer is `ok`, `partial` (some are gone) or `expired` (all). A
//! check can be asked for, and one entry is checked every few minutes when the setting asks for it.
//! No name reaches a log or a notification.

use std::sync::OnceLock;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use tokio::sync::{Mutex, MutexGuard};

use super::nzb_library::{NzbEntry, entry_of, open};
use super::stream::load_providers;
use super::valid_id;
use crate::db::nzb_library as db;
use crate::http::auth::Principal;
use crate::http::{ApiError, AppState, ErrorBody};
use crate::notify::{self, Event, Kind};
use crate::usenet::fetch::FetchError;
use crate::usenet::nzb::{self, Nzb};

/// Articles asked about for one entry, at most.
const MAX_SAMPLE: usize = 60;
/// Between two questions: the check is meant to be slow.
const SPACING: Duration = Duration::from_millis(60);
/// Between two entries of the periodic check.
const EVERY: Duration = Duration::from_secs(300);
/// How long a check asked for from the page waits for the one before it. A check takes several
/// seconds; waiting for many of them ran into the request's 30 s limit, which answered a bare 504
/// and dropped the check half-way. Past this the page hears at once that it should try again.
const TURN_WAIT: Duration = Duration::from_secs(10);

/// One check at a time, whoever asks.
fn gate() -> &'static Mutex<()> {
    static GATE: OnceLock<Mutex<()>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(()))
}

/// The gate, waiting at most `wait` for it (`None`: as long as it takes). `None` when the wait ran out.
async fn take_turn(gate: &Mutex<()>, wait: Option<Duration>) -> Option<MutexGuard<'_, ()>> {
    match wait {
        Some(w) => tokio::time::timeout(w, gate.lock()).await.ok(),
        None => Some(gate.lock().await),
    }
}

/// What to ask about: both ends of every file, then every fiftieth of what is left, up to the cap.
pub fn sample(nzb: &Nzb) -> Vec<String> {
    let mut ids = Vec::new();
    let mut inner = Vec::new();
    for f in &nzb.files {
        let n = f.segments.len();
        for (i, seg) in f.segments.iter().enumerate() {
            if i == 0 || i.saturating_add(1) == n {
                ids.push(seg.id.clone());
            } else if i.checked_rem(50) == Some(25) {
                inner.push(seg.id.clone());
            }
        }
    }
    ids.truncate(MAX_SAMPLE);
    let room = MAX_SAMPLE.saturating_sub(ids.len());
    // Spread what is left evenly over the room instead of cutting it off at the front.
    let step = inner.len().div_ceil(room.max(1)).max(1);
    ids.extend(inner.into_iter().step_by(step).take(room));
    ids
}

/// `ok`, `partial` or `expired` for `missing` of `sampled`.
pub fn verdict(sampled: usize, missing: usize) -> &'static str {
    if missing == 0 {
        "ok"
    } else if missing >= sampled {
        "expired"
    } else {
        "partial"
    }
}

/// Checks entry `id` and stores the answer. `None`: the providers could not be asked (too many
/// questions went unanswered), which says nothing about the NZB. `wait` bounds the wait for another
/// check to finish; past it the answer is 409 `check_busy`.
pub async fn check_entry(st: &AppState, id: i64, wait: Option<Duration>) -> Result<Option<&'static str>, ApiError> {
    let row = db::sealed(&st.db, id).await?.ok_or(ApiError::NOT_FOUND)?;
    let before = db::get(&st.db, id).await?.and_then(|e| e.avail_state);
    let (bytes, _) = open(st, id, row).await.ok_or(ApiError::INTERNAL)?;
    let now = crate::now();
    let (parsed, posted) = {
        let bytes = bytes.clone();
        tokio::task::spawn_blocking(move || (nzb::parse(&bytes).ok(), nzb::oldest_post_date(&bytes, now))).await?
    };
    if let Some(at) = posted {
        db::set_posted_at(&st.db, id, at).await?;
    }
    let parsed = parsed.ok_or(ApiError::INTERNAL)?;
    let providers = load_providers(st).await?;
    let fetcher = st
        .streams
        .fetcher(&providers)
        .await
        .map_err(|_| ApiError::invalid("Set up a Usenet provider in the settings first."))?;
    let _one_at_a_time = take_turn(gate(), wait).await.ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "check_busy",
            "Other checks are still running. Try again in a minute.",
        )
    })?;
    let ids = sample(&parsed);
    let (mut asked, mut missing, mut unknown) = (0usize, 0usize, 0usize);
    for message_id in &ids {
        match fetcher.stat_providers(message_id).await {
            Ok(true) => asked = asked.saturating_add(1),
            Ok(false) => {
                asked = asked.saturating_add(1);
                missing = missing.saturating_add(1);
            }
            Err(FetchError::Unavailable | FetchError::Missing) => unknown = unknown.saturating_add(1),
        }
        tokio::time::sleep(SPACING).await;
    }
    if asked == 0 || unknown > asked {
        return Ok(None);
    }
    let state = verdict(asked, missing);
    db::set_availability(
        &st.db,
        id,
        state,
        crate::now(),
        i64::try_from(asked).unwrap_or(i64::MAX),
        i64::try_from(missing).unwrap_or(i64::MAX),
    )
    .await?;
    // Worth telling once, when it turns bad: not at every check of an entry that is already known gone.
    if state != "ok" && before.as_deref() != Some(state) {
        notify::raise(Event::new(Kind::LibraryRotted).detail(state));
    }
    Ok(Some(state))
}

/// Asks whether a saved NZB is still on Usenet now.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/{id}/check", tag = "nzb-library",
    params(("id" = i64, Path)),
    responses(
        (status = 200, body = NzbEntry),
        (status = 400, body = ErrorBody, description = "No Usenet provider is set up"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "Other checks are still running"),
        (status = 502, body = ErrorBody, description = "The providers could not be asked"),
    ),
)]
pub async fn check_saved_nzb(
    State(st): State<AppState>,
    _: Principal,
    Path(id): Path<i64>,
) -> Result<Json<NzbEntry>, ApiError> {
    let id = valid_id(id)?;
    if check_entry(&st, id, Some(TURN_WAIT)).await?.is_none() {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "providers_unreachable",
            "The Usenet providers could not be asked. Try again later.",
        ));
    }
    Ok(Json(entry_of(&st, id).await?))
}

/// Checks one entry every few minutes, the one checked longest ago, while the setting asks for it.
pub fn spawn_checker(st: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            let Ok(limits) = crate::db::usenet::stream_limits(&st.db).await else { continue };
            if limits.library_check_days == 0 {
                continue;
            }
            let before = crate::now().saturating_sub(limits.library_check_days.saturating_mul(86_400));
            let Ok(Some(id)) = db::next_to_check(&st.db, before).await else { continue };
            if let Err(e) = check_entry(&st, id, None).await {
                tracing::debug!(error = %e.code, "a library check did not finish");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usenet::nzb::{NzbFile, Segment};

    fn file(segments: usize) -> NzbFile {
        NzbFile {
            subject: "s".into(),
            poster: "p".into(),
            groups: vec![],
            segments: (1..=segments)
                .map(|n| Segment { number: u32::try_from(n).unwrap(), bytes: 1, id: format!("{segments}-{n}@t") })
                .collect(),
        }
    }

    #[test]
    fn a_sample_holds_both_ends_of_every_file_and_a_few_from_between() {
        let nzb = Nzb::new(vec![file(1), file(2), file(400)]);
        let ids = sample(&nzb);
        for end in ["1-1@t", "2-1@t", "2-2@t", "400-1@t", "400-400@t"] {
            assert!(ids.contains(&end.to_owned()), "{end}");
        }
        assert!(ids.len() <= MAX_SAMPLE);
        assert!(ids.len() > 5, "some from between: {}", ids.len());
        let huge = Nzb::new((0..100).map(|_| file(300)).collect());
        assert_eq!(sample(&huge).len(), MAX_SAMPLE);
    }

    #[tokio::test]
    async fn a_check_from_the_page_waits_its_turn_only_so_long() {
        let gate = std::sync::Arc::new(Mutex::new(()));
        let held = gate.lock().await;
        let wait = Duration::from_millis(50);
        let started = std::time::Instant::now();
        assert!(take_turn(&gate, Some(wait)).await.is_none(), "busy: it gives up");
        assert!(started.elapsed() >= wait && started.elapsed() < Duration::from_secs(5));
        assert!(TURN_WAIT < Duration::from_secs(30), "inside the request's time limit");
        drop(held);
        assert!(take_turn(&gate, Some(wait)).await.is_some(), "free: it runs");
        // The periodic check waits as long as it takes.
        let held = gate.lock().await;
        let waiting = tokio::spawn({
            let gate = std::sync::Arc::clone(&gate);
            async move { take_turn(&gate, None).await.is_some() }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!waiting.is_finished());
        drop(held);
        assert!(waiting.await.unwrap());
    }

    #[test]
    fn what_is_missing_decides_the_word() {
        assert_eq!(verdict(10, 0), "ok");
        assert_eq!(verdict(10, 3), "partial");
        assert_eq!(verdict(10, 10), "expired");
        assert_eq!(verdict(0, 0), "ok");
    }
}
