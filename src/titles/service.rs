//! The running title service: the swapped-in index, the per-instance switches, and the renaming
//! and counting the proxy does with them (docs/specs/language-titles.md §6, §7).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use sqlx::SqlitePool;
use tokio::sync::Notify;

use super::index::{Ctx, IdKind, MediaKind, TitleIndex, Verdict, Why};
use super::normalize::Scratch;
use crate::db::library as lib_db;
use crate::db::titles as db;
use crate::indexers::params::{Kind, Mode, Query};
use crate::indexers::xml::Page;
use crate::settings::{InstanceSettings, TitleRewrite};

static CHANGED: Notify = Notify::const_new();

/// The library or a setting changed: rebuild the index soon. Cheap, callable from anywhere.
pub fn changed() {
    CHANGED.notify_one();
}

/// Debounce between a change and the rebuild it causes.
const REBUILD_DELAY: Duration = Duration::from_millis(1500);
const FLUSH_EVERY: Duration = Duration::from_secs(2);
/// Rename log rows kept per instance.
const LOG_KEEP: i64 = 200;
/// Rename log rows buffered between two flushes.
const LOG_PENDING_MAX: usize = 100;

/// What an instance asked for.
#[derive(Debug, Clone, Copy)]
pub struct InstSettings {
    pub kind: MediaKind,
    pub rewrite: TitleRewrite,
    pub expand: bool,
    pub max_extra: usize,
}

/// One immutable snapshot: the index and the switches it was built for.
#[derive(Default)]
pub struct State {
    pub index: TitleIndex,
    pub instances: HashMap<i64, InstSettings>,
    pub generation: u64,
}

#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    expanded: u64,
    extra_queries: u64,
    renamed: u64,
    would_rename: u64,
    ambiguous: u64,
}

struct LogRow {
    instance_id: i64,
    media_id: i64,
    applied: bool,
    original: String,
    renamed: String,
}

#[derive(Default)]
struct Pending {
    counts: HashMap<(i64, i64, i64), Counts>,
    log: Vec<LogRow>,
}

pub struct Titles {
    db: SqlitePool,
    state: RwLock<Arc<State>>,
    pending: Mutex<Pending>,
    generation: AtomicU64,
}

fn in_kind_range(kind: MediaKind, categories: &[u32]) -> bool {
    categories.is_empty()
        || categories.iter().any(|c| match kind {
            MediaKind::Movie => (2000..3000).contains(c),
            MediaKind::Series => (5000..6000).contains(c),
        })
}

impl State {
    /// The library item a search is about: by the ids the *arr sent, else by its text.
    pub fn resolve(&self, instance_id: i64, q: &Query, sc: &mut Scratch) -> Option<u32> {
        let id = |s: &Option<String>| s.as_deref().and_then(|s| s.parse::<u64>().ok());
        let by_id = [(IdKind::Tvdb, id(&q.tvdbid)), (IdKind::Tmdb, id(&q.tmdbid)), (IdKind::Imdb, id(&q.imdbid))]
            .into_iter()
            .find_map(|(k, v)| v.and_then(|v| self.index.by_external_id(instance_id, k, v)));
        by_id.or_else(|| q.q.as_deref().and_then(|t| self.index.resolve_text(instance_id, t, sc)))
    }
}

impl Titles {
    pub fn new(db: SqlitePool) -> Arc<Self> {
        Arc::new(Self {
            db,
            state: RwLock::new(Arc::new(State::default())),
            pending: Mutex::default(),
            generation: AtomicU64::new(0),
        })
    }

    pub fn snapshot(&self) -> Arc<State> {
        self.state.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Build the index from the database and swap it in. Instances without `titles_enabled` are
    /// left out, so a library that did not ask for this costs nothing.
    pub async fn rebuild(&self) -> Result<(), sqlx::Error> {
        let mut instances = HashMap::new();
        for inst in lib_db::list_instances(&self.db).await? {
            let s = InstanceSettings::from_db(&inst.settings_json);
            if !inst.enabled || !s.titles_enabled {
                continue;
            }
            let kind = if inst.kind == "radarr" { MediaKind::Movie } else { MediaKind::Series };
            instances.insert(
                inst.id,
                InstSettings {
                    kind,
                    rewrite: s.titles_rewrite,
                    expand: s.titles_expand,
                    max_extra: s.titles_max_extra_queries as usize,
                },
            );
        }
        let ids: Vec<i64> = instances.keys().copied().collect();
        let inputs = db::load_inputs(&self.db, &ids).await?;
        let index = tokio::task::spawn_blocking(move || {
            let mut idx = TitleIndex::build(inputs);
            idx = idx.finish();
            idx
        })
        .await
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::info!(items = index.len(), keys = index.key_count(), generation, "title index built");
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(State { index, instances, generation });
        Ok(())
    }

    /// Background work: rebuild after changes, write the counters out.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.rebuild().await {
                tracing::warn!(error = %e, "building the title index failed");
            }
            loop {
                tokio::select! {
                    () = CHANGED.notified() => {
                        tokio::time::sleep(REBUILD_DELAY).await;
                        if let Err(e) = me.rebuild().await {
                            tracing::warn!(error = %e, "rebuilding the title index failed");
                        }
                    }
                    () = tokio::time::sleep(FLUSH_EVERY) => me.flush().await,
                }
            }
        });
    }

    fn counts(&self, instance_id: i64, indexer_id: i64, f: impl FnOnce(&mut Counts)) {
        let day = crate::db::indexers::day_of(crate::now());
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        f(p.counts.entry((instance_id, indexer_id, day)).or_default());
    }

    /// An id search was expanded by `extra` text searches.
    pub fn note_expansion(&self, instance_id: i64, indexer_id: i64, extra: usize) {
        self.counts(instance_id, indexer_id, |c| {
            c.expanded += 1;
            c.extra_queries += extra as u64;
        });
    }

    /// Rename the releases of `page` that carry an alias of a library item (spec §6). Returns how
    /// many were renamed (or, in `log` mode, would be).
    pub fn rewrite_page(
        &self,
        state: &State,
        instance_id: i64,
        indexer_id: i64,
        searched: Option<u32>,
        page: &mut Page,
    ) -> usize {
        let Some(inst) = state.instances.get(&instance_id).filter(|i| i.rewrite != TitleRewrite::Off) else {
            return 0;
        };
        let mut sc = Scratch::default();
        let (mut renamed, mut would, mut ambiguous) = (0u64, 0u64, 0u64);
        let mut logged: Vec<LogRow> = Vec::new();
        for r in &mut page.releases {
            if !in_kind_range(inst.kind, &r.categories) {
                continue;
            }
            match state.index.find(instance_id, &r.title, Ctx { searched }, &mut sc) {
                Verdict::Rename { item, orig_end, .. } => {
                    let new = state.index.renamed(&r.title, item, orig_end);
                    let apply = inst.rewrite == TitleRewrite::On;
                    if logged.len() < 20 {
                        logged.push(LogRow {
                            instance_id,
                            media_id: state.index.item(item).media_id,
                            applied: apply,
                            original: r.title.clone(),
                            renamed: new.clone(),
                        });
                    }
                    if apply {
                        let original = std::mem::replace(&mut r.title, new);
                        r.attrs.push(("predatarr_original_title".into(), original));
                        renamed += 1;
                    } else {
                        would += 1;
                    }
                }
                Verdict::Skip { why: Why::Ambiguous, .. } => ambiguous += 1,
                _ => {}
            }
        }
        if renamed + would + ambiguous > 0 {
            self.counts(instance_id, indexer_id, |c| {
                c.renamed += renamed;
                c.would_rename += would;
                c.ambiguous += ambiguous;
            });
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            let room = LOG_PENDING_MAX.saturating_sub(p.log.len());
            p.log.extend(logged.into_iter().take(room));
        }
        (renamed + would) as usize
    }

    /// Whether releases answering `query` may be renamed: a search or the *arr's RSS poll, not caps.
    pub fn applies(query: &Query) -> bool {
        matches!(query.mode, Mode::Movie | Mode::TvSearch | Mode::Search)
    }

    /// Whether `query` may also be searched by other titles: it names something, so not RSS.
    pub fn expands(query: &Query) -> bool {
        Self::applies(query) && query.kind() == Kind::Search
    }

    /// Write the counted numbers and the rename log out.
    pub async fn flush(&self) {
        let (counts, log) = {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            (std::mem::take(&mut p.counts), std::mem::take(&mut p.log))
        };
        for ((instance, indexer, day), c) in counts {
            let res = sqlx::query(
                "INSERT INTO title_stat (instance_id, indexer_id, day, expanded, extra_queries, renamed, would_rename, ambiguous)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (instance_id, indexer_id, day) DO UPDATE SET
                    expanded = expanded + excluded.expanded, extra_queries = extra_queries + excluded.extra_queries,
                    renamed = renamed + excluded.renamed, would_rename = would_rename + excluded.would_rename,
                    ambiguous = ambiguous + excluded.ambiguous",
            )
            .bind(instance)
            .bind(indexer)
            .bind(day)
            .bind(c.expanded as i64)
            .bind(c.extra_queries as i64)
            .bind(c.renamed as i64)
            .bind(c.would_rename as i64)
            .bind(c.ambiguous as i64)
            .execute(&self.db)
            .await;
            if let Err(e) = res {
                tracing::debug!(error = %e, "writing title counters failed");
            }
        }
        let now = crate::now();
        let mut touched: Vec<i64> = Vec::new();
        for r in log {
            let res = sqlx::query(
                "INSERT INTO title_rename_log (instance_id, media_id, at, applied, original, renamed) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(r.instance_id)
            .bind(r.media_id)
            .bind(now)
            .bind(r.applied)
            .bind(r.original.chars().take(300).collect::<String>())
            .bind(r.renamed.chars().take(300).collect::<String>())
            .execute(&self.db)
            .await;
            if res.is_ok() && !touched.contains(&r.instance_id) {
                touched.push(r.instance_id);
            }
        }
        for instance in touched {
            let _ = sqlx::query(
                "DELETE FROM title_rename_log WHERE instance_id = ? AND id NOT IN
                   (SELECT id FROM title_rename_log WHERE instance_id = ? ORDER BY id DESC LIMIT ?)",
            )
            .bind(instance)
            .bind(instance)
            .bind(LOG_KEEP)
            .execute(&self.db)
            .await;
        }
    }
}
