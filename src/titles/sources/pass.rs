//! The IMDb pass: download, filter, store, remember (docs/specs/language-titles.md §5.2).

use std::io::BufReader;
use std::time::Duration;

use flate2::read::GzDecoder;
use reqwest::StatusCode;
use reqwest::header::{ETAG, IF_NONE_MATCH, LAST_MODIFIED};

use super::imdb::{self, AKAS_PATH, ChannelReader, MAX_COMPRESSED, ParseError};
use super::wikidata;
use crate::db::titles as db;
use crate::titles::Titles;
use crate::titles::lang::Langs;

/// A whole pass must end within this; a slower one is abandoned and the old rows kept.
const PASS_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No enabled instance or nothing to look up.
    Nothing,
    /// The dataset is unchanged and the library has not gained titles.
    NotModified,
    Updated {
        items: usize,
        aliases: usize,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum PassError {
    #[error("database")]
    Db(#[from] sqlx::Error),
    #[error("the dataset host could not be reached")]
    Network,
    #[error("the dataset host answered {0}")]
    Status(u16),
    #[error("the dataset is larger than expected")]
    TooLarge,
    #[error("the dataset could not be read")]
    Format,
    #[error("the pass took too long")]
    Timeout,
}

impl PassError {
    /// A stable code with no URL, body or path in it.
    pub fn code(&self) -> String {
        match self {
            Self::Db(_) => "internal".into(),
            Self::Network => "unreachable".into(),
            Self::Status(s) => format!("http_{s}"),
            Self::TooLarge => "too_large".into(),
            Self::Format => "unreadable".into(),
            Self::Timeout => "timeout".into(),
        }
    }
}

/// Run one pass and record how it went. Never panics, never leaves half-written rows.
pub async fn run(t: &Titles) -> Result<Outcome, PassError> {
    let now = crate::now();
    let result = match tokio::time::timeout(PASS_TIMEOUT, pass(t, now)).await {
        Ok(r) => r,
        Err(_) => Err(PassError::Timeout),
    };
    if let Err(e) = &result {
        let mut state = db::source_state(t.db(), "imdb").await?;
        state.last_pass_at = Some(now);
        state.status = "error".into();
        state.last_error = Some(e.code());
        db::put_source_state(t.db(), &state).await?;
        tracing::warn!(error = %e, "the IMDb title pass failed; the old titles are kept");
    }
    result
}

async fn pass(t: &Titles, now: i64) -> Result<Outcome, PassError> {
    let (instances, langs) = t.imdb_instances().await?;
    if instances.is_empty() {
        return Ok(Outcome::Nothing);
    }
    let wanted = db::imdb_wanted(t.db(), &instances).await?;
    if wanted.is_empty() {
        return Ok(Outcome::Nothing);
    }
    let hash = imdb::wanted_hash(&wanted, langs);
    let mut state = db::source_state(t.db(), "imdb").await?;
    let url = format!("{}{AKAS_PATH}", t.imdb_base());
    let mut req = t.http().reqwest().get(&url);
    if let (Some(etag), true) = (&state.etag, state.wanted_hash.as_deref() == Some(hash.as_str())) {
        req = req.header(IF_NONE_MATCH, etag);
    }
    let mut resp = req.send().await.map_err(|_| PassError::Network)?;
    state.last_pass_at = Some(now);
    if resp.status() == StatusCode::NOT_MODIFIED {
        state.status = "ok".into();
        state.last_error = None;
        state.last_ok_at = Some(now);
        db::put_source_state(t.db(), &state).await?;
        return Ok(Outcome::NotModified);
    }
    if resp.status() != StatusCode::OK {
        return Err(PassError::Status(resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > MAX_COMPRESSED) {
        return Err(PassError::TooLarge);
    }
    let etag = resp.headers().get(ETAG).and_then(|v| v.to_str().ok()).map(|s| s.chars().take(200).collect::<String>());
    let modified = resp
        .headers()
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(100).collect::<String>());

    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let for_parse = wanted.clone();
    let parse = tokio::task::spawn_blocking(move || {
        imdb::parse(BufReader::with_capacity(1 << 16, GzDecoder::new(ChannelReader::new(rx))), &for_parse, langs)
    });
    let mut received = 0u64;
    let mut too_large = false;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                received += chunk.len() as u64;
                if received > MAX_COMPRESSED {
                    too_large = true;
                    break;
                }
                if tx.send(Ok(chunk.to_vec())).await.is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => {
                let _ = tx.send(Err(())).await;
                break;
            }
        }
    }
    drop(tx);
    let parsed = parse.await.map_err(|_| PassError::Format)?;
    if too_large {
        return Err(PassError::TooLarge);
    }
    let parsed = parsed.map_err(|e| match e {
        ParseError::TooLarge => PassError::TooLarge,
        ParseError::Header | ParseError::Read => PassError::Format,
    })?;

    let touched: Vec<i64> = wanted.values().flatten().copied().collect();
    db::replace_source_aliases(t.db(), "imdb", &touched, &parsed.found, now).await?;
    state.etag = etag;
    state.last_modified = modified;
    state.last_ok_at = Some(now);
    state.status = "ok".into();
    state.last_error = None;
    state.rows_kept = parsed.found.len() as i64;
    state.wanted_hash = Some(hash);
    db::put_source_state(t.db(), &state).await?;
    tracing::info!(
        items = touched.len(),
        aliases = parsed.found.len(),
        skipped = parsed.skipped_lines,
        "IMDb titles updated"
    );
    Ok(Outcome::Updated { items: touched.len(), aliases: parsed.found.len() })
}

/// How the Wikidata pass went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikidataReport {
    pub asked: usize,
    pub hit: usize,
}

/// Items asked about in one pass: ten requests of [`wikidata::BATCH`].
const WIKIDATA_PER_PASS: usize = 10 * wikidata::BATCH;

pub async fn run_wikidata(t: &Titles) -> Result<WikidataReport, PassError> {
    let now = crate::now();
    let mut state = db::source_state(t.db(), "wikidata").await?;
    let result = wikidata_pass(t, now).await;
    state.last_pass_at = Some(now);
    match &result {
        Ok(r) => {
            state.status = "ok".into();
            state.last_ok_at = Some(now);
            state.last_error = None;
            state.rows_kept = r.hit as i64;
        }
        Err(e) => {
            state.status = "error".into();
            state.last_error = Some(e.code());
            tracing::warn!(error = %e, "the Wikidata title pass failed");
        }
    }
    db::put_source_state(t.db(), &state).await?;
    result
}

async fn wikidata_pass(t: &Titles, now: i64) -> Result<WikidataReport, PassError> {
    let (instances, langs) = t.wikidata_instances().await?;
    if instances.is_empty() {
        return Ok(WikidataReport { asked: 0, hit: 0 });
    }
    let candidates = db::wikidata_candidates(t.db(), &instances, now, WIKIDATA_PER_PASS).await?;
    let (mut asked, mut hit) = (0, 0);
    for (n, batch) in candidates.chunks(wikidata::BATCH).enumerate() {
        if n > 0 {
            tokio::time::sleep(t.wikidata_delay()).await;
        }
        let ids: Vec<i64> = batch.iter().map(|c| c.media_id).collect();
        let fetched = fetch_wikidata(t, batch, langs).await;
        let parsed = match fetched {
            Ok(p) => p,
            Err(e) => {
                db::put_gaps(t.db(), "wikidata", &ids, "error", now).await?;
                return Err(e);
            }
        };
        db::replace_source_aliases(t.db(), "wikidata", &ids, &parsed.found, now).await?;
        let missing: Vec<i64> = ids.iter().copied().filter(|i| !parsed.hit.contains(i)).collect();
        db::put_gaps(t.db(), "wikidata", &missing, "none", now).await?;
        asked += ids.len();
        hit += parsed.hit.len();
    }
    Ok(WikidataReport { asked, hit })
}

async fn fetch_wikidata(
    t: &Titles,
    batch: &[wikidata::Candidate],
    langs: Langs,
) -> Result<wikidata::Parsed, PassError> {
    let url = format!("{}{}", t.wikidata_base(), wikidata::PATH);
    let mut resp = t
        .http()
        .reqwest()
        .get(&url)
        .query(&[("query", wikidata::query(batch, langs).as_str())])
        .header(reqwest::header::ACCEPT, "application/sparql-results+json")
        .header(reqwest::header::USER_AGENT, t.user_agent())
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|_| PassError::Network)?;
    if resp.status() == StatusCode::TOO_MANY_REQUESTS || resp.status() == StatusCode::SERVICE_UNAVAILABLE {
        return Err(PassError::Status(resp.status().as_u16()));
    }
    if resp.status() != StatusCode::OK {
        return Err(PassError::Status(resp.status().as_u16()));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| PassError::Network)? {
        if body.len() + chunk.len() > wikidata::MAX_BODY {
            return Err(PassError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    wikidata::parse(&body, batch, langs).map_err(|_| PassError::Format)
}
