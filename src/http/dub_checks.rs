//! Lookups for titles no hunt searches (docs/specs/dub-availability.md §4). Evidence comes from
//! searches, and an unmonitored title is never searched: without this it stays unknown for ever.
//! Spaced evenly over the day per instance, so a restart cannot make a burst of them, and every
//! query goes through the indexers' budgets and caches like any other.

use std::collections::HashMap;
use std::time::Duration;

use super::AppState;
use super::routes::torznab;
use crate::db::dubs::{self as db, Due};
use crate::db::library as lib;
use crate::indexers::params::Query;
use crate::settings::{DubMode, FilterMode, InstanceSettings};

/// How often it looks for work.
const TICK: Duration = Duration::from_secs(60);
/// Left alone after a start: the library and the indexers come first.
const START_DELAY: Duration = Duration::from_secs(300);

const MOVIE_CATS: &str = "2000,2010,2020,2030,2040,2045,2050,2060,2070,2080";
const SERIES_CATS: &str = "5000,5010,5020,5030,5040,5045,5050,5060,5070,5080";

/// Whether the instance looks titles up now. It needs what makes evidence count (spec §8), and it
/// keeps to the hunt's schedule.
fn ready(s: &InstanceSettings, now: i64) -> bool {
    s.dub_mode != DubMode::Off
        && s.dub_checks_per_day > 0
        && s.filter_mode != FilterMode::Off
        && s.titles_enabled
        && s.titles_expand
        && s.hunting_allowed(now)
}

/// The id search for a whole title. Season-less, so that one lookup speaks for every season.
fn query_of(due: &Due) -> Option<Query> {
    let mut pairs: Vec<(String, String)> = vec![("extended".into(), "1".into()), ("limit".into(), "100".into())];
    let mut add = |k: &str, v: String| pairs.push((k.to_owned(), v));
    if due.kind == "series" {
        add("t", "tvsearch".into());
        add("cat", SERIES_CATS.into());
        add("tvdbid", due.tvdb_id?.to_string());
    } else {
        add("t", "movie".into());
        add("cat", MOVIE_CATS.into());
        if let Some(id) = due.tmdb_id {
            add("tmdbid", id.to_string());
        }
        if let Some(id) = due.imdb_id {
            add("imdbid", format!("{id:07}"));
        }
    }
    Query::parse(&pairs).ok()
}

/// Look up the instance's next title, if it has one. Returns whether it did.
pub async fn run_one(st: &AppState, instance_id: i64, s: &InstanceSettings, now: i64) -> Result<bool, sqlx::Error> {
    let rounds = i64::from(s.dub_search_days);
    let Some(due) = db::next_check(&st.db, instance_id, rounds, i64::from(s.dub_retry_after), now).await? else {
        return Ok(false);
    };
    // A title without the id it needs counts as looked up, or it would be picked for ever.
    if let Some(query) = query_of(&due) {
        torznab::look_up(st, instance_id, query).await;
    }
    db::checked(&st.db, due.media_id, rounds, now).await?;
    Ok(true)
}

pub fn start(st: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(START_DELAY).await;
        let mut last: HashMap<i64, i64> = HashMap::new();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let instances = match lib::list_instances(&st.db).await {
                Ok(i) => i,
                Err(e) => {
                    tracing::warn!(error = %e, "reading the instances for dub lookups failed");
                    continue;
                }
            };
            let now = crate::now();
            for inst in instances.iter().filter(|i| i.enabled) {
                let s = InstanceSettings::from_db(&inst.settings_json);
                let gap = 86_400 / i64::from(s.dub_checks_per_day.max(1));
                if !ready(&s, now) || last.get(&inst.id).is_some_and(|at| now - at < gap) {
                    continue;
                }
                last.insert(inst.id, now);
                if let Err(e) = run_one(&st, inst.id, &s, now).await {
                    tracing::warn!(instance = inst.id, error = %e, "a dub lookup failed");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_is_an_id_search_for_the_whole_title() {
        let due = |kind: &str| Due {
            media_id: 1,
            kind: kind.to_owned(),
            tvdb_id: Some(81_189),
            tmdb_id: Some(238),
            imdb_id: Some(68_646),
        };
        let q = query_of(&due("series")).unwrap();
        assert_eq!((q.tvdbid.as_deref(), q.season.as_deref(), q.q.as_deref()), (Some("81189"), None, None));
        let q = query_of(&due("movie")).unwrap();
        assert_eq!((q.tmdbid.as_deref(), q.imdbid.as_deref()), (Some("238"), Some("0068646")));
        assert!(query_of(&Due { tvdb_id: None, ..due("series") }).is_none());
    }

    #[test]
    fn lookups_need_what_makes_their_evidence_count() {
        let on = InstanceSettings { filter_mode: FilterMode::On, titles_enabled: true, ..InstanceSettings::default() };
        assert!(ready(&on, 0));
        assert!(!ready(&InstanceSettings { dub_mode: DubMode::Off, ..on.clone() }, 0));
        assert!(!ready(&InstanceSettings { dub_checks_per_day: 0, ..on.clone() }, 0));
        assert!(!ready(&InstanceSettings { filter_mode: FilterMode::Off, ..on.clone() }, 0));
        assert!(!ready(&InstanceSettings { titles_enabled: false, ..on.clone() }, 0));
        assert!(!ready(&InstanceSettings { hunting_enabled: false, ..on }, 0));
    }
}
