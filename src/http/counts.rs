//! The library counts behind `/stats` (the navigation's badges, on every page), `/items/facets`,
//! `/library/facets`, `/library/storage` and the Titles page's judged items, kept until what they count changes. Each is a
//! pass over a whole table: about 270 ms at 200 000 items, asked again by every tab, every page that
//! shows them and every filter toggled back.
//!
//! The cache reads the event channel from its own receiver, drained at every lookup, so an event
//! sent before a request is always seen by it. `item.updated` changes all the item counts;
//! `hunt.updated` only the facets, as the statuses `/stats` counts come from findings and ignores,
//! which announce themselves as `item.updated`. `library.updated` changes the library facets. A
//! receiver that fell behind counts as every change. Entries also expire after [`MAX_AGE`]: an
//! ignore that runs out changes a status with no event, as can a write that announces nothing.
//!
//! The judged items have no event: aliases change from many places, so a cheap fingerprint of the
//! table tells whether the answer still holds. A source pass moves it all the time, which is when
//! the page polls every 2 s, so during one its coverage is redone only every [`PASS_GAP`].

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::broadcast::{self, error::TryRecvError};

use crate::db::items::Facets;
use crate::db::titles::{CoverageVersion, MediaListRow};
use crate::http::routes::library::LibraryFacets;
use crate::hunt::Event;
use crate::media::storage::Title as StorageTitle;
use crate::titles::lang::Langs;

/// The longest an entry is used.
pub const MAX_AGE: Duration = Duration::from_secs(30);
/// How long the judged items stand while a source pass keeps changing the aliases.
pub const PASS_GAP: Duration = Duration::from_secs(10);
/// Facet answers kept at once (one per filter): past that the oldest generation is dropped whole.
const MAX_FACETS: usize = 64;

/// `(instance_id, status, kinds, blocked, count)` groups, as `db::items::stats` returns them.
pub type StatsRows = Vec<(i64, String, i64, i64, i64)>;

struct Entry<T> {
    generation: u64,
    at: Instant,
    value: Arc<T>,
}

impl<T> Entry<T> {
    fn fresh(&self, generation: u64) -> Option<Arc<T>> {
        (self.generation == generation && self.at.elapsed() < MAX_AGE).then(|| self.value.clone())
    }
}

/// One counter per kind of change: an entry is stale once the counter it was stored under moved.
#[derive(Clone, Copy, Default)]
struct Generations {
    stats: u64,
    facets: u64,
    library: u64,
}

/// What the judged items depend on: the aliases, and each instance's languages.
pub type CoverageKey = (CoverageVersion, Vec<(i64, Langs)>);

struct CoverageEntry {
    key: CoverageKey,
    at: Instant,
    value: Arc<Vec<MediaListRow>>,
}

struct Inner {
    events: broadcast::Receiver<Event>,
    generations: Generations,
    stats: Option<Entry<StatsRows>>,
    facets: HashMap<String, Entry<Facets>>,
    library: Option<Entry<LibraryFacets>>,
    storage: Option<Entry<Vec<StorageTitle>>>,
    coverage: Option<CoverageEntry>,
}

pub struct Counts {
    inner: Mutex<Inner>,
}

impl Counts {
    pub fn new(events: broadcast::Receiver<Event>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                events,
                generations: Generations::default(),
                stats: None,
                facets: HashMap::new(),
                library: None,
                storage: None,
                coverage: None,
            }),
        }
    }

    /// The current generations, after taking in every event sent so far.
    fn generations(inner: &mut Inner) -> Generations {
        loop {
            let g = &mut inner.generations;
            match inner.events.try_recv() {
                Ok(Event::ItemsUpdated { .. }) => {
                    g.stats += 1;
                    g.facets += 1;
                }
                Ok(Event::HuntUpdated { .. }) => g.facets += 1,
                Ok(Event::LibraryUpdated { .. }) => g.library += 1,
                Err(TryRecvError::Lagged(_)) => {
                    g.stats += 1;
                    g.facets += 1;
                    g.library += 1;
                }
                Ok(_) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => return *g,
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The stats groups, from the cache or from `compute`.
    pub async fn stats<E, F>(&self, compute: F) -> Result<Arc<StatsRows>, E>
    where
        F: Future<Output = Result<StatsRows, E>>,
    {
        let generation = {
            let mut inner = self.lock();
            let generation = Self::generations(&mut inner).stats;
            if let Some(v) = inner.stats.as_ref().and_then(|e| e.fresh(generation)) {
                return Ok(v);
            }
            generation
        };
        // Stored under the generation it started in: a change while it ran makes it stale at once.
        let value = Arc::new(compute.await?);
        let mut inner = self.lock();
        inner.stats = Some(Entry { generation, at: Instant::now(), value: value.clone() });
        Ok(value)
    }

    /// The facets for the filter `key` (its canonical form), from the cache or from `compute`.
    pub async fn facets<E, F>(&self, key: String, compute: F) -> Result<Arc<Facets>, E>
    where
        F: Future<Output = Result<Facets, E>>,
    {
        let generation = {
            let mut inner = self.lock();
            let generation = Self::generations(&mut inner).facets;
            if let Some(v) = inner.facets.get(&key).and_then(|e| e.fresh(generation)) {
                return Ok(v);
            }
            generation
        };
        let value = Arc::new(compute.await?);
        let mut inner = self.lock();
        // Answers from before a change are of no more use.
        inner.facets.retain(|_, e| e.generation >= generation);
        if inner.facets.len() >= MAX_FACETS {
            inner.facets.clear();
        }
        inner.facets.insert(key, Entry { generation, at: Instant::now(), value: value.clone() });
        Ok(value)
    }

    /// Every Titles item with its alias counts, from the cache or from `compute`, which judges all
    /// the aliases in Rust. `passing`: a source pass is running and the caller can live with the
    /// answer from before its latest writes, as `key` moving does not mean much yet.
    pub async fn judged<E, F>(&self, key: CoverageKey, passing: bool, compute: F) -> Result<Arc<Vec<MediaListRow>>, E>
    where
        F: Future<Output = Result<Vec<MediaListRow>, E>>,
    {
        if let Some(e) = &self.lock().coverage {
            let same = e.key == key && e.at.elapsed() < MAX_AGE;
            if same || (passing && e.key.1 == key.1 && e.at.elapsed() < PASS_GAP) {
                return Ok(e.value.clone());
            }
        }
        // Stored under the key read before it ran: a change while it ran makes it stale at once.
        let value = Arc::new(compute.await?);
        self.lock().coverage = Some(CoverageEntry { key, at: Instant::now(), value: value.clone() });
        Ok(value)
    }

    /// The library browser's facets, from the cache or from `compute`.
    pub async fn library<E, F>(&self, compute: F) -> Result<Arc<LibraryFacets>, E>
    where
        F: Future<Output = Result<LibraryFacets, E>>,
    {
        let generation = {
            let mut inner = self.lock();
            let generation = Self::generations(&mut inner).library;
            if let Some(v) = inner.library.as_ref().and_then(|e| e.fresh(generation)) {
                return Ok(v);
            }
            generation
        };
        let value = Arc::new(compute.await?);
        let mut inner = self.lock();
        inner.library = Some(Entry { generation, at: Instant::now(), value: value.clone() });
        Ok(value)
    }

    /// Every title's files added up, from the cache or from `compute`. Follows the library, and the
    /// items for the target that judges each title.
    pub async fn storage<E, F>(&self, compute: F) -> Result<Arc<Vec<StorageTitle>>, E>
    where
        F: Future<Output = Result<Vec<StorageTitle>, E>>,
    {
        let generation = {
            let mut inner = self.lock();
            let g = Self::generations(&mut inner);
            // Both only grow, so their sum moves whenever either does.
            let generation = g.library + g.stats;
            if let Some(v) = inner.storage.as_ref().and_then(|e| e.fresh(generation)) {
                return Ok(v);
            }
            generation
        };
        let value = Arc::new(compute.await?);
        let mut inner = self.lock();
        inner.storage = Some(Entry { generation, at: Instant::now(), value: value.clone() });
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facets(total: i64) -> Facets {
        Facets {
            status: vec![],
            kind: vec![],
            instance: vec![],
            blocked: 0,
            blocked_reasons: vec![],
            total,
            subs_unclear: 0,
        }
    }

    #[tokio::test]
    async fn counts_are_kept_until_what_they_count_changes() {
        let (tx, rx) = broadcast::channel(16);
        let counts = Counts::new(rx);
        let rows = |n| async move { Ok::<_, ()>(vec![(1, "ok".to_owned(), 0, 0, n)]) };
        assert_eq!(counts.stats(rows(1)).await.unwrap()[0].4, 1);
        assert_eq!(counts.stats(rows(2)).await.unwrap()[0].4, 1, "kept");
        // The run-state heartbeat changes no counts.
        tx.send(Event::InstanceStatus { instance_id: 1 }).unwrap();
        assert_eq!(counts.stats(rows(3)).await.unwrap()[0].4, 1, "kept");
        tx.send(Event::ItemsUpdated { instance_id: 1 }).unwrap();
        assert_eq!(counts.stats(rows(4)).await.unwrap()[0].4, 4, "computed again");
        // A hunt changes no status: only findings and ignores do, and those send item.updated.
        tx.send(Event::HuntUpdated { instance_id: 1, hunt_id: 2 }).unwrap();
        assert_eq!(counts.stats(rows(5)).await.unwrap()[0].4, 4, "kept");

        let f = |n| async move { Ok::<_, ()>(facets(n)) };
        assert_eq!(counts.facets("a".into(), f(1)).await.unwrap().total, 1);
        assert_eq!(counts.facets("b".into(), f(2)).await.unwrap().total, 2, "per filter");
        assert_eq!(counts.facets("a".into(), f(3)).await.unwrap().total, 1, "kept");
        tx.send(Event::ItemsUpdated { instance_id: 1 }).unwrap();
        assert_eq!(counts.facets("a".into(), f(4)).await.unwrap().total, 4);
        tx.send(Event::HuntUpdated { instance_id: 1, hunt_id: 2 }).unwrap();
        assert_eq!(counts.facets("a".into(), f(6)).await.unwrap().total, 6, "a hunt shows in the item facets");
        // A failure is not kept.
        assert!(counts.facets("c".into(), async { Err::<Facets, _>(()) }).await.is_err());
        assert_eq!(counts.facets("c".into(), f(5)).await.unwrap().total, 5);
    }

    #[tokio::test]
    async fn library_facets_follow_library_events_alone() {
        let (tx, rx) = broadcast::channel(16);
        let counts = Counts::new(rx);
        let f = |n| async move {
            Ok::<_, ()>(LibraryFacets {
                total: n,
                movies: 0,
                series: 0,
                monitored: 0,
                missing: 0,
                instances: vec![],
                statuses: vec![],
                genres: vec![],
                profiles: vec![],
            })
        };
        assert_eq!(counts.library(f(1)).await.unwrap().total, 1);
        tx.send(Event::ItemsUpdated { instance_id: 1 }).unwrap();
        tx.send(Event::HuntUpdated { instance_id: 1, hunt_id: 2 }).unwrap();
        assert_eq!(counts.library(f(2)).await.unwrap().total, 1, "kept");
        tx.send(Event::LibraryUpdated { instance_id: 1 }).unwrap();
        assert_eq!(counts.library(f(3)).await.unwrap().total, 3, "computed again");
    }

    #[tokio::test]
    async fn judged_items_are_kept_until_their_fingerprint_moves() {
        let (_tx, rx) = broadcast::channel(16);
        let counts = Counts::new(rx);
        let key = |v: i64, l: Langs| ((v, 0, 0, 0, 0, 0), vec![(1, l)]);
        let row = |id| MediaListRow {
            id,
            instance_id: 1,
            kind: "movie".into(),
            title: String::new(),
            year: None,
            tvdb_id: None,
            tmdb_id: None,
            imdb_id: None,
            alias_count: 0,
            best: None,
        };
        let f = |n| async move { Ok::<_, ()>(vec![row(n)]) };
        let (de, all) = (Langs::NONE, Langs::ALL);
        assert_eq!(counts.judged(key(1, de), false, f(1)).await.unwrap()[0].id, 1);
        assert_eq!(counts.judged(key(1, de), false, f(2)).await.unwrap()[0].id, 1, "kept");
        assert_eq!(counts.judged(key(2, de), false, f(3)).await.unwrap()[0].id, 3, "an alias changed");
        assert_eq!(counts.judged(key(3, de), true, f(4)).await.unwrap()[0].id, 3, "a pass is running: not yet");
        assert_eq!(counts.judged(key(3, all), true, f(5)).await.unwrap()[0].id, 5, "languages count at once");
        assert!(counts.judged(key(9, all), false, async { Err::<Vec<MediaListRow>, _>(()) }).await.is_err());
        assert_eq!(counts.judged(key(9, all), false, f(6)).await.unwrap()[0].id, 6, "a failure is not kept");
    }

    #[tokio::test]
    async fn a_change_while_counting_leaves_the_answer_stale() {
        let (tx, rx) = broadcast::channel(16);
        let counts = Counts::new(rx);
        let value = counts
            .stats(async {
                tx.send(Event::ItemsUpdated { instance_id: 1 }).unwrap();
                Ok::<_, ()>(vec![(1, "ok".to_owned(), 0, 0, 1)])
            })
            .await
            .unwrap();
        assert_eq!(value[0].4, 1, "this answer is given");
        let again = counts.stats(async { Ok::<_, ()>(vec![(1, "ok".to_owned(), 0, 0, 2)]) }).await.unwrap();
        assert_eq!(again[0].4, 2, "but not kept past the change it may have missed");
    }

    #[tokio::test]
    async fn a_receiver_that_fell_behind_counts_as_a_change() {
        let (tx, rx) = broadcast::channel(2);
        let counts = Counts::new(rx);
        counts.stats(async { Ok::<_, ()>(vec![]) }).await.unwrap();
        for _ in 0..5 {
            tx.send(Event::InstanceStatus { instance_id: 1 }).unwrap();
        }
        let v = counts.stats(async { Ok::<_, ()>(vec![(1, "ok".to_owned(), 0, 0, 9)]) }).await.unwrap();
        assert_eq!(v.len(), 1);
    }
}
