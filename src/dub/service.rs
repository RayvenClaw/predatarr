//! What the proxy noticed about dubs, on its way to the database: held in memory, written every
//! few seconds in one transaction, as the other counters are. An observation already known costs
//! a hash probe, so a feed polled all day writes nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::SqlitePool;

use crate::db::dubs as db;
use crate::hunt::Supervisor;
use crate::lang::Lang;

/// How often observations are written, and what they changed is re-evaluated.
const FLUSH_EVERY: Duration = Duration::from_secs(30);
/// Pending observations kept at most, so a hostile feed cannot grow memory.
const PENDING_MAX: usize = 50_000;
/// Characters of a release name stored.
const RELEASE_MAX: usize = 200;

const DAY: i64 = 86_400;
/// How long a refusal already written is not written again. A change to the profiles drops the
/// stored ones (migration 0111's trigger), and this is how soon they come back.
const REFUSAL_REWRITE: i64 = 3_600;

#[derive(Default)]
struct Pending {
    seen: HashMap<(i64, i64, Lang), (i64, String)>,
    searched: HashMap<(i64, i64), i64>,
    verdicts: HashMap<(i64, i64, Lang), db::Verdict>,
}

impl Pending {
    fn len(&self) -> usize {
        self.seen.len() + self.searched.len() + self.verdicts.len()
    }
}

#[derive(Default)]
struct Known {
    seen: HashSet<(i64, i64, Lang)>,
    /// The day a scope's search was last counted.
    searched: HashMap<(i64, i64), i64>,
    /// The profile that judged a scope's releases in a language, whether it refused all of them,
    /// and when that was last written.
    verdicts: HashMap<(i64, i64, Lang), (i64, bool, i64)>,
}

pub struct Dubs {
    db: SqlitePool,
    pending: Mutex<Pending>,
    known: Mutex<Known>,
}

impl Dubs {
    pub fn new(db: SqlitePool) -> Arc<Self> {
        Arc::new(Self { db, pending: Mutex::default(), known: Mutex::default() })
    }

    /// A release in `lang` for this scope came through.
    pub fn note_seen(&self, media_id: i64, season: i64, lang: Lang, release: &str, now: i64) {
        let key = (media_id, season, lang);
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if known.seen.contains(&key) {
            return;
        }
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.len() >= PENDING_MAX {
            return;
        }
        known.seen.insert(key);
        p.seen.insert(key, (now, release.chars().take(RELEASE_MAX).collect()));
    }

    /// A search for this scope worked: count its day.
    pub fn note_search(&self, media_id: i64, season: i64, now: i64) {
        let day = now.div_euclid(DAY);
        let key = (media_id, season);
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if known.searched.get(&key) == Some(&day) {
            return;
        }
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.len() >= PENDING_MAX {
            return;
        }
        known.searched.insert(key, day);
        p.searched.insert(key, now);
    }

    /// How the item's own profile judged a release in `lang` for this scope (spec §4.1): `rule`
    /// refuses it, `None` lets the *arr take it. One it may take settles the scope for that
    /// profile; a refusal is written only while nothing better is known.
    pub fn note_verdict(
        &self,
        key: (i64, i64, Lang),
        profile: i64,
        rule: Option<&'static str>,
        release: &str,
        now: i64,
    ) {
        let refused = rule.is_some();
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        match known.verdicts.get(&key) {
            Some(&(p, false, _)) if p == profile => return,
            Some(&(p, true, at)) if p == profile && refused && now - at < REFUSAL_REWRITE => return,
            _ => {}
        }
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if p.len() >= PENDING_MAX {
            return;
        }
        known.verdicts.insert(key, (profile, refused, now));
        let release = release.chars().take(RELEASE_MAX).collect();
        p.verdicts.insert(key, db::Verdict { profile, rule, release, at: now });
    }

    /// Write out what is pending, keeping it for the next time on failure. Returns the titles
    /// whose evidence changed.
    pub async fn flush(&self) -> Vec<db::TitleRef> {
        let (seen, searched, verdicts) = {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut p.seen), std::mem::take(&mut p.searched), std::mem::take(&mut p.verdicts))
        };
        if seen.is_empty() && searched.is_empty() && verdicts.is_empty() {
            return Vec::new();
        }
        match db::write(&self.db, &seen, &searched, &verdicts).await {
            Ok(changed) => changed,
            Err(e) => {
                tracing::warn!(error = %e, "writing the dub evidence failed; it is kept for the next try");
                let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                for (k, v) in seen {
                    p.seen.entry(k).or_insert(v);
                }
                for (k, v) in searched {
                    p.searched.entry(k).or_insert(v);
                }
                for (k, v) in verdicts {
                    p.verdicts.entry(k).or_insert(v);
                }
                Vec::new()
            }
        }
    }

    /// Background work: read what is known once, then write out and re-evaluate what changed.
    pub fn start(self: &Arc<Self>, hunt: Arc<Supervisor>) {
        let me = self.clone();
        tokio::spawn(async move {
            match db::known(&me.db).await {
                Ok((seen, searched, verdicts)) => {
                    let mut known = me.known.lock().unwrap_or_else(|e| e.into_inner());
                    known.seen.extend(seen);
                    known.searched.extend(searched);
                    let now = crate::now();
                    for (k, (profile, refused)) in verdicts {
                        known.verdicts.entry(k).or_insert((profile, refused, now));
                    }
                }
                Err(e) => tracing::warn!(error = %e, "reading the dub evidence failed"),
            }
            let mut flush = tokio::time::interval(FLUSH_EVERY);
            flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                flush.tick().await;
                let changed = me.flush().await;
                reevaluate(&hunt, &changed);
            }
        });
    }
}

/// Re-evaluate the titles that changed, off the flush's path: an instance's lock is held for
/// minutes by a full sync.
fn reevaluate(hunt: &Arc<Supervisor>, changed: &[db::TitleRef]) {
    let mut by_instance: BTreeMap<i64, (BTreeSet<i64>, BTreeSet<i64>)> = BTreeMap::new();
    for t in changed {
        let (movies, series) = by_instance.entry(t.instance_id).or_default();
        if t.kind == "movie" { movies } else { series }.insert(t.arr_id);
    }
    for (instance, (movies, series)) in by_instance {
        let hunt = hunt.clone();
        tokio::spawn(async move {
            let (movies, series): (Vec<i64>, Vec<i64>) = (movies.into_iter().collect(), series.into_iter().collect());
            if let Err(e) = hunt.evaluate_titles(instance, &movies, &series).await {
                tracing::warn!(instance, error = %e, "re-evaluating after new dub evidence failed");
            }
        });
    }
}
