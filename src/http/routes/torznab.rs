//! `/torznab/{instance}/{indexer}/…`: the Newznab/Torznab endpoint the *arr talk to
//! (docs/specs/indexer-proxy.md §5). Not part of the JSON API: its own credential (a per-instance
//! proxy key, or the unguessable download token), XML errors, never a session or predatarr API key.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, HOST, LOCATION, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::arr::ArrKind;
use crate::db::indexers::{self as db, ArrRequestAdd, IndexerRow, LinkRow, ReleaseAdd, RequestAdd};
use crate::dub::WHOLE_TITLE;
use crate::filter::language::Unsure;
use crate::filter::service::{Feed, Inst, Mark};
use crate::http::AppState;
use crate::http::auth::PeerIp;
use crate::http::error::RawResponse;
use crate::indexers::params::{Kind, Mode, ParamError, Query};
use crate::indexers::service::LinkSame;
use crate::indexers::service::{Answered, LinkRefused};
use crate::indexers::stats;
use crate::indexers::sync;
use crate::indexers::upstream::{self, Caller, Identity, MAGNET_TYPE, NZB_RULES, TORRENT_RULES};
use crate::indexers::xml::{self, Page};
use crate::indexers::{Origin, ProxyError};
use crate::indexers::{audio, combine, complete, elsewhere, multi};
use crate::rules::LangRef;
use crate::settings::FilterMode;
use crate::titles::belongs::{Belongs, ItemNames, is_bonus_disc};
use crate::titles::film::{self, Wanted};
use crate::titles::index::{Ctx as TitleCtx, MediaKind, Verdict as TitleVerdict, release_names, release_names_dated};
use crate::titles::normalize::Scratch;
use crate::titles::plan;

const MAX_QUERY: usize = 4096;
/// Release files are kept this long, up to this size, so a retried grab is not a second grab.
const FILE_CACHE_SECS: i64 = 600;
const FILE_CACHE_MAX: usize = 8 * 1024 * 1024;
/// The *arr stops paging a search after this many results (release-filter spec §13 P2).
const ARR_MAX_RESULTS: u32 = 1000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/torznab/{instance}/{indexer}/api", get(api))
        .route("/torznab/{instance}/{indexer}/dl/{token}", get(download))
        .route("/torznab/client/{client}/{indexer}/api", get(client_api))
        .route("/torznab/client/{client}/{indexer}/dl/{token}", get(client_download))
        .route("/torznab/nzb/{instance}/{token}", get(super::sendto::push_download))
}

fn reply(status: StatusCode, body: String, extra: &[(&'static str, String)]) -> Response {
    let mut resp = (status, body).into_response();
    let h = resp.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml; charset=utf-8"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    for (k, v) in extra {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(*k, v);
        }
    }
    resp.extensions_mut().insert(RawResponse);
    resp
}

fn xml_error(status: StatusCode, code: u16, description: &str) -> Response {
    reply(status, xml::error_xml(code, description), &[])
}

fn retry_error(status: StatusCode, description: &str, retry_after: u64) -> Response {
    reply(status, xml::error_xml(900, description), &[(RETRY_AFTER.as_str(), retry_after.max(1).to_string())])
}

/// Unknown instance, unknown or unlinked indexer and a wrong key all look the same.
fn denied() -> Response {
    xml_error(StatusCode::UNAUTHORIZED, 100, "Incorrect user credentials")
}

fn param_error(e: ParamError) -> Response {
    xml_error(StatusCode::BAD_REQUEST, e.code(), e.text())
}

/// What the *arr gets when predatarr cannot answer from the indexer: a valid, empty page. An error
/// would make the *arr mark the indexer failed and stop using it for minutes to hours (spec §12.4);
/// predatarr keeps the indexer's health itself (backoff, stale answers, the hunt's indexer gate).
fn unavailable(torrent: bool) -> Response {
    reply(StatusCode::OK, xml::page_xml(&Page::default(), torrent, |_| String::new()), &[stand_in()])
}

/// Marks an answer that stands in for one the indexer could not give.
fn stand_in() -> (&'static str, String) {
    ("x-predatarr-cache", "error".to_owned())
}

/// Caps when the indexer cannot be asked and nothing is cached: the last ones it gave, else plain
/// text search in the link's categories (what the *arr assumes of an indexer without caps).
fn fallback_caps(ix: &IndexerRow, allowed: &[u32]) -> xml::Caps {
    if let Some(caps) = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok()) {
        return caps;
    }
    let mode = |name: &str, params: &[&str]| xml::Mode {
        name: name.to_owned(),
        params: params.iter().map(|p| (*p).to_owned()).collect(),
    };
    xml::Caps {
        max: 100,
        default: 100,
        api_max: None,
        grab_max: None,
        modes: vec![mode("search", &["q"]), mode("tv-search", &["q", "season", "ep"]), mode("movie-search", &["q"])],
        categories: allowed
            .iter()
            .map(|id| xml::Category { id: *id, name: id.to_string(), subs: Vec::new() })
            .collect(),
    }
}

/// The key must match the instance's proxy key. Constant time; a missing key compares against a
/// dummy so the answer does not reveal which instance ids exist.
fn key_matches(entry: Option<&crate::indexers::service::AuthEntry>, presented: &str) -> bool {
    let dummy = [0u8; 64];
    let exp: &[u8] = entry.map_or(&dummy[..], |e| e.key.as_slice());
    let equal = crate::hash::ct_eq(exp, presented.as_bytes());
    equal && entry.is_some()
}

/// Check the presented key against the instance's (throttled per IP): the refusal, if any.
fn refuse_key(
    st: &AppState,
    instance_id: i64,
    entry: Option<&crate::indexers::service::AuthEntry>,
    presented: Option<&str>,
    ip: IpAddr,
) -> Option<Response> {
    let user = format!("torznab:{instance_id}");
    let now = crate::now();
    if !key_matches(entry, presented.unwrap_or("")) {
        let locked = st.key_throttle.is_locked(&user, ip, now);
        st.key_throttle.record_failure(&user, ip, now);
        return Some(if locked {
            retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900)
        } else {
            denied()
        });
    }
    None
}

async fn authorize(
    st: &AppState,
    instance_id: i64,
    indexer_id: i64,
    presented: Option<&str>,
    ip: IpAddr,
) -> Result<(IndexerRow, LinkRow), Box<Response>> {
    let entry = match st.indexers.proxy_auth(instance_id, indexer_id).await {
        Ok(e) => e,
        Err(_) => return Err(Box::new(xml_error(StatusCode::INTERNAL_SERVER_ERROR, 900, "Internal error"))),
    };
    if let Some(refused) = refuse_key(st, instance_id, entry.as_deref(), presented, ip) {
        return Err(Box::new(refused));
    }
    let (ix, link) = entry
        .and_then(|e| e.pair.clone())
        .filter(|(ix, link)| ix.enabled && link.enabled)
        .ok_or_else(|| Box::new(denied()))?;
    st.indexers.touch_proxy_key(instance_id, crate::now());
    Ok((ix, link))
}

/// The links an instance's combined entry stands for (spec §5.6); none is a valid answer too.
async fn authorize_combined(
    st: &AppState,
    instance_id: i64,
    torrent: bool,
    presented: Option<&str>,
    ip: IpAddr,
) -> Result<Vec<(IndexerRow, LinkRow)>, Box<Response>> {
    let entry = match st.indexers.proxy_auth_combined(instance_id, torrent).await {
        Ok(e) => e,
        Err(_) => return Err(Box::new(xml_error(StatusCode::INTERNAL_SERVER_ERROR, 900, "Internal error"))),
    };
    if let Some(refused) = refuse_key(st, instance_id, entry.as_deref(), presented, ip) {
        return Err(Box::new(refused));
    }
    st.indexers.touch_proxy_key(instance_id, crate::now());
    Ok(entry.map(|e| e.pairs.clone()).unwrap_or_default())
}

async fn load_pair(st: &AppState, instance_id: i64, indexer_id: i64) -> Option<(IndexerRow, LinkRow)> {
    if instance_id < 1 || indexer_id < 1 {
        return None;
    }
    let ix = db::get(&st.db, indexer_id).await.ok().flatten()?;
    let link = db::get_link(&st.db, indexer_id, instance_id).await.ok().flatten()?;
    (ix.enabled && link.enabled).then_some((ix, link))
}

/// `scheme://host` the *arr used to reach us, for the download links in the answer: the scheme
/// is the one of the connection (plain http on the shared port, otherwise what the server speaks).
fn origin(st: &AppState, headers: &HeaderMap, clear: bool) -> Option<String> {
    let host = headers.get(HOST)?.to_str().ok()?;
    let scheme = if st.cfg.tls.enabled() && !clear { "https" } else { "http" };
    let url = url::Url::parse(&format!("{scheme}://{host}")).ok()?;
    (url.path() == "/" && url.query().is_none() && url.username().is_empty()).then(|| format!("{scheme}://{host}"))
}

fn x_cache(origin: Origin) -> (&'static str, String) {
    ("x-predatarr-cache", origin.as_str().to_owned())
}

/// What the last path segment names: one indexer's own entry, or an instance's combined entry
/// of one protocol. Anything else is treated as an indexer nobody has, so it looks the same as one.
enum Entry {
    One(i64),
    Combined { torrent: bool },
}

impl Entry {
    fn parse(segment: &str) -> Self {
        match segment {
            sync::TORRENT => Self::Combined { torrent: true },
            sync::USENET => Self::Combined { torrent: false },
            s if !s.is_empty() && s.len() <= 18 && s.bytes().all(|b| b.is_ascii_digit()) => {
                Self::One(s.parse().unwrap_or(0))
            }
            _ => Self::One(0),
        }
    }
}

/// What a request shares across the indexers it reaches.
struct Ctx<'a> {
    st: &'a AppState,
    instance_id: i64,
    started: std::time::Instant,
    /// `scheme://host` plus base path, for download links.
    origin: String,
    titles: std::sync::Arc<crate::titles::service::State>,
    filter: Option<std::sync::Arc<crate::filter::service::Inst>>,
    /// The library item an id search is for: its releases of other titles are dropped (§5.7).
    expected: Option<Expected>,
    /// What the instance's answers leave out: groups after an upgrade loop (spec §5.10) and releases
    /// taken before that did not help (§5.12).
    blocked: crate::titles::service::LeftOut,
    /// What this request says about dubs (docs/specs/dub-availability.md).
    heard: Mutex<Heard>,
    /// The season and episode an anime search's absolute number stands for (language-titles §7.2).
    episode: Option<(u32, u32)>,
}

/// The season and episode of the library's episode an anime search names by its absolute number.
async fn anime_episode(st: &AppState, instance_id: i64, query: &Query) -> Option<(u32, u32)> {
    let number: i64 = plan::anime_number(query)?.parse().ok()?;
    let tvdb: i64 = query.tvdbid.as_deref()?.parse().ok()?;
    let found = crate::db::titles::episode_by_absolute(&st.db, instance_id, tvdb, number)
        .await
        .inspect_err(|e| tracing::warn!(error = %e, "reading an anime episode's number failed"))
        .ok()??;
    Some((u32::try_from(found.0).ok()?, u32::try_from(found.1).ok()?))
}

/// (media, season, language, profile, the rule that refuses it, release).
type Judged = (i64, i64, crate::lang::Lang, i64, Option<&'static str>, String);

/// What the answers to one *arr request said about dubs.
#[derive(Default)]
struct Heard {
    /// (media, season, language, release) seen.
    seen: Vec<(i64, i64, crate::lang::Lang, String)>,
    /// How the item's profile judged each release seen: (media, season, language, profile, the
    /// rule that refuses it, release). Only for releases it could judge.
    judged: Vec<Judged>,
    /// A release of the searched scope whose languages could be told: the search works.
    worked: bool,
    /// The library's seasons the search was for, once it worked.
    searched: Vec<i64>,
    /// A release of the searched scope may hold any language.
    unsure: bool,
    /// Not every page was read, or a link leaves language titles out.
    partial: bool,
    /// Indexers asked, and those of them that failed or answered from an old copy.
    asked: u32,
    failed: u32,
}

impl Heard {
    /// Whether the search says something about what it did not bring (docs/specs/dub-availability.md
    /// §3). An indexer that failed proves nothing either way, so it is left out rather than voiding
    /// the search: one indexer that is rate limited most of the day would otherwise stop every
    /// search from ever counting. At least as many indexers must have answered as failed.
    fn counts(&self, expands: bool) -> bool {
        let answered = self.asked.saturating_sub(self.failed);
        self.worked && !self.unsure && !self.partial && expands && answered > 0 && answered >= self.failed
    }
}

/// How far in the future a release's publication date may lie and still be believed (clock skew).
const FRESH_SKEW: i64 = 3600;
/// Releases published longer ago than this are no news to the hunt.
const FRESH_MAX_AGE: i64 = 30 * 86_400;
/// Episodes of one multi-episode release noted at most.
const FRESH_EPISODES_MAX: usize = 50;

/// The item an *arr id search names: its ids and every name it is known by.
struct Expected {
    /// Its `media_title` id.
    media_id: i64,
    /// The season and episode searched, by the numbers Sonarr asks for: the scene's where it has them.
    season: Option<i64>,
    episode: Option<u32>,
    tvdb: Option<i64>,
    tmdb: Option<i64>,
    imdb: Option<i64>,
    names: ItemNames,
    /// A movie's year; `Some(None)` when the *arr gives none, `None` for a series.
    film: Option<Option<i32>>,
}

impl Expected {
    /// The item behind a search by id, if the library has it and knows its names.
    async fn of(st: &AppState, instance_id: i64, query: &Query) -> Option<Self> {
        let kind = match query.mode {
            Mode::TvSearch => MediaKind::Series,
            Mode::Movie => MediaKind::Movie,
            _ => return None,
        };
        if query.kind() != Kind::Search {
            return None;
        }
        let id = |v: &Option<String>| v.as_deref().and_then(|s| s.parse::<i64>().ok()).filter(|i| *i > 0);
        let (tvdb, tmdb, imdb) = (id(&query.tvdbid), id(&query.tmdbid), id(&query.imdbid));
        let names = crate::db::titles::names_by_ids(&st.db, instance_id, kind, tmdb, tvdb, imdb)
            .await
            .inspect_err(|e| tracing::warn!(error = %e, "reading the searched item's names failed"))
            .ok()?;
        let (media_id, names) = names?;
        let names = ItemNames::new(&names);
        let film = match kind {
            MediaKind::Movie => {
                let row = crate::db::titles::title_by_ids(&st.db, instance_id, kind.as_str(), tmdb, tvdb, imdb)
                    .await
                    .inspect_err(|e| tracing::warn!(error = %e, "reading the searched movie's year failed"))
                    .ok()?;
                Some(row.and_then(|(_, year)| year).and_then(|y| i32::try_from(y).ok()).filter(|y| *y > 0))
            }
            MediaKind::Series => None,
        };
        let season = query.season.as_deref().and_then(|s| s.parse::<i64>().ok()).filter(|s| *s >= 0);
        let episode = query.ep.as_deref().and_then(|e| e.parse::<u32>().ok());
        (!names.is_empty()).then_some(Self { media_id, season, episode, tvdb, tmdb, imdb, names, film })
    }

    /// Why `r` is not the searched item (spec §5.7), as the request log's rule. For a movie its
    /// year and a season marker count before anything the indexer says: indexers attach a film's id
    /// to releases of others, and Radarr believes the id, downloads them and cannot import them.
    fn refuses(&self, r: &xml::Release, sc: &mut Scratch) -> Option<&'static str> {
        if self.film.is_some_and(|year| self.names.other_film(&r.title, year, sc)) {
            return Some(OTHER_FILM);
        }
        (!self.id_matches(r) && self.names.judge(&r.title, sc) == Belongs::No).then_some(OTHER_TITLE)
    }

    /// Whether the indexer says the release is the searched item, by an id it attaches.
    fn id_matches(&self, r: &xml::Release) -> bool {
        let num = |name: &str| id_attr(r, name);
        let same = |want: Option<i64>, names: &[&str]| want.is_some() && names.iter().any(|n| num(n) == want);
        same(self.tvdb, &["tvdbid"]) || same(self.tmdb, &["tmdbid", "tmdb"]) || same(self.imdb, &["imdbid", "imdb"])
    }
}

/// Drop the releases of an id search that name another title than the searched item (spec §5.7):
/// indexers that ignore the ids answer with the newest episode of anything. A release stays when
/// the indexer attaches the searched item's id to it, when it names the item by any of its names,
/// and when its name cannot be read well enough to tell; a movie's release also goes when its year
/// or a season says it is another film. `entries` are the page's, in its order; a dropped release
/// is logged as filtered by the rule `other_title` or `other_film`. Returns how many went.
fn drop_other_titles(expected: &Expected, page: &mut Page, entries: &mut [(String, ReleaseAdd)]) -> usize {
    let mut sc = Scratch::default();
    let other: Vec<Option<&'static str>> = page.releases.iter().map(|r| expected.refuses(r, &mut sc)).collect();
    for ((_, e), rule) in entries.iter_mut().zip(&other).filter(|(_, o)| o.is_some()) {
        e.decision = "filtered";
        e.rule = *rule;
    }
    let mut flags = other.iter();
    page.releases.retain(|_| !flags.next().is_some_and(Option::is_some));
    other.iter().flatten().count()
}

/// Drop the discs of extras a movie feed or search brings (spec §5.7): Radarr reads them as the film.
/// Returns how many went.
fn drop_bonus_discs(page: &mut Page, entries: &mut [(String, ReleaseAdd)]) -> usize {
    let mut sc = Scratch::default();
    let gone: Vec<bool> = page.releases.iter().map(|r| is_bonus_disc(&r.title, &mut sc)).collect();
    drop_flagged(&gone, BONUS_DISC, page, entries)
}

/// The request log's rule for a release whose year or season says it is not the searched movie.
const OTHER_FILM: &str = "other_film";

/// The request log's rule for a movie's disc of extras.
const BONUS_DISC: &str = "bonus_disc";

/// The request log's rule for a release that names another title than the one searched by id.
const OTHER_TITLE: &str = "other_title";

/// Drop the releases of a group left out for the title they name (spec §5.10): the group is read from
/// the name, and only a name that clearly names the title counts, so a release of another title, or
/// one that cannot be told, stays. Logged as filtered by the rule `blocked_group`. Returns how many went.
fn drop_blocked_groups(
    blocked: &[std::sync::Arc<crate::titles::service::Blocked>],
    page: &mut Page,
    entries: &mut [(String, ReleaseAdd)],
) -> usize {
    let mut sc = Scratch::default();
    let gone: Vec<bool> = page
        .releases
        .iter()
        .map(|r| {
            let Some(group) = crate::indexers::relinfo::parse(&r.title).group else { return false };
            let group = group.to_lowercase();
            blocked.iter().any(|b| b.groups.contains(&group) && b.names.judge(&r.title, &mut sc) == Belongs::Yes)
        })
        .collect();
    drop_flagged(&gone, BLOCKED_GROUP, page, entries)
}

/// Take the flagged releases out of the page and log them as filtered by `rule`. The entries of
/// releases an earlier drop took out are `filtered` already; the page holds the rest, in the same
/// order as `gone`. Returns how many went.
fn drop_flagged(gone: &[bool], rule: &'static str, page: &mut Page, entries: &mut [(String, ReleaseAdd)]) -> usize {
    for ((_, e), _) in entries.iter_mut().filter(|(_, e)| e.decision == "sent").zip(gone).filter(|(_, g)| **g) {
        e.decision = "filtered";
        e.rule = Some(rule);
    }
    let mut flags = gone.iter();
    page.releases.retain(|_| !flags.next().copied().unwrap_or(false));
    gone.iter().filter(|g| **g).count()
}

/// The request log's rule for a release of a group left out for its title.
const BLOCKED_GROUP: &str = "blocked_group";

/// Drop the releases that were taken before and did not help (spec §5.12), by name: the title the
/// *arr will see, or the indexer's own when language titles renamed it. `known` are their keys
/// (`hunt::loops::release_key`); a dropped release is logged as filtered by `rule`. Returns how
/// many went.
fn drop_known(
    known: &std::collections::HashSet<String>,
    rule: &'static str,
    page: &mut Page,
    entries: &mut [(String, ReleaseAdd)],
) -> usize {
    let is = |name: &str| crate::hunt::loops::release_key(name).is_some_and(|k| known.contains(&k));
    let gone: Vec<bool> =
        page.releases.iter().map(|r| is(&r.title) || attr(r, xml::ORIGINAL_TITLE).is_some_and(is)).collect();
    drop_flagged(&gone, rule, page, entries)
}

/// The request log's rule for a release an import already showed to be no fix.
const IMPORTED_WITHOUT_FIX: &str = "imported_without_fix";

/// The request log's rule for a release whose download was removed as no upgrade.
const REMOVED_NO_UPGRADE: &str = "removed_no_upgrade";

/// The request log's rule for a release whose download held no file to import.
const REMOVED_NO_FILES: &str = "removed_no_files";

/// One indexer's answer to a search or RSS request, with download links minted.
struct OneAnswer {
    page: Page,
    /// `None`: the indexer could not answer (the page is empty).
    origin: Option<Origin>,
    /// The request log row of this answer (spec §8.5).
    leg: RequestAdd,
    /// Every release the indexer brought, with what happened to it (spec §8.6), and the guid each
    /// had in `page` (for the decisions made after this answer).
    releases: Vec<(String, ReleaseAdd)>,
}

/// The first release attribute of this name.
fn attr<'a>(r: &'a xml::Release, name: &str) -> Option<&'a str> {
    r.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// How a release looked once the titles had their turn, before the filter decides: it is sent
/// until something says otherwise.
fn release_entry(indexer_id: i64, r: &xml::Release) -> (String, ReleaseAdd) {
    let original = attr(r, xml::ORIGINAL_TITLE);
    let entry = ReleaseAdd {
        indexer_id,
        title: original.unwrap_or(&r.title).to_owned(),
        sent_title: original.map(|_| r.title.clone()),
        would_title: attr(r, xml::WOULD_TITLE).map(str::to_owned),
        title_ambiguous: attr(r, xml::AMBIGUOUS_TITLE).is_some(),
        size: i64::try_from(r.size).unwrap_or(i64::MAX),
        seeders: attr(r, "seeders").and_then(|v| v.parse().ok()),
        decision: "sent",
        rule: None,
        profile_id: None,
        note: None,
    };
    (r.guid.clone(), entry)
}

/// Write the filter's verdict on each release into its entry.
fn apply_marks<'a>(entries: impl Iterator<Item = &'a mut (String, ReleaseAdd)>, marks: &[Mark]) {
    for ((_, e), m) in entries.zip(marks) {
        let (decision, rule, profile, note) = match *m {
            Mark::Keep { unsure: false } => continue,
            Mark::Keep { unsure: true } => ("sent", None, None, Some("unsure")),
            Mark::Removed { rule, profile } => ("filtered", Some(rule), Some(profile), None),
            Mark::Would { rule, profile } => ("sent", Some(rule), Some(profile), Some("would_filter")),
            Mark::Guarded { rule, profile } => ("sent", Some(rule), Some(profile), Some("kept_guard")),
        };
        e.decision = decision;
        e.rule = rule.map(|r| r.as_str());
        e.profile_id = profile;
        e.note = note;
    }
}

/// What one *arr request got, for `Ctx::record`.
#[derive(Default)]
struct Got {
    note: Option<&'static str>,
    skipped: Vec<(i64, &'static str)>,
    legs: Vec<RequestAdd>,
    releases: Vec<ReleaseAdd>,
}

impl Ctx<'_> {
    /// Log what the *arr's request got (spec §8.6), with the log rows of the indexers asked.
    fn record(&self, entry: String, query: &Query, got: Got) {
        let kind = match query.kind() {
            Kind::Caps => "caps",
            Kind::Rss => "rss",
            Kind::Search => "search",
        };
        self.st.indexers.log_arr_request(ArrRequestAdd {
            at: crate::now(),
            instance_id: self.instance_id,
            entry,
            kind,
            query: query.canonical(),
            ms: stats::millis(self.started.elapsed()),
            note: got.note,
            skipped: got.skipped,
            legs: got.legs,
            releases: got.releases,
        });
    }

    fn heard(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Note what `page` says about dubs (docs/specs/dub-availability.md §3). Only a release that
    /// surely is the item counts: `Unclear` is enough to stay on the page, not to prove anything.
    fn listen(
        &self,
        f: &Inst,
        indexer_id: i64,
        torrent: bool,
        page: &Page,
        media_of: &mut dyn FnMut(&str) -> Option<i64>,
    ) {
        let mut sc = Scratch::default();
        let mut heard = self.heard();
        for r in &page.releases {
            let media = match &self.expected {
                Some(e) if e.id_matches(r) || e.names.judge(&r.title, &mut sc) == Belongs::Yes => Some(e.media_id),
                Some(_) => None,
                None => media_of(&r.title),
            };
            let Some(media) = media else { continue };
            let Some(reading) = f.dub_reading(media, indexer_id, torrent, &r.title, &r.attrs) else { continue };
            let searched = self.expected.as_ref().and_then(|e| e.season);
            let asked = self.expected.as_ref().and_then(|e| e.episode);
            // Release and search both name the scene's season where the series has one; what is noted
            // is the library's.
            let named = reading.season.or(searched);
            let seasons = match (reading.season, searched) {
                (Some(s), _) => f.seen_seasons(media, s, &reading.episodes),
                (None, Some(s)) => f.seen_seasons(media, s, asked.as_slice()),
                (None, None) => vec![WHOLE_TITLE],
            };
            if seasons.is_empty() {
                continue;
            }
            let in_scope = self.expected.is_some() && (searched.is_none() || searched == named);
            match reading.langs {
                Ok(langs) => {
                    if in_scope && !heard.worked {
                        heard.worked = true;
                        heard.searched = searched.map_or(vec![WHOLE_TITLE], |s| f.searched_seasons(media, s, asked));
                    }
                    // Whether the *arr could take it at all (§4.1): a dub its own profile refuses
                    // is no upgrade either.
                    if !langs.is_empty()
                        && let Some((profile, rule)) =
                            f.dub_refusal(media, indexer_id, torrent, (&r.title, r.size), &r.attrs)
                    {
                        let rule = rule.map(crate::filter::judge::Rule::as_str);
                        for &season in &seasons {
                            heard
                                .judged
                                .extend(langs.iter().map(|&l| (media, season, l, profile, rule, r.title.clone())));
                        }
                    }
                    for &season in &seasons {
                        heard.seen.extend(langs.iter().map(|&l| (media, season, l, r.title.clone())));
                    }
                }
                // The *arr cannot place this release either.
                Err(Some(Unsure::NoText)) => {}
                Err(_) => heard.unsure |= in_scope,
            }
        }
    }

    /// Hand what this request said on: a language seen always counts, a search only when it says
    /// something about what it did not bring (docs/specs/dub-availability.md §3).
    fn close_dubs(&self) {
        let heard = std::mem::take(&mut *self.heard());
        let now = crate::now();
        for (media, season, lang, release) in &heard.seen {
            self.st.dubs.note_seen(*media, *season, *lang, release, now);
        }
        for (media, season, lang, profile, rule, release) in &heard.judged {
            self.st.dubs.note_verdict((*media, *season, *lang), *profile, *rule, release, now);
        }
        let Some(e) = &self.expected else { return };
        let expands = self.titles.instances.get(&self.instance_id).is_some_and(|i| i.expand && i.max_extra > 0);
        if heard.counts(expands) {
            for &season in &heard.searched {
                self.st.dubs.note_search(e.media_id, season, now);
            }
        }
    }

    /// Tell the hunt about the releases on `page` (what the *arr is sent) that belong to a library
    /// title and came out lately (SPEC §5.4): a search of that title may find something now. Only
    /// a release that surely is the title counts: the searched one by its ids or names, else one
    /// the title index names as its own (`by_index`, the instance has language titles).
    fn notice_fresh(&self, page: &Page, by_index: bool, pick: &dyn Fn(&str, &mut Scratch) -> Option<i64>) {
        let now = crate::now();
        let mut sc = Scratch::default();
        for r in &page.releases {
            let Some(published) = r.pub_date.as_deref().and_then(crate::date::parse_rfc2822) else { continue };
            // A date in the future is not believed, an old one says nothing new.
            if published > now + FRESH_SKEW || published < now - FRESH_MAX_AGE {
                continue;
            }
            let media = match &self.expected {
                Some(e) if e.id_matches(r) || e.names.judge(&r.title, &mut sc) == Belongs::Yes => Some(e.media_id),
                Some(_) => None,
                None if by_index => pick(&r.title, &mut sc),
                None => None,
            };
            let Some(media) = media else { continue };
            let episodes = crate::filter::facts::episodes(&r.title);
            match episodes.as_ref().and_then(|e| e.named_season().map(|s| (i64::from(s), &e.numbers))) {
                Some((season, numbers)) if !numbers.is_empty() => {
                    for &n in numbers.iter().take(FRESH_EPISODES_MAX) {
                        self.st.dubs.note_fresh(media, season, i64::from(n), published);
                    }
                }
                Some((season, _)) => self.st.dubs.note_fresh(media, season, -1, published),
                // A movie, or a series release that names no season (counts for nothing there).
                None => self.st.dubs.note_fresh(media, WHOLE_TITLE, -1, published),
            }
        }
    }

    /// Tell the *arr which languages the page's MULTi releases hold, as set on the indexer (spec §5.13).
    /// `item` is the title index's item of an id search. Runs on what is left to send, before the filter,
    /// which judges by the same languages the *arr will read.
    async fn say_multi(
        &self,
        ix: &IndexerRow,
        torrent: bool,
        item: Option<u32>,
        page: &mut Page,
        entries: &mut [(String, ReleaseAdd)],
    ) {
        let setting = multi::parse(&ix.multi_languages_json);
        if setting.is_empty() || !page.releases.iter().any(|r| crate::filter::language::has_multi(&r.title)) {
            return;
        }
        let kind = match crate::db::library::get_instance(&self.st.db, self.instance_id).await {
            Ok(i) => i.and_then(|i| ArrKind::parse(&i.kind)),
            Err(e) => {
                tracing::warn!(error = %e, "reading the instance failed; MULTi releases go on as they came");
                None
            }
        };
        let Some(kind) = kind else { return };
        let mut sc = Scratch::default();
        let known = self.titles.instances.contains_key(&self.instance_id);
        // The library title of each release concerned: the searched one, else the one its name is.
        let media: Vec<Option<Option<i64>>> = page
            .releases
            .iter()
            .map(|r| {
                multi::applies(kind, torrent, r).then(|| match &self.expected {
                    Some(e) => Some(e.media_id),
                    None if known => {
                        match self.titles.index.find(self.instance_id, &r.title, TitleCtx { searched: item }, &mut sc) {
                            TitleVerdict::Own { item } => Some(self.titles.index.item(item).media_id),
                            _ => None,
                        }
                    }
                    None => None,
                })
            })
            .collect();
        let ids: Vec<i64> = media.iter().flatten().flatten().copied().collect();
        let originals = if setting.contains(&LangRef::Original) && !ids.is_empty() {
            crate::db::titles::original_languages(&self.st.db, self.instance_id, &ids)
                .await
                .inspect_err(|e| tracing::warn!(error = %e, "reading original languages failed"))
                .unwrap_or_default()
        } else {
            HashMap::new()
        };
        // The entries still to be sent are the page's releases, in its order.
        let left = entries.iter_mut().filter(|(_, e)| e.decision == "sent");
        for ((r, media), (_, entry)) in page.releases.iter_mut().zip(media).zip(left) {
            let Some(media) = media else { continue };
            let original = media.and_then(|id| originals.get(&id)).map(String::as_str);
            if let Some(langs) = multi::languages(kind, &setting, &r.title, original) {
                multi::write(r, &langs);
                entry.note = Some("multi_languages");
            }
        }
    }

    fn base(&self, indexer_id: i64) -> String {
        format!("{}/torznab/{}/{indexer_id}", self.origin, self.instance_id)
    }

    /// Answer `query` from one indexer: its categories, language titles, the page walk, the
    /// release filter, download links. `None` when the link's categories leave nothing to ask.
    /// Statistics are counted here; the log row and the releases go back with the answer.
    async fn answer(&self, ix: &IndexerRow, link: &LinkRow, query: &Query, walk: bool) -> Option<OneAnswer> {
        let st = self.st;
        let instance_id = self.instance_id;
        let mut query = query.clone();
        let allowed: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
        // Only categories this instance was not given: nothing to ask, nothing to cache.
        query.restrict_categories(&allowed)?;
        self.heard().asked += 1;
        let torrent = ix.protocol == "torrent";
        let kind = query.kind();
        let answered = |origin: Option<Origin>, releases: usize, filtered: usize, extras: usize| Answered {
            instance_id,
            indexer_id: ix.id,
            kind,
            origin,
            elapsed: self.started.elapsed(),
            releases,
            filtered,
            extras,
        };
        // Language titles (docs/specs/language-titles.md): resolve the item, search by its other titles
        // too, rename what comes back. Off for an instance that did not ask for it.
        let titles = &self.titles;
        let local = titles.instances.get(&instance_id).copied().filter(|_| crate::titles::Titles::applies(&query));
        let item = local
            .filter(|_| crate::titles::Titles::expands(&query))
            .and_then(|_| titles.resolve(instance_id, &query, &mut Scratch::default()));
        let extras = match (local, item) {
            (Some(inst), Some(i)) if inst.expand && link.titles_expand => {
                let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok());
                let mut plan =
                    plan::extra_plan(titles.index.item(i), &query, caps.as_ref(), inst.max_extra, self.episode);
                // Sources switched off, and ones that never paid off on this link (spec §7.3).
                plan.retain(|e| !st.titles.skips(instance_id, ix.id, &e.source));
                plan
            }
            // This link was told not to, so the search did not look everywhere the instance would.
            (Some(inst), Some(_)) if inst.expand => {
                self.heard().partial = true;
                Vec::new()
            }
            _ => Vec::new(),
        };
        // Smart indexing statistics (spec §8.4) and the request log row (§8.5): what predatarr
        // answered, timed from arrival to reply, per indexer asked.
        let finish = |a: &Answered, query: &Query, error: Option<&ProxyError>| {
            st.indexers.record_answer(a);
            logged(a, query, error)
        };
        st.indexers.note_feed(ix, &query);
        let extra_sources: Vec<String> = extras.iter().map(|e| e.source.clone()).collect();
        let (mut page, origin, ran, base_len) = match st.indexers.search_with_extras(ix, &query, extras).await {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!(indexer = ix.id, error = ?e, "the indexer could not answer; it adds an empty page");
                self.heard().failed += 1;
                let leg = finish(&answered(None, 0, 0, 0), &query, Some(&e));
                return Some(OneAnswer { page: Page::default(), origin: None, leg, releases: Vec::new() });
            }
        };
        if walk {
            walk_pages(st, ix, &query, base_len, &mut page).await;
        }
        if origin == Origin::Stale {
            self.heard().failed += 1;
        }
        // What the extra searches brought that the *arr's own did not, by the source of their title
        // (spec §7.3): the searches run, the new releases, and below the ones sent on.
        let mut yields: std::collections::BTreeMap<String, [i64; 3]> = std::collections::BTreeMap::new();
        if ran > 0 {
            for s in &extra_sources {
                yields.entry(s.clone()).or_default()[0] += 1;
            }
        }
        for r in &page.releases {
            if let Some(via) = attr(r, xml::VIA) {
                yields.entry(via.to_owned()).or_default()[1] += 1;
            }
        }
        if local.is_some() {
            if ran > 0 {
                st.titles.note_expansion(instance_id, ix.id, ran);
            }
            st.titles.rewrite_page(titles, instance_id, ix.id, item, &mut page);
        }
        let before_filter = page.releases.len();
        let mut releases: Vec<(String, ReleaseAdd)> = page.releases.iter().map(|r| release_entry(ix.id, r)).collect();
        if let Some(expected) = &self.expected {
            let dropped = drop_other_titles(expected, &mut page, &mut releases);
            // Most of the answer is other titles: the indexer likely ignores the ids it announces.
            if dropped >= 10 && dropped * 2 >= before_filter && !ix.ignores_ids {
                tracing::info!(
                    indexer = ix.id,
                    name = %ix.name,
                    dropped,
                    of = before_filter,
                    "most of an id search's answer named other titles; the indexer may ignore ids (mark it \"Search by title, not by ids\")"
                );
            }
        }
        if query.mode == Mode::Movie {
            drop_bonus_discs(&mut page, &mut releases);
        }
        if !self.blocked.groups.is_empty() {
            drop_blocked_groups(&self.blocked.groups, &mut page, &mut releases);
        }
        let left = &self.blocked;
        for (known, rule) in [
            (&left.imported, IMPORTED_WITHOUT_FIX),
            (&left.files, IMPORTED_WITHOUT_FIX),
            (&left.removed, REMOVED_NO_UPGRADE),
            (&left.no_files, REMOVED_NO_FILES),
        ] {
            if !known.is_empty() {
                drop_known(known, rule, &mut page, &mut releases);
            }
        }
        self.say_multi(ix, torrent, item, &mut page, &mut releases).await;
        if let Some(f) = &self.filter {
            // The library item a release names, for the facts that need it (release-filter §6.5):
            // only a release that carries the *arr's own title of exactly one item.
            let mut sc = Scratch::default();
            // A text search that surely names one item is judged by that item's profile (§3.1).
            let text_item = titles.text_item(instance_id, &query, &mut Scratch::default());
            let mut media_of = |title: &str| {
                local?;
                match titles.index.find(instance_id, title, TitleCtx { searched: item }, &mut sc) {
                    TitleVerdict::Own { item } => Some(titles.index.item(item).media_id),
                    _ => None,
                }
            };
            if f.dubs {
                let read = |ctx: &mut dyn FnMut(&str) -> Option<i64>| self.listen(f, ix.id, torrent, &page, ctx);
                if crate::panics::catch(|| read(&mut media_of)).is_none() {
                    tracing::warn!(indexer = ix.id, "reading a page for dubs failed");
                }
            }
            // A release title the filter cannot cope with lets the page through unjudged: a 500 would
            // count against the indexer in the *arr (spec §5.5).
            let judged = crate::panics::catch(|| {
                let mut sc = Scratch::default();
                let mut sure_item = |title: &str| titles.release_item(instance_id, title, &mut sc);
                let feed = Feed { torrent, text_item, media_of: &mut media_of, sure_item: &mut sure_item };
                st.filter.apply(f, instance_id, ix.id, &query, &mut page, feed)
            });
            // The filter judged what is left on the page: the entries still to be sent.
            let left = releases.iter_mut().filter(|(_, e)| e.decision == "sent");
            match judged {
                Some(marks) => apply_marks(left, &marks),
                None => {
                    tracing::warn!(indexer = ix.id, "the release filter failed on a page; it is served unjudged");
                    left.for_each(|(_, e)| e.note = Some("filter_failed"));
                }
            }
        }
        let filtered = before_filter - page.releases.len();
        let base = self.base(ix.id);
        // The releases still on the page are the entries the filter kept, in the same order.
        let mut kept = releases.iter_mut().filter(|(_, e)| e.decision == "sent");
        page.releases.retain_mut(|r| {
            let entry = kept.next();
            let same = LinkSame {
                size: Some(r.size),
                infohash: attr(r, "infohash"),
                original_title: attr(r, "predatarr_original_title"),
                via: attr(r, xml::VIA),
                film: (query.mode == Mode::Movie).then(|| film_of(self.expected.as_ref(), r)).flatten(),
            };
            match st.indexers.mint_link(instance_id, ix.id, &r.link, &r.title, attr(r, "magneturl"), same) {
                Some(token) => {
                    if let Some(via) = attr(r, xml::VIA) {
                        yields.entry(via.to_owned()).or_default()[2] += 1;
                    }
                    r.link = format!("{base}/dl/{token}");
                    true
                }
                None => {
                    if let Some((_, e)) = entry {
                        e.decision = "no_link";
                    }
                    false
                }
            }
        });
        if local.is_some() || self.expected.is_some() {
            let pick = |title: &str, sc: &mut Scratch| match titles.index.find(
                instance_id,
                title,
                TitleCtx { searched: item },
                sc,
            ) {
                TitleVerdict::Own { item } => Some(titles.index.item(item).media_id),
                _ => None,
            };
            self.notice_fresh(&page, local.is_some(), &pick);
        }
        for (source, [queries, fresh, sent]) in yields {
            st.titles.note_yield(instance_id, ix.id, &source, queries, fresh, sent, 0);
        }
        let leg = finish(&answered(Some(origin), page.releases.len(), filtered, ran), &query, None);
        Some(OneAnswer { page, origin: Some(origin), leg, releases })
    }
}

async fn api(
    State(st): State<AppState>,
    Path((instance_id, segment)): Path<(i64, String)>,
    RawQuery(raw): RawQuery,
    PeerIp(ip): PeerIp,
    parts: axum::http::request::Parts,
) -> Response {
    let started = std::time::Instant::now();
    let headers = &parts.headers;
    let clear = crate::http::arrived_in_clear(&st, &parts.extensions);
    let raw = raw.unwrap_or_default();
    if raw.len() > MAX_QUERY {
        return param_error(ParamError::Invalid);
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes()).into_owned().collect();
    let presented = pairs.iter().find(|(k, _)| k == "apikey").map(|(_, v)| v.as_str());
    let entry = Entry::parse(&segment);
    let links = match entry {
        Entry::One(indexer_id) => match authorize(&st, instance_id, indexer_id, presented, ip).await {
            Ok(p) => vec![p],
            Err(resp) => return *resp,
        },
        Entry::Combined { torrent } => match authorize_combined(&st, instance_id, torrent, presented, ip).await {
            Ok(p) => p,
            Err(resp) => return *resp,
        },
    };
    let query = match Query::parse(&pairs) {
        Ok(q) => q,
        Err(e) => return param_error(e),
    };
    let Some(origin) = origin(&st, headers, clear) else {
        return param_error(ParamError::Invalid);
    };
    let expected = Expected::of(&st, instance_id, &query).await;
    let ctx = Ctx {
        st: &st,
        instance_id,
        started,
        origin: format!("{origin}{}", st.cfg.base_path.trim_end_matches('/')),
        titles: st.titles.snapshot(),
        filter: st.filter.instance(instance_id),
        expected,
        blocked: st.titles.blocked(instance_id).await,
        heard: Mutex::default(),
        episode: anime_episode(&st, instance_id, &query).await,
    };
    let response = match entry {
        Entry::One(_) => {
            let (ix, link) = &links[0];
            one(&ctx, ix, link, query).await
        }
        Entry::Combined { torrent } => combined(&ctx, torrent, &links, query).await,
    };
    ctx.close_dubs();
    response
}

/// Ask the instance's indexers about a title the way an *arr id search would, so that what they
/// bring is evidence like any other (docs/specs/dub-availability.md §4). The answer goes nowhere.
pub async fn look_up(st: &AppState, instance_id: i64, query: Query) {
    let ctx = Ctx {
        st,
        instance_id,
        started: std::time::Instant::now(),
        origin: String::new(),
        titles: st.titles.snapshot(),
        filter: st.filter.instance(instance_id),
        expected: Expected::of(st, instance_id, &query).await,
        blocked: st.titles.blocked(instance_id).await,
        heard: Mutex::default(),
        episode: anime_episode(st, instance_id, &query).await,
    };
    for torrent in [true, false] {
        match st.indexers.proxy_auth_combined(instance_id, torrent).await {
            Ok(Some(entry)) if !entry.pairs.is_empty() => {
                combined(&ctx, torrent, &entry.pairs, query.clone()).await;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(instance = instance_id, error = %e, "reading the indexer links failed");
                ctx.heard().partial = true;
            }
        }
    }
    ctx.close_dubs();
}

/// One indexer's own entry.
async fn one(ctx: &Ctx<'_>, ix: &IndexerRow, link: &LinkRow, query: Query) -> Response {
    let st = ctx.st;
    let allowed: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
    let torrent = ix.protocol == "torrent";
    if query.mode == Mode::Caps {
        let (resp, origin, error) = match st.indexers.caps(ix).await {
            Ok((caps, origin)) => {
                let caps = combine::effective(caps, ix.ignores_ids);
                (reply(StatusCode::OK, xml::caps_xml(&caps, &allowed), &[x_cache(origin)]), Some(origin), None)
            }
            Err(e) => {
                tracing::debug!(indexer = ix.id, error = ?e, "the indexer could not give its caps; the last known are served");
                let caps = combine::effective(fallback_caps(ix, &allowed), ix.ignores_ids);
                let resp = reply(StatusCode::OK, xml::caps_xml(&caps, &allowed), &[stand_in()]);
                (resp, None, Some(e))
            }
        };
        let a = Answered {
            instance_id: ctx.instance_id,
            indexer_id: ix.id,
            kind: Kind::Caps,
            origin,
            elapsed: ctx.started.elapsed(),
            releases: 0,
            filtered: 0,
            extras: 0,
        };
        st.indexers.record_answer(&a);
        let leg = logged(&a, &query, error.as_ref());
        ctx.record(ix.id.to_string(), &query, Got { legs: vec![leg], ..Got::default() });
        return resp;
    }
    // Release filter (docs/specs/release-filter.md §3.2): in `on` mode a search answers every page
    // at once, filtered, so the *arr's paging cannot stop early on a short page.
    let walk = ctx.filter.as_ref().is_some_and(|f| f.mode == FilterMode::On) && query.kind() == Kind::Search;
    // Without the walk the answer is one page of many: it cannot say what is not out there.
    if !walk {
        ctx.heard().partial = true;
    }
    if walk && query.offset > 0 {
        ctx.record(ix.id.to_string(), &query, Got { note: Some("later_page"), ..Got::default() });
        return empty_page(torrent);
    }
    // An indexer that ignores ids is searched by title, even by an *arr that still holds caps
    // from before it was marked.
    let mut fitted = query.clone();
    if ix.ignores_ids && query.kind() == Kind::Search {
        let caps = indexer_caps(st, ix).await;
        let title = match combine::fit(&query, caps.as_ref(), None) {
            Some(_) => None,
            None => library_title(ctx, &query).await,
        };
        match combine::fit(&query, caps.as_ref(), title.as_deref()) {
            Some(q) => fitted = q,
            None => {
                let reason = if title.is_none() { "no_title" } else { "unsupported" };
                ctx.record(ix.id.to_string(), &query, Got { skipped: vec![(ix.id, reason)], ..Got::default() });
                return empty_page(torrent);
            }
        }
    }
    let Some(a) = ctx.answer(ix, link, &fitted, walk).await else {
        let got = Got { skipped: vec![(ix.id, "categories")], ..Got::default() };
        ctx.record(ix.id.to_string(), &query, got);
        return empty_page(torrent);
    };
    let resp = match a.origin {
        Some(origin) => reply(StatusCode::OK, xml::page_xml(&a.page, torrent, |r| r.link.clone()), &[x_cache(origin)]),
        None => unavailable(torrent),
    };
    let got = Got { legs: vec![a.leg], releases: a.releases.into_iter().map(|(_, e)| e).collect(), ..Got::default() };
    ctx.record(ix.id.to_string(), &query, got);
    resp
}

fn empty_page(torrent: bool) -> Response {
    reply(StatusCode::OK, xml::page_xml(&Page::default(), torrent, |_| String::new()), &[])
}

/// An instance's combined entry (spec §5.6): every linked indexer of the protocol is asked, each
/// with the request fitted to what it can take, and the answers are merged into one.
async fn combined(ctx: &Ctx<'_>, torrent: bool, links: &[(IndexerRow, LinkRow)], query: Query) -> Response {
    let st = ctx.st;
    let entry = if torrent { sync::TORRENT } else { sync::USENET };
    if query.mode == Mode::Caps {
        let all = futures_util::future::join_all(links.iter().map(|(ix, _)| indexer_caps(st, ix))).await;
        // A link without categories gives every category, so the entry lists them all.
        let mut allowed: Vec<u32> = Vec::new();
        for (_, link) in links {
            let c: Vec<u32> = serde_json::from_str(&link.categories_json).unwrap_or_default();
            if c.is_empty() {
                allowed.clear();
                break;
            }
            allowed.extend(c);
        }
        allowed.sort_unstable();
        allowed.dedup();
        ctx.record(entry.to_owned(), &query, Got::default());
        return reply(StatusCode::OK, xml::caps_xml(&combine::unite(&all), &allowed), &[]);
    }
    let kind = query.kind();
    // Every page of a search at once: the *arr pages the combined entry as one indexer, and a page
    // made of several indexers' first pages says nothing about any one of them.
    if kind == Kind::Search && query.offset > 0 {
        ctx.record(entry.to_owned(), &query, Got { note: Some("later_page"), ..Got::default() });
        return empty_page(torrent);
    }
    let mut got = Got::default();
    let mut asked: Vec<&(IndexerRow, LinkRow)> = Vec::new();
    for pair in links {
        let link = &pair.1;
        if kind == Kind::Rss && !link.enable_rss {
            got.skipped.push((pair.0.id, "rss_off"));
        } else if kind == Kind::Search && !(link.enable_auto || link.enable_interactive) {
            got.skipped.push((pair.0.id, "search_off"));
        } else {
            asked.push(pair);
        }
    }
    // Each indexer's caps decide how it is asked, so they are read through its cache (a hit after the
    // first time): the *arr may never ask the combined entry for caps, as it keeps its own copy for days.
    let caps = futures_util::future::join_all(asked.iter().map(|(ix, _)| indexer_caps(st, ix))).await;
    // The library's title, only when some indexer cannot search by the ids the *arr sent.
    let mut title = None;
    if kind == Kind::Search && caps.iter().any(|c| combine::fit(&query, c.as_ref(), None).is_none()) {
        title = library_title(ctx, &query).await;
    }
    let mut work = Vec::new();
    for ((ix, link), caps) in asked.into_iter().zip(&caps) {
        match combine::fit(&query, caps.as_ref(), title.as_deref()) {
            Some(q) => work.push(async move { (ix, link, ctx.answer(ix, link, &q, kind == Kind::Search).await) }),
            // A title would have done: the item is not in the library.
            None if title.is_none() && combine::fit(&query, caps.as_ref(), Some("t")).is_some() => {
                got.skipped.push((ix.id, "no_title"));
            }
            None => got.skipped.push((ix.id, "unsupported")),
        }
    }
    let answers = futures_util::future::join_all(work).await;
    let mut any_answered = answers.is_empty();
    let mut pages = Vec::new();
    for (ix, link, answer) in answers {
        let Some(mut a) = answer else {
            got.skipped.push((ix.id, "categories"));
            continue;
        };
        any_answered |= a.origin.is_some();
        if torrent {
            let dropped = combine::enforce_seeders(&mut a.page, link.min_seeders);
            for (guid, e) in &mut a.releases {
                if e.decision == "sent" && dropped.contains(guid) {
                    e.decision = "min_seeders";
                }
            }
        }
        got.legs.push(a.leg);
        got.releases.extend(a.releases.into_iter().map(|(_, e)| e));
        pages.push((ix.id, a.page));
    }
    let mut page = combine::merge(pages);
    page.offset = u64::from(query.offset);
    ctx.record(entry.to_owned(), &query, got);
    let extra = if any_answered { Vec::new() } else { vec![stand_in()] };
    reply(StatusCode::OK, xml::page_xml(&page, torrent, |r| r.link.clone()), &extra)
}

/// An indexer's caps as predatarr uses them ([`combine::effective`]): from the cache or the
/// indexer, else the last it gave, else unknown.
async fn indexer_caps(st: &AppState, ix: &IndexerRow) -> Option<xml::Caps> {
    let caps = match st.indexers.caps(ix).await {
        Ok((caps, _)) => Some(caps),
        Err(_) => ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok()),
    };
    caps.map(|c| combine::effective(c, ix.ignores_ids))
}

/// The *arr's title of the item the search names, with the year for a movie.
async fn library_title(ctx: &Ctx<'_>, query: &Query) -> Option<String> {
    let id = |v: &Option<String>| v.as_deref().and_then(|s| s.parse::<i64>().ok());
    let kind = if query.mode == Mode::TvSearch { "series" } else { "movie" };
    let found = crate::db::titles::title_by_ids(
        &ctx.st.db,
        ctx.instance_id,
        kind,
        id(&query.tmdbid),
        id(&query.tvdbid),
        id(&query.imdbid),
    )
    .await
    .ok()
    .flatten()?;
    Some(match (kind, found.1) {
        ("movie", Some(year)) => format!("{} {year}", found.0),
        _ => found.0,
    })
}

/// The request log's row for an answer.
fn logged(a: &Answered, query: &Query, error: Option<&ProxyError>) -> RequestAdd {
    let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    RequestAdd {
        at: crate::now(),
        instance_id: Some(a.instance_id),
        indexer_id: a.indexer_id,
        kind: a.kind.as_str(),
        source: "arr",
        query: Some(query.canonical()),
        title: None,
        origin: a.origin.map_or("error", Origin::as_str),
        error: a.origin.is_none().then(|| error.map_or("internal_error", ProxyError::code)),
        ms: stats::millis(a.elapsed),
        releases: n(a.releases),
        filtered: n(a.filtered),
        extras: n(a.extras),
    }
}

/// Pages [`walk_pages`] fetches after the first, at most: the *arr itself asks 10 pages in all
/// (release-filter spec §13 P2). Without it a small `limit` (or an
/// indexer that pages by 5) took up to 199 upstream calls, one after the other, for one search.
const WALK_MAX_PAGES: u32 = 9;

/// Fetch the pages after the first while they are full, as the *arr itself would (spec §13 P2: up
/// to 1 000 results), and add their releases to `page`. Each page goes through the cache and the
/// budgets like any request; a failing page ends the walk with what came before it, and so does
/// one that brings nothing new (an indexer that ignores `offset` sends the same page again).
async fn walk_pages(st: &AppState, ix: &IndexerRow, query: &Query, base_len: usize, page: &mut Page) {
    let caps = ix.caps_json.as_deref().and_then(|j| serde_json::from_str::<xml::Caps>(j).ok());
    let cap = caps.map(|c| c.max.max(c.default)).filter(|m| *m > 0).unwrap_or(query.limit);
    let step = query.limit.min(cap).max(1);
    let mut seen: std::collections::HashSet<String> = page.releases.iter().map(|r| r.guid.clone()).collect();
    let mut last = base_len;
    let mut offset = 0u32;
    let mut pages = 0;
    while last >= step as usize && offset + step < ARR_MAX_RESULTS && pages < WALK_MAX_PAGES {
        offset += step;
        pages += 1;
        let mut next = query.clone();
        next.offset = offset;
        next.limit = step;
        let Ok((more, _)) = st.indexers.search(ix, &next).await else { break };
        let before = page.releases.len();
        last = more.releases.len();
        page.releases.extend(more.releases.into_iter().filter(|r| seen.insert(r.guid.clone())));
        if page.releases.len() == before {
            break;
        }
    }
    page.total = page.total.max(page.releases.len() as u64);
}

/// The film the *arr will take `r` for when its name says nothing to it: the one searched by id, else
/// (a feed, a text search) the one whose id the indexer attaches.
fn film_of(expected: Option<&Expected>, r: &xml::Release) -> Option<Wanted> {
    let ids = match expected {
        Some(e) => Wanted { tmdb: e.tmdb, imdb: e.imdb },
        None => Wanted {
            tmdb: id_attr(r, "tmdbid").or_else(|| id_attr(r, "tmdb")),
            imdb: id_attr(r, "imdbid").or_else(|| id_attr(r, "imdb")),
        },
    };
    (ids.tmdb.is_some() || ids.imdb.is_some()).then_some(ids)
}

/// An id the indexer attaches to a release, with or without IMDb's `tt`.
fn id_attr(r: &xml::Release, name: &str) -> Option<i64> {
    attr(r, name).and_then(|v| v.trim().trim_start_matches("tt").parse().ok()).filter(|i| *i > 0)
}

/// The longest a grab waits for Radarr's lookup; without an answer it goes through.
const FILM_LOOKUP_BUDGET: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether the release is surely another film than the one it is taken for (spec §5.7.1). Asked only
/// when no known name of that film is in the release's; anything uncertain lets the grab through.
async fn is_other_film(st: &AppState, instance_id: i64, title: Option<&str>, film: Option<Wanted>) -> bool {
    let (Some(release), Some(film)) = (title, film) else { return false };
    let Some((title, year)) = film::title_and_year(release) else { return false };
    let now = crate::now();
    if let Some(known) = st.indexers.other_films.get(&title, year, film, now) {
        return known;
    }
    let (db, movie) = (&st.db, MediaKind::Movie);
    // A film the library does not have, or a failed read: nothing to compare with.
    let Ok(Some((_, names))) =
        crate::db::titles::names_by_ids(db, instance_id, movie, film.tmdb, None, film.imdb).await
    else {
        return false;
    };
    let Ok(Some((_, own_year))) =
        crate::db::titles::title_by_ids(db, instance_id, movie.as_str(), film.tmdb, None, film.imdb).await
    else {
        return false;
    };
    let own_year = own_year.and_then(|y| i32::try_from(y).ok());
    if release_names(release, &names) || own_year.is_some_and(|y| release_names_dated(release, &names, y)) {
        return false;
    }
    let Ok(Some(inst)) = crate::db::library::get_instance(db, instance_id).await else { return false };
    if inst.kind != "radarr" {
        return false;
    }
    let Ok(client) = super::instances::client_for(st, &inst) else { return false };
    let ask = async {
        for term in film::terms(&title, year) {
            let found = match crate::discover::radarr::find(&client, &term).await {
                Ok(found) => found,
                Err(e) => {
                    tracing::debug!(instance = instance_id, error = %e, "Radarr's lookup failed; the grab goes through");
                    return None;
                }
            };
            if let Some(another) = film::another(&title, year, film, &found) {
                return Some(another);
            }
        }
        None
    };
    let Ok(Some(another)) = tokio::time::timeout(FILM_LOOKUP_BUDGET, ask).await else { return false };
    st.indexers.other_films.put(&title, year, film, another, now);
    another
}

/// What the instance's opt-in checks of a grab are to judge it by.
struct GrabChecks {
    /// Refuse a grab that cannot improve its item (docs/specs/queue-automation.md §11).
    no_upgrade: bool,
    /// Refuse one whose real audio cannot (docs/specs/indexer-proxy.md §5.8.1).
    audio: bool,
    gate: crate::queue::grab_gate::Gate,
}

impl GrabChecks {
    /// Whether what the release was heard to hold refuses it: every video that was read.
    fn audio_fails(&self, heard: &audio::Heard) -> bool {
        !heard.is_empty() && heard.iter().all(|tracks| self.gate.audio_fails(tracks))
    }
}

/// The checks switched on for the instance and what they need to know of the release. `None` lets
/// the grab through: neither is on, or something about the release or its items is not certain.
async fn grab_checks(st: &AppState, instance_id: i64, usenet: bool, title: Option<&str>) -> Option<GrabChecks> {
    let title = title?;
    let inst = crate::db::library::get_instance(&st.db, instance_id).await.ok()??;
    let settings = crate::settings::InstanceSettings::from_db(&inst.settings_json);
    let no_upgrade = settings.refuse_no_upgrade_grabs;
    let audio = usenet && settings.check_grab_audio && crate::db::usenet::any_enabled(&st.db).await.unwrap_or(false);
    if !no_upgrade && !audio {
        return None;
    }
    let kind = if inst.kind == "radarr" { crate::arr::ArrKind::Radarr } else { crate::arr::ArrKind::Sonarr };
    let titles = st.titles.snapshot();
    let gate = crate::queue::grab_gate::load(&st.db, &titles.index, instance_id, kind, title)
        .await
        .inspect_err(|e| tracing::warn!(instance = instance_id, error = %e, "judging a grab failed; it goes through"))
        .ok()??;
    Some(GrabChecks { no_upgrade, audio, gate })
}

/// Whether the release in the NZB `body` surely lacks the audio its items want. What it holds is
/// read from Usenet once and remembered; anything uncertain lets it through.
async fn audio_missing(st: &AppState, ix: &IndexerRow, checks: &GrabChecks, key: [u8; 32], body: &[u8]) -> bool {
    let now = crate::now();
    if let Some(heard) = st.indexers.heard_audio.get(&key, now) {
        return checks.audio_fails(&heard);
    }
    let Ok(nzb) = crate::usenet::nzb::parse(body) else { return false };
    let Some(providers) = super::usenet::provider_configs(st).await else { return false };
    let Ok(fetcher) = st.streams.fetcher(&providers).await else { return false };
    let heard = audio::listen(&fetcher, &nzb, checks.gate.pack, audio::BUDGET).await;
    let missing = heard.as_ref().is_some_and(|h| checks.audio_fails(h));
    // Counts only: the release stays unnamed here (its request log row names it, as for any grab).
    tracing::debug!(indexer = ix.id, videos = heard.as_ref().map(Vec::len), missing, "release audio checked");
    if let Some(heard) = heard {
        st.indexers.heard_audio.put(key, heard, now);
    }
    if missing {
        tracing::info!(indexer = ix.id, "a Usenet release lacks the wanted audio; the *arr was told it is gone");
    }
    missing
}

async fn download(
    State(st): State<AppState>,
    Path((instance_id, indexer_id, token)): Path<(i64, i64, String)>,
    PeerIp(ip): PeerIp,
) -> Response {
    let user = format!("torznab-dl:{instance_id}");
    let now = crate::now();
    if st.key_throttle.is_locked(&user, ip, now) {
        return retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900);
    }
    // Any failure past the token is also "no such item": the *arr takes a 404 for a release that is
    // gone and tries the next one, where any other error marks the indexer failed (spec §5.5).
    let gone = || xml_error(StatusCode::NOT_FOUND, 300, "No such item");
    // The request log (spec §8.5): every grab of a genuine link, with the release it named.
    let started = std::time::Instant::now();
    let log = |title: Option<String>, origin: &'static str, error: Option<&'static str>| {
        st.indexers.log_request(RequestAdd {
            at: crate::now(),
            instance_id: Some(instance_id),
            indexer_id,
            kind: "grab",
            source: "arr",
            query: None,
            title,
            origin,
            error,
            ms: stats::millis(started.elapsed()),
            releases: 0,
            filtered: 0,
            extras: 0,
        });
    };
    let link = match st.indexers.open_link(instance_id, indexer_id, &token) {
        Ok(link) => link,
        Err(LinkRefused::Forged) => {
            st.key_throttle.record_failure(&user, ip, now);
            return gone();
        }
        // Not a guess: counting it would lock the *arr out of every grab once it held a few too long.
        Err(LinkRefused::Expired { title }) => {
            if load_pair(&st, instance_id, indexer_id).await.is_some() {
                log(title, "error", Some("link_expired"));
            }
            return gone();
        }
    };
    let Some((ix, _)) = load_pair(&st, instance_id, indexer_id).await else { return gone() };
    let log = |origin, error| log(link.title.clone(), origin, error);
    let check = ix.protocol == "usenet" && grab_check_on(&st).await;
    let key = file_key(ix.id, &link.url);
    // A release found incomplete a little while ago costs neither a grab nor a check (spec §5.8).
    if check && st.indexers.verdicts.get(&key, crate::now()) == Some(complete::Verdict::Incomplete) {
        st.indexers.count(ix.id, "grab_incomplete");
        log("error", Some("release_incomplete"));
        return gone();
    }
    // Another film under this one's id: the *arr would download it and could not import it.
    if is_other_film(&st, instance_id, link.title.as_deref(), link.film).await {
        log("error", Some("grab_other_film"));
        return gone();
    }
    // Opt-in: a grab that surely cannot improve its item is refused before a byte is fetched,
    // with the same 404 as a release that is gone, which costs the indexer nothing in the *arr.
    let checks = grab_checks(&st, instance_id, ix.protocol == "usenet", link.title.as_deref()).await;
    if checks.as_ref().is_some_and(|c| c.no_upgrade && c.gate.no_upgrade()) {
        log("error", Some("grab_not_an_upgrade"));
        return gone();
    }
    // Opt-in too: its audio, read from Usenet. Known from an earlier try, it costs no grab.
    let audio = checks.filter(|c| c.audio);
    if let Some(c) = &audio
        && st.indexers.heard_audio.get(&key, crate::now()).is_some_and(|h| c.audio_fails(&h))
    {
        log("error", Some("grab_audio_missing"));
        return gone();
    }
    match grab(&st, &ix, &link.url, link.magnet.as_deref()).await {
        Ok(file) => {
            if check && file.content_type != MAGNET_TYPE && !checked_whole(&st, &ix, key, &file.body).await {
                log("error", Some("release_incomplete"));
                return gone();
            }
            if let Some(c) = &audio
                && file.content_type != MAGNET_TYPE
                && audio_missing(&st, &ix, c, key, &file.body).await
            {
                log("error", Some("grab_audio_missing"));
                return gone();
            }
            log(file.origin, None);
            note_offer(&st, instance_id, ix.id, &link, None);
            // A grab of a release an extra title search brought (a retry from the file copy is no second one).
            if file.origin == "miss"
                && let Some(via) = &link.via
            {
                st.titles.note_yield(instance_id, ix.id, via, 0, 0, 0, 1);
            }
            served(file.body, &file.content_type, &format!("release.{}", file_ext(&ix)))
        }
        Err(code) => {
            log("error", Some(code));
            // A spent download limit, ours or the indexer's: the same release from another indexer
            // linked to this instance (spec §5.9).
            if matches!(code, "grab_limit_reached" | "indexer_rate_limited")
                && let Ok(Some(resp)) = tokio::time::timeout(
                    elsewhere::BUDGET,
                    from_elsewhere(&st, instance_id, &ix, &link, check, audio.as_ref()),
                )
                .await
            {
                return resp;
            }
            gone()
        }
    }
}

/// Record a served download for the overlap report (spec §8.3.1): the release under the indexer's
/// own name and, when it was renamed, the name the *arr got. `others` when who else has it is
/// already known. A link without a title names nothing to compare.
fn note_offer(
    st: &AppState,
    instance_id: i64,
    indexer_id: i64,
    link: &crate::indexers::service::OpenLink,
    others: Option<Vec<i64>>,
) {
    let Some(sent) = link.title.clone() else { return };
    let (title, sent_title) = match link.original_title.clone() {
        Some(own) if own != sent => (own, Some(sent)),
        _ => (sent, None),
    };
    st.indexers.log_grab_offer(crate::db::grab_offers::OfferAdd {
        at: crate::now(),
        instance_id,
        indexer_id,
        title,
        sent_title,
        others,
    });
}

/// The release `link` names, fetched from another indexer of the same protocol linked to the
/// instance, when `ix` refused it for its download limit (spec §5.9). Searched by its title through
/// the cache and budgets like any search; a candidate must be the same release
/// ([`elsewhere::same`]), and passes the completeness check like a grab of its own.
async fn from_elsewhere(
    st: &AppState,
    instance_id: i64,
    ix: &IndexerRow,
    link: &crate::indexers::service::OpenLink,
    check: bool,
    audio: Option<&GrabChecks>,
) -> Option<Response> {
    let title = link.original_title.as_deref().or(link.title.as_deref())?;
    let text = elsewhere::query_text(title)?;
    let want = elsewhere::Wanted { title, size: link.size, infohash: link.infohash.as_deref() };
    let now = crate::now();
    let mut candidates: Vec<(i64, IndexerRow)> = Vec::new();
    for l in db::links_for_instance(&st.db, instance_id).await.ok()? {
        if !l.enabled || l.indexer_id == ix.id {
            continue;
        }
        let Some(other) = db::get(&st.db, l.indexer_id).await.ok().flatten() else { continue };
        let usable = other.enabled
            && other.protocol == ix.protocol
            && other.state != "disabled"
            && other.backoff_until.is_none_or(|b| b <= now);
        if usable {
            candidates.push((l.priority.unwrap_or(other.priority), other));
        }
    }
    candidates.sort_by_key(|(p, o)| (*p, o.id));
    let query = Query::parse(&[("t".to_owned(), "search".to_owned()), ("q".to_owned(), text)]).ok()?;
    for (_, other) in candidates.into_iter().take(elsewhere::MAX_INDEXERS) {
        let started = std::time::Instant::now();
        let Ok((page, _)) = st.indexers.search(&other, &query).await else { continue };
        let Some(r) = page.releases.iter().find(|r| elsewhere::same(&want, r)) else { continue };
        let Some(url) = st.indexers.stored_url(other.id, &r.link) else { continue };
        let Ok(file) = grab(st, &other, &url, attr(r, "magneturl")).await else { continue };
        if check
            && file.content_type != MAGNET_TYPE
            && !checked_whole(st, &other, file_key(other.id, &url), &file.body).await
        {
            continue;
        }
        if let Some(c) = audio
            && file.content_type != MAGNET_TYPE
            && audio_missing(st, &other, c, file_key(other.id, &url), &file.body).await
        {
            continue;
        }
        st.indexers.count(ix.id, "grab_elsewhere");
        st.indexers.log_request(RequestAdd {
            at: crate::now(),
            instance_id: Some(instance_id),
            indexer_id: other.id,
            kind: "grab",
            source: "arr",
            query: None,
            title: link.title.clone(),
            origin: file.origin,
            error: None,
            ms: stats::millis(started.elapsed()),
            releases: 0,
            filtered: 0,
            extras: 0,
        });
        note_offer(st, instance_id, other.id, link, Some(vec![ix.id]));
        tracing::info!(indexer = ix.id, from = other.id, "a grab over the download limit came from another indexer");
        return Some(served(file.body, &file.content_type, &format!("release.{}", file_ext(&other))));
    }
    None
}

// ---- client keys: other tools than the *arr (spec §5.11) ----------------------------------------

/// The one failure a client gets for an unknown or disabled client, a wrong key and an indexer it may
/// not use; failures count in the lockout like an instance key's.
fn client_denied(st: &AppState, client_id: i64, ip: IpAddr) -> Box<Response> {
    let user = format!("torznab-client:{client_id}");
    let now = crate::now();
    let locked = st.key_throttle.is_locked(&user, ip, now);
    st.key_throttle.record_failure(&user, ip, now);
    Box::new(if locked {
        retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900)
    } else {
        denied()
    })
}

/// The client and the indexer a request names, when the key is right and the client may use it.
async fn client_authorize(
    st: &AppState,
    client_id: i64,
    indexer_id: i64,
    presented: Option<&str>,
    ip: IpAddr,
) -> Result<(crate::db::clients::ClientRow, IndexerRow), Box<Response>> {
    let user = format!("torznab-client:{client_id}");
    if st.key_throttle.is_locked(&user, ip, crate::now()) {
        return Err(Box::new(retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900)));
    }
    let internal = || Box::new(xml_error(StatusCode::INTERNAL_SERVER_ERROR, 900, "Internal error"));
    let client =
        if client_id >= 1 { crate::db::clients::get(&st.db, client_id).await.map_err(|_| internal())? } else { None };
    // A missing client is compared against a dummy, so the time does not tell which ids exist.
    let plain = client.as_ref().and_then(|c| st.key.decrypt(&c.key_enc, &crate::db::clients::key_aad(c.id)).ok());
    let dummy = [0u8; 64];
    let exp: &[u8] = plain.as_ref().map_or(&dummy[..], |k| k.as_slice());
    let same = crate::hash::ct_eq(exp, presented.unwrap_or("").as_bytes());
    let Some(client) = client.filter(|c| same && plain.is_some() && c.usable()) else {
        return Err(client_denied(st, client_id, ip));
    };
    if indexer_id < 1 || !client.may_use(indexer_id) {
        return Err(client_denied(st, client_id, ip));
    }
    let ix = db::get(&st.db, indexer_id).await.map_err(|_| internal())?;
    let Some(ix) = ix.filter(|i| i.enabled) else { return Err(client_denied(st, client_id, ip)) };
    let _ = crate::db::clients::touch(&st.db, client.id, crate::now()).await;
    Ok((client, ix))
}

/// The request-log row of a client's call (spec §5.11): its canonical request, never the key.
fn client_row(ix: &IndexerRow, kind: &'static str, query: Option<String>, title: Option<String>) -> RequestAdd {
    RequestAdd {
        at: crate::now(),
        instance_id: None,
        indexer_id: ix.id,
        kind,
        source: "client",
        query,
        title,
        origin: "miss",
        error: None,
        ms: 0,
        releases: 0,
        filtered: 0,
        extras: 0,
    }
}

async fn client_api(
    State(st): State<AppState>,
    Path((client_id, indexer_id)): Path<(i64, i64)>,
    RawQuery(raw): RawQuery,
    PeerIp(ip): PeerIp,
    parts: axum::http::request::Parts,
) -> Response {
    let started = std::time::Instant::now();
    let raw = raw.unwrap_or_default();
    if raw.len() > MAX_QUERY {
        return param_error(ParamError::Invalid);
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes()).into_owned().collect();
    let presented = pairs.iter().find(|(k, _)| k == "apikey").map(|(_, v)| v.as_str());
    let (client, ix) = match client_authorize(&st, client_id, indexer_id, presented, ip).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };
    if let Err(wait) = st.indexers.client_allow(client.id, usize::try_from(client.requests_per_minute).unwrap_or(60)) {
        return retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many requests", wait);
    }
    let mut query = match Query::parse(&pairs) {
        Ok(q) => q,
        Err(e) => return param_error(e),
    };
    let clear = crate::http::arrived_in_clear(&st, &parts.extensions);
    let Some(origin) = origin(&st, &parts.headers, clear) else { return param_error(ParamError::Invalid) };
    let torrent = ix.protocol == "torrent";
    // `client_authorize` let only a client with readable lists through.
    let Some(allowed) = client.allowed_categories() else { return *client_denied(&st, client.id, ip) };
    let log = |kind: &'static str, canon: String, origin: &'static str, error: Option<&'static str>, n: usize| {
        let mut r = client_row(&ix, kind, Some(canon), None);
        r.origin = origin;
        r.error = error;
        r.ms = stats::millis(started.elapsed());
        r.releases = i64::try_from(n).unwrap_or(i64::MAX);
        st.indexers.log_client_request(r, client.id);
    };
    if query.mode == Mode::Caps {
        let caps = indexer_caps(&st, &ix)
            .await
            .unwrap_or_else(|| combine::effective(fallback_caps(&ix, &allowed), ix.ignores_ids));
        log("caps", query.canonical(), "hit", None, 0);
        return reply(StatusCode::OK, xml::caps_xml(&caps, &allowed), &[]);
    }
    // Only what the client was given: a search outside its categories asks nothing.
    if query.restrict_categories(&allowed).is_none() {
        log(query.kind().as_str(), query.canonical(), "hit", None, 0);
        return empty_page(torrent);
    }
    let canon = query.canonical();
    let kind = query.kind().as_str();
    // Its own daily searches (spec §5.11): over them, it waits for the next UTC day.
    let now = crate::now();
    match crate::db::clients::take_query(&st.db, client.id, db::day_of(now), client.queries_per_day).await {
        Ok(true) => {}
        Ok(false) => {
            log(kind, canon, "error", Some("client_queries_used"), 0);
            let wait = (86_400 - now.rem_euclid(86_400)).unsigned_abs();
            return retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many requests", wait);
        }
        Err(e) => {
            tracing::warn!(client = client.id, error = %e, "counting a client's search failed");
            return empty_page(torrent);
        }
    }
    // Never into the share of the indexer's own limit kept for the *arr's work.
    match st.indexers.search_keeping_reserve(&ix, &query).await {
        Ok((mut page, served)) => {
            if torrent {
                combine::enforce_seeders(&mut page, client.min_seeders);
            }
            let base =
                format!("{origin}{}/torznab/client/{}/{}", st.cfg.base_path.trim_end_matches('/'), client.id, ix.id);
            page.releases.retain_mut(|r| {
                match st.indexers.mint_client_link(client.id, ix.id, &r.link, &r.title, attr(r, "magneturl")) {
                    Some(token) => {
                        r.link = format!("{base}/dl/{token}");
                        true
                    }
                    None => false,
                }
            });
            log(kind, canon, served.as_str(), None, page.releases.len());
            reply(StatusCode::OK, xml::page_xml(&page, torrent, |r| r.link.clone()), &[x_cache(served)])
        }
        Err(e) => {
            log(kind, canon, "error", Some(e.code()), 0);
            unavailable(torrent)
        }
    }
}

async fn client_download(
    State(st): State<AppState>,
    Path((client_id, indexer_id, token)): Path<(i64, i64, String)>,
    PeerIp(ip): PeerIp,
) -> Response {
    let user = format!("torznab-client:{client_id}");
    let now = crate::now();
    if st.key_throttle.is_locked(&user, ip, now) {
        return retry_error(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts", 900);
    }
    let gone = || xml_error(StatusCode::NOT_FOUND, 300, "No such item");
    let started = std::time::Instant::now();
    let link = match st.indexers.open_client_link(client_id, indexer_id, &token) {
        Ok(l) => l,
        Err(LinkRefused::Forged) => {
            st.key_throttle.record_failure(&user, ip, now);
            return gone();
        }
        Err(LinkRefused::Expired { .. }) => return gone(),
    };
    // The link is the credential, as for an *arr (§5.1); the client must still exist, be on, and may use the indexer.
    let client = crate::db::clients::get(&st.db, client_id).await.ok().flatten().filter(|c| c.may_use(indexer_id));
    let ix = db::get(&st.db, indexer_id).await.ok().flatten().filter(|i| i.enabled);
    let (Some(client), Some(ix)) = (client, ix) else { return gone() };
    let log = |origin: &'static str, error: Option<&'static str>| {
        let mut r = client_row(&ix, "grab", None, None);
        r.title = link.title.clone();
        r.origin = origin;
        r.error = error;
        r.ms = stats::millis(started.elapsed());
        st.indexers.log_client_request(r, client.id);
    };
    // Past the file copy a retry is served from, a grab spends the client's day first, then the indexer's.
    let key = file_key(ix.id, &link.url);
    let copied = db::file_get(&st.db, &key, now).await.ok().flatten().is_some();
    if !copied
        && !crate::db::clients::take_grab(&st.db, client.id, db::day_of(now), client.grabs_per_day)
            .await
            .unwrap_or(false)
    {
        log("error", Some("grab_limit_reached"));
        return gone();
    }
    match grab(&st, &ix, &link.url, link.magnet.as_deref()).await {
        Ok(file) => {
            log(file.origin, None);
            served(file.body, &file.content_type, &format!("release.{}", file_ext(&ix)))
        }
        Err(code) => {
            log("error", Some(code));
            gone()
        }
    }
}

/// Whether `/dl` checks Usenet releases for completeness: the setting is on and a provider is
/// enabled (spec §5.8).
async fn grab_check_on(st: &AppState) -> bool {
    crate::db::usenet::grab_check(&st.db).await.unwrap_or(false)
        && crate::db::usenet::any_enabled(&st.db).await.unwrap_or(false)
}

/// Ask the providers about the NZB `body` within [`complete::BUDGET`]. `false` = clearly incomplete,
/// counted and remembered. An NZB that cannot be read or checked goes through as it is: the download
/// client judges it then, as before.
async fn checked_whole(st: &AppState, ix: &IndexerRow, key: [u8; 32], body: &[u8]) -> bool {
    let now = crate::now();
    if let Some(v) = st.indexers.verdicts.get(&key, now) {
        return v != complete::Verdict::Incomplete;
    }
    let Ok(nzb) = crate::usenet::nzb::parse(body) else { return true };
    let plan = complete::plan(&nzb);
    let fetcher = match super::usenet::provider_configs(st).await {
        Some(providers) => st.streams.fetcher(&providers).await.ok(),
        None => None,
    };
    let Some(fetcher) = fetcher else {
        st.indexers.count(ix.id, "grab_unchecked");
        return true;
    };
    let o = complete::check(&fetcher, &plan, complete::BUDGET).await;
    st.indexers.verdicts.put(key, o.verdict, now);
    // Counts only: the release stays unnamed here (its request log row names it, as for any grab).
    tracing::debug!(
        indexer = ix.id,
        verdict = o.verdict.as_str(),
        asked = o.asked,
        missing = o.missing,
        unanswered = o.unanswered,
        "release completeness checked"
    );
    match o.verdict {
        complete::Verdict::Complete => {
            st.indexers.count(ix.id, "grab_checks");
            true
        }
        complete::Verdict::Incomplete => {
            st.indexers.count(ix.id, "grab_checks");
            st.indexers.count(ix.id, "grab_incomplete");
            tracing::info!(
                indexer = ix.id,
                asked = o.asked,
                missing = o.missing,
                "a Usenet release is incomplete on the providers; the *arr was told it is gone"
            );
            false
        }
        complete::Verdict::Unknown => {
            st.indexers.count(ix.id, "grab_unchecked");
            true
        }
    }
}

/// The file cache's key of the release file behind `url` on indexer `id`.
pub(crate) fn file_key(id: i64, url: &str) -> [u8; 32] {
    let mut h = crate::hash::Sha256::new();
    h.update(id.to_be_bytes());
    h.update(url.as_bytes());
    h.finalize()
}

/// A release file, from the file cache or the indexer. With [`MAGNET_TYPE`], the magnet URI.
pub(crate) struct Grabbed {
    pub body: Vec<u8>,
    pub content_type: String,
    /// "hit" (the file cache) or "miss" (the indexer), for the request log.
    pub origin: &'static str,
}

pub(crate) fn file_ext(ix: &IndexerRow) -> &'static str {
    if ix.protocol == "torrent" { "torrent" } else { "nzb" }
}

/// Fetch the release file behind `url` within the indexer's grab budget. A retried grab is served
/// from the last few minutes' copy and costs no second grab. A torrent link that is a magnet needs
/// no fetch, and `magnet`, the release's own, stands in when the file cannot be had. The error is
/// the request log's code.
pub(crate) async fn grab(
    st: &AppState,
    ix: &IndexerRow,
    url: &str,
    magnet: Option<&str>,
) -> Result<Grabbed, &'static str> {
    let now = crate::now();
    let rules = if ix.protocol == "torrent" { &TORRENT_RULES } else { &NZB_RULES };
    if xml::is_magnet(url) && !rules.magnet {
        return Err("indexer_link_refused");
    }
    let timeout = std::time::Duration::from_secs(ix.timeout_s.clamp(5, 25) as u64);
    let file_key = file_key(ix.id, url);
    if let Ok(Some((content_type, body))) = db::file_get(&st.db, &file_key, now).await {
        return Ok(Grabbed { body, content_type, origin: "hit" });
    }
    let (limit, unit) = ix.grab_limit();
    match db::take_in(&st.db, ix.id, now, "grabs", limit, unit).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::info!(indexer = ix.id, "the day's grab limit is spent; a release download was refused");
            return Err("grab_limit_reached");
        }
        Err(_) => return Err("internal_error"),
    }
    let keep = async |content_type: &'static str, body: Vec<u8>| {
        if body.len() <= FILE_CACHE_MAX {
            let _ = db::file_put(&st.db, &file_key, ix.id, content_type, &body, now + FILE_CACHE_SECS).await;
        }
        Grabbed { body, content_type: content_type.to_owned(), origin: "miss" }
    };
    if xml::is_magnet(url) {
        return Ok(keep(MAGNET_TYPE, url.as_bytes().to_vec()).await);
    }
    let Some((http, public_only)) = st.indexers.download_client(ix, url).await else {
        return Err("internal_error");
    };
    let client = Caller { http, identity: Identity::of(ix) };
    let Ok(base) = reqwest::Url::parse(&ix.base_url) else { return Err("internal_error") };
    let upstream_started = std::time::Instant::now();
    let fetched = upstream::download(&client, url, &base, ix.allow_http, public_only, timeout, rules).await;
    let outcome = fetched.as_ref().map_or_else(stats::outcome_of, |_| "ok");
    st.indexers.record_call(ix.id, "grab", outcome, upstream_started.elapsed(), None);
    match fetched {
        Ok(file) => Ok(keep(file.content_type, file.body).await),
        Err(e) => {
            tracing::warn!(indexer = ix.id, error = %e, code = e.code(), "a release download failed");
            match magnet.filter(|_| rules.magnet) {
                Some(magnet) => Ok(keep(MAGNET_TYPE, magnet.as_bytes().to_vec()).await),
                None => Err(e.code()),
            }
        }
    }
}

/// A release file as an attachment named `filename` (ASCII letters, digits, `.`, `-`, `_` only). A
/// magnet is a redirect to it, which the *arr hands to the download client (spec §5.4).
pub(crate) fn served(body: Vec<u8>, content_type: &str, filename: &str) -> Response {
    if content_type == MAGNET_TYPE {
        let mut resp = match HeaderValue::from_bytes(&body) {
            Ok(magnet) => (StatusCode::FOUND, [(LOCATION, magnet)]).into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        };
        resp.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        resp.extensions_mut().insert(RawResponse);
        return resp;
    }
    let mut resp = Response::new(Body::from(body));
    let h = resp.headers_mut();
    if let Ok(v) = HeaderValue::from_str(content_type) {
        h.insert(CONTENT_TYPE, v);
    }
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        h.insert(CONTENT_DISPOSITION, v);
    }
    resp.extensions_mut().insert(RawResponse);
    resp
}
