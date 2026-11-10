//! Reading a download client's own queue, read-only (docs/specs/queue-automation.md §5.10): is it
//! paused, how fast, how much disk is free, and where each of the *arr's downloads stands in it. The
//! *arr's queue says only "downloading" for a download stuck behind a 300 GB pack or in a paused
//! client; this tells them apart. SABnzbd by `mode=queue`, NZBGet by the JSON-RPC methods `status`
//! and `listgroups`. Nothing is ever changed on the client.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{Value, json};
use utoipa::ToSchema;

use super::{Kind, Target};
use crate::db::download_client::{self as db, ClientRow};
use crate::hunt::Deps;

/// Below this much free space a client counts as out of space.
pub const DISK_FULL_BYTES: i64 = 1 << 30;
/// A reading older than this holds nothing back and explains nothing.
pub const FRESH_SECS: i64 = 2 * 3600;
/// Slots read at most; a queue longer than this is cut (positions past it are unknown).
const MAX_SLOTS: usize = 2000;
const MB: f64 = 1024.0 * 1024.0;

/// One download in the client's queue, in queue order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// The id the *arr knows the download by (SABnzbd's nzo_id, NZBGet's NZBID).
    pub id: String,
    pub left_bytes: i64,
    /// The slot itself is paused.
    pub paused: bool,
}

/// What the client said about its queue.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClientQueue {
    pub paused: bool,
    pub speed_bps: i64,
    /// Free space where it downloads; `None` when it does not say.
    pub free_bytes: Option<i64>,
    pub left_bytes: i64,
    pub slots: Vec<Slot>,
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|f: &f64| f.is_finite() && *f >= 0.0)
}

fn bytes(mb: Option<f64>) -> i64 {
    mb.map_or(0, |m| (m * MB).min(i64::MAX as f64) as i64)
}

/// SABnzbd's `mode=queue` answer.
pub fn parse_sab(v: &Value) -> Option<ClientQueue> {
    let q = v.get("queue")?;
    let slots = q
        .get("slots")
        .and_then(Value::as_array)
        .map(|s| {
            s.iter()
                .take(MAX_SLOTS)
                .filter_map(|s| {
                    Some(Slot {
                        id: s.get("nzo_id")?.as_str()?.chars().take(128).collect(),
                        left_bytes: bytes(num(s.get("mbleft"))),
                        paused: s.get("status").and_then(Value::as_str) == Some("Paused"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ClientQueue {
        paused: q.get("paused").and_then(Value::as_bool).unwrap_or(false),
        // kbpersec is KiB per second.
        speed_bps: num(q.get("kbpersec")).map_or(0, |k| (k * 1024.0) as i64),
        // diskspace1: GiB free in the incomplete (download) folder.
        free_bytes: num(q.get("diskspace1")).map(|g| (g * 1024.0 * MB) as i64),
        left_bytes: bytes(num(q.get("mbleft"))),
        slots,
    })
}

/// NZBGet's `status` and `listgroups` answers (their `result`).
pub fn parse_nzbget(status: &Value, groups: &Value) -> Option<ClientQueue> {
    let s = status.get("result")?;
    let slots = groups
        .get("result")
        .and_then(Value::as_array)
        .map(|g| {
            g.iter()
                .take(MAX_SLOTS)
                .filter_map(|g| {
                    Some(Slot {
                        id: g.get("NZBID")?.as_i64()?.to_string(),
                        left_bytes: bytes(num(g.get("RemainingSizeMB"))),
                        paused: g.get("Status").and_then(Value::as_str) == Some("PAUSED"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(ClientQueue {
        paused: s.get("DownloadPaused").and_then(Value::as_bool).unwrap_or(false),
        speed_bps: num(s.get("DownloadRate")).map_or(0, |r| r as i64),
        free_bytes: num(s.get("FreeDiskSpaceMB")).map(|m| bytes(Some(m))),
        left_bytes: bytes(num(s.get("RemainingSizeMB"))),
        slots,
    })
}

/// Read the client's queue.
pub async fn read(http: &reqwest::Client, t: &Target) -> Result<ClientQueue, &'static str> {
    match t.kind {
        Kind::Sabnzbd => {
            let limit = MAX_SLOTS.to_string();
            let query = [
                ("mode", "queue"),
                ("output", "json"),
                ("limit", limit.as_str()),
                ("apikey", t.secret.expose_secret()),
            ];
            let resp = http
                .get(t.url("/api", &query))
                .timeout(super::TIMEOUT)
                .send()
                .await
                .map_err(|e| super::transport(&e))?;
            let answer = super::json_of(&super::read_answer_capped(resp, 4 << 20).await?)?;
            match parse_sab(&answer) {
                Some(q) => Ok(q),
                None => super::sab_verdict(&answer).and(Err("protocol")),
            }
        }
        Kind::Nzbget => {
            let status = super::nzbget_call(http, t, "status", json!([])).await?;
            let groups = super::nzbget_call_capped(http, t, "listgroups", json!([0]), 4 << 20).await?;
            parse_nzbget(&status, &groups).ok_or("protocol")
        }
    }
}

/// Why the client holds downloads back as a whole: `paused` or `disk_full`.
pub fn held(q: &ClientQueue) -> Option<&'static str> {
    if q.paused {
        Some("paused")
    } else if q.free_bytes.is_some_and(|f| f < DISK_FULL_BYTES) && q.left_bytes > 0 {
        Some("disk_full")
    } else {
        None
    }
}

/// Where download `id` stands: its place (1 = next) and the bytes still to come before it.
pub fn place(q: &ClientQueue, id: &str) -> Option<(usize, i64)> {
    let mut ahead = 0i64;
    for (i, s) in q.slots.iter().enumerate() {
        if s.id == id {
            return Some((i + 1, ahead));
        }
        ahead = ahead.saturating_add(s.left_bytes);
    }
    None
}

// ---- the last reading per instance ---------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Reading {
    pub at: i64,
    pub client_id: i64,
    pub result: Result<ClientQueue, &'static str>,
}

static READINGS: Mutex<Option<HashMap<i64, Reading>>> = Mutex::new(None);

pub fn last(instance_id: i64) -> Option<Reading> {
    READINGS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&instance_id).cloned())
}

fn store(instance_id: i64, reading: Option<Reading>) {
    let mut map = READINGS.lock().unwrap_or_else(|e| e.into_inner());
    let map = map.get_or_insert_with(HashMap::new);
    match reading {
        Some(r) => map.insert(instance_id, r),
        None => map.remove(&instance_id),
    };
}

/// A fresh reading's hold, if any.
pub fn holding(instance_id: i64, now: i64) -> Option<&'static str> {
    let r = last(instance_id).filter(|r| now - r.at <= FRESH_SECS)?;
    r.result.as_ref().ok().and_then(held)
}

/// The client opened: its target and the HTTP client through its proxy.
pub fn open(deps: &Deps, row: &ClientRow) -> Result<(Target, reqwest::Client), &'static str> {
    let kind = Kind::parse(&row.kind).ok_or("unreadable")?;
    let plain = deps.key.decrypt(&row.secret_enc, &db::secret_aad(row.id)).map_err(|_| "unreadable")?;
    let secret = String::from_utf8(plain.to_vec()).map_err(|_| "unreadable")?;
    let base = crate::arr::validate_base_url(&row.base_url, row.allow_http).map_err(|_| "unreadable")?;
    let http = match row.proxy_id {
        None => deps.http.reqwest().clone(),
        Some(id) => {
            let p = row
                .proxy_url_enc
                .as_deref()
                .and_then(|enc| crate::proxy::open(&deps.key, id, enc))
                .ok_or("proxy_unusable")?;
            deps.http.through(p.url()).map_err(|_| "proxy_unusable")?.reqwest().clone()
        }
    };
    let target =
        Target { kind, base, secret: secret.into(), username: row.username.clone(), category: row.category.clone() };
    Ok((target, http))
}

/// Read the queue of the client linked to the instance, keep it, and tell the channels when it
/// starts holding downloads back. `None` when no (enabled) client is linked.
pub async fn refresh(deps: &Deps, instance_id: i64, now: i64) -> Result<Option<Reading>, sqlx::Error> {
    let linked = crate::db::library::queue_client(&deps.db, instance_id).await?;
    let Some(row) = (match linked {
        Some(id) => db::get(&deps.db, id).await?.filter(|r| r.enabled),
        None => None,
    }) else {
        store(instance_id, None);
        return Ok(None);
    };
    let before = holding(instance_id, now);
    let result = match open(deps, &row) {
        Ok((target, http)) => read(&http, &target).await,
        Err(code) => Err(code),
    };
    if let Err(code) = result {
        tracing::info!(instance = instance_id, client = row.id, code, "reading the download client's queue failed");
    }
    let reading = Reading { at: now, client_id: row.id, result };
    store(instance_id, Some(reading.clone()));
    let after = holding(instance_id, now);
    if let Some(why) = after
        && after != before
    {
        tracing::warn!(instance = instance_id, reason = why, "the download client holds downloads back");
        crate::notify::raise(
            crate::notify::Event::new(crate::notify::Kind::DownloadClientHeld).instance(instance_id).detail(why),
        );
    }
    Ok(Some(reading))
}

/// What the client says about one download of the *arr's queue (`d:<id>` group key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ClientNote {
    /// `paused` (the client), `disk_full`, `slot_paused` (this download), `queued` (behind
    /// others), `downloading` (first in line), `not_in_client` (the client does not list it), or
    /// `unreachable` (the last reading failed).
    pub state: String,
    /// 1 = next.
    pub position: Option<usize>,
    /// Bytes still to download before it.
    pub bytes_ahead: Option<i64>,
}

/// The note for the download the *arr knows as `download_id`, from a fresh reading.
pub fn note(instance_id: i64, download_id: &str, now: i64) -> Option<ClientNote> {
    let r = last(instance_id).filter(|r| now - r.at <= FRESH_SECS)?;
    let note = |state: &str, place: Option<(usize, i64)>| ClientNote {
        state: state.to_owned(),
        position: place.map(|p| p.0),
        bytes_ahead: place.map(|p| p.1),
    };
    let q = match &r.result {
        Ok(q) => q,
        Err(_) => return Some(note("unreachable", None)),
    };
    let place = place(q, download_id);
    let slot_paused = q.slots.iter().any(|s| s.id == download_id && s.paused);
    Some(match (held(q), place) {
        (Some(why), p) => note(why, p),
        (None, None) => note("not_in_client", None),
        (None, Some(_)) if slot_paused => note("slot_paused", place),
        (None, Some((1, _))) => note("downloading", place),
        (None, Some(_)) => note("queued", place),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As SABnzbd 4 answers `mode=queue` (fields per its API documentation; values made up).
    fn sab(paused: bool, disk_gb: &str) -> Value {
        json!({ "queue": {
            "status": if paused { "Paused" } else { "Downloading" }, "paused": paused,
            "kbpersec": "2048.00", "mbleft": "308224.00", "diskspace1": disk_gb, "noofslots": 3,
            "slots": [
                { "index": 0, "nzo_id": "SABnzbd_nzo_big", "status": "Downloading", "mb": "307200", "mbleft": "307000.00", "filename": "x" },
                { "index": 1, "nzo_id": "SABnzbd_nzo_mid", "status": "Paused", "mb": "1024", "mbleft": "1024.00", "filename": "y" },
                { "index": 2, "nzo_id": "SABnzbd_nzo_ours", "status": "Queued", "mb": "200", "mbleft": "200.00", "filename": "z" }
            ] } })
    }

    #[test]
    fn a_sabnzbd_queue_is_read_with_places_and_bytes_ahead() {
        let q = parse_sab(&sab(false, "512.5")).unwrap();
        assert_eq!((q.paused, q.speed_bps, q.slots.len()), (false, 2048 * 1024, 3));
        assert_eq!(q.free_bytes, Some((512.5 * 1024.0 * MB) as i64));
        assert_eq!(place(&q, "SABnzbd_nzo_ours"), Some((3, ((307_000.0 + 1024.0) * MB) as i64)));
        assert_eq!(place(&q, "SABnzbd_nzo_big"), Some((1, 0)));
        assert_eq!(place(&q, "gone"), None);
        assert_eq!(held(&q), None);
        assert_eq!(held(&parse_sab(&sab(true, "512")).unwrap()), Some("paused"));
        assert_eq!(held(&parse_sab(&sab(false, "0.4")).unwrap()), Some("disk_full"));
        assert!(parse_sab(&json!({ "status": false, "error": "API Key Incorrect" })).is_none());
        assert!(q.slots[1].paused);
    }

    #[test]
    fn an_nzbget_queue_is_read_from_status_and_groups() {
        let status = json!({ "result": { "DownloadPaused": true, "DownloadRate": 1_000_000, "FreeDiskSpaceMB": 800, "RemainingSizeMB": 3000 } });
        let groups = json!({ "result": [
            { "NZBID": 7, "Status": "DOWNLOADING", "RemainingSizeMB": 2000 },
            { "NZBID": 9, "Status": "QUEUED", "RemainingSizeMB": 1000 }
        ] });
        let q = parse_nzbget(&status, &groups).unwrap();
        assert_eq!((q.paused, q.speed_bps, q.free_bytes), (true, 1_000_000, Some(800 * (1 << 20))));
        assert_eq!(place(&q, "9"), Some((2, 2000 * (1 << 20))));
        assert_eq!(held(&q), Some("paused"), "paused comes before the disk");
        assert!(parse_nzbget(&json!({ "error": "x" }), &groups).is_none());
    }

    #[test]
    fn a_note_says_why_a_download_does_not_move() {
        let q = parse_sab(&sab(false, "500")).unwrap();
        store(-7, Some(Reading { at: 100, client_id: 1, result: Ok(q) }));
        let n = note(-7, "SABnzbd_nzo_ours", 100).unwrap();
        assert_eq!((n.state.as_str(), n.position), ("queued", Some(3)));
        assert_eq!(note(-7, "SABnzbd_nzo_mid", 100).unwrap().state, "slot_paused");
        assert_eq!(note(-7, "SABnzbd_nzo_big", 100).unwrap().state, "downloading");
        assert_eq!(note(-7, "other", 100).unwrap().state, "not_in_client");
        assert!(note(-7, "other", 100 + FRESH_SECS + 1).is_none(), "a stale reading says nothing");
        assert_eq!(holding(-7, 100), None);
        store(-7, Some(Reading { at: 100, client_id: 1, result: Ok(parse_sab(&sab(true, "500")).unwrap()) }));
        assert_eq!(holding(-7, 100), Some("paused"));
        assert_eq!(note(-7, "SABnzbd_nzo_ours", 100).unwrap().state, "paused");
        store(-7, Some(Reading { at: 100, client_id: 1, result: Err("unreachable") }));
        assert_eq!((holding(-7, 100), note(-7, "x", 100).unwrap().state.as_str()), (None, "unreachable"));
        store(-7, None);
    }
}
