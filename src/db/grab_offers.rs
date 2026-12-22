//! Which other indexers offered a release the *arr downloaded (indexer-proxy spec §8.3.1).

use std::collections::{BTreeSet, HashMap};

use sqlx::{SqliteConnection, SqlitePool};

use crate::indexers::elsewhere::words;

/// How long a download waits for the answer that named it to be written, before who else had it
/// is settled as unknown.
pub const SETTLE_AFTER: i64 = 600;
/// Downloads looked up per pass.
const SETTLE_BATCH: i64 = 200;
/// Up to this many different names, SQLite leaves out most releases by itself ([`name_pattern`]).
const NAMES_IN_SQL: usize = 4;
/// Rows a report reads at most, newest first.
const REPORT_ROWS: i64 = 100_000;

/// A download through `/dl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferAdd {
    pub at: i64,
    pub instance_id: i64,
    pub indexer_id: i64,
    /// The release as the indexer named it.
    pub title: String,
    /// The name the *arr got, when predatarr renamed it.
    pub sent_title: Option<String>,
    /// Who else had it, when that is known at once (a grab served elsewhere, §5.9).
    pub others: Option<Vec<i64>>,
}

fn ids_json(ids: &[i64]) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned())
}

/// A `LIKE` pattern every title with the words `words` matches, and few others: the ASCII words in
/// their order. `LIKE` knows upper and lower case only of ASCII, so other words are left to
/// [`words`], which decides. Words hold letters and digits only, so nothing needs escaping.
fn name_pattern(words: &str) -> String {
    let mut out = String::from("%");
    for w in words.split(' ').filter(|w| !w.is_empty() && w.is_ascii()) {
        out.push_str(w);
        out.push('%');
    }
    out
}

/// Record a download. One for an instance or indexer deleted since is dropped.
pub async fn insert(conn: &mut SqliteConnection, r: &OfferAdd) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO grab_offer (at, instance_id, indexer_id, title, sent_title, seen, others)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
         WHERE EXISTS (SELECT 1 FROM indexer WHERE id = ?3) AND EXISTS (SELECT 1 FROM instance WHERE id = ?2)",
    )
    .bind(r.at)
    .bind(r.instance_id)
    .bind(r.indexer_id)
    .bind(&r.title)
    .bind(&r.sent_title)
    .bind(r.others.as_ref().map(|_| 1_i64))
    .bind(ids_json(r.others.as_deref().unwrap_or_default()))
    .execute(conn)
    .await?;
    Ok(())
}

/// How far [`settle`] has looked: a download no answer named is compared again only with the answers
/// written since, not with every kept one each minute until it is given up.
#[derive(Debug, Default)]
pub struct Looked {
    /// The newest download compared with every kept answer.
    offer: i64,
    /// The newest answer (`arr_request.id`) those downloads were compared with.
    request: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct Open {
    id: i64,
    at: i64,
    instance_id: i64,
    indexer_id: i64,
    title: String,
}

/// Who else offered each of `open` in the answers after `after`, by download id; one that no such
/// answer names is left out.
async fn offered(db: &SqlitePool, open: &[Open], after: i64) -> Result<HashMap<i64, BTreeSet<i64>>, sqlx::Error> {
    use futures_util::TryStreamExt;
    let mut found: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    if open.is_empty() {
        return Ok(found);
    }
    // One pass over the kept releases the *arr was sent, for the whole batch. Compared by their
    // words, which SQL cannot do; it only leaves out what cannot be one of them, because handing
    // over every kept name took over a second for one download. A pass runs only while downloads wait.
    let mut wanted: HashMap<(i64, String), Vec<&Open>> = HashMap::new();
    for o in open {
        wanted.entry((o.instance_id, words(&o.title))).or_default().push(o);
    }
    let instances: BTreeSet<i64> = open.iter().map(|o| o.instance_id).collect();
    let patterns: BTreeSet<String> = wanted.keys().map(|(_, name)| name_pattern(name)).collect();
    let mut sql = String::from(
        "SELECT a.instance_id, r.indexer_id, r.title
         FROM arr_request_release r JOIN arr_request a ON a.id = r.request_id
         WHERE r.decision = 'sent' AND r.request_id > ? AND a.instance_id IN (SELECT value FROM json_each(?))",
    );
    let in_sql = patterns.len() <= NAMES_IN_SQL;
    if in_sql {
        let any = vec!["r.title LIKE ?"; patterns.len()].join(" OR ");
        sql.push_str(&format!(" AND ({any})"));
    }
    // Only placeholders are put together here; every value is bound.
    let mut query = sqlx::query_as::<_, (i64, i64, String)>(sqlx::AssertSqlSafe(sql))
        .bind(after)
        .bind(ids_json(&instances.into_iter().collect::<Vec<_>>()));
    if in_sql {
        for p in patterns {
            query = query.bind(p);
        }
    }
    let mut rows = query.fetch(db);
    while let Some((instance, indexer, title)) = rows.try_next().await? {
        let Some(hits) = wanted.get(&(instance, words(&title))) else { continue };
        for o in hits {
            let others = found.entry(o.id).or_default();
            if indexer != o.indexer_id {
                others.insert(indexer);
            }
        }
    }
    Ok(found)
}

/// Look up who else offered the downloads not yet looked up, in the kept request details (§8.6).
/// Returns how many are still waiting for their answer to be written.
pub async fn settle(db: &SqlitePool, now: i64, looked: &mut Looked) -> Result<u64, sqlx::Error> {
    let mut open: Vec<Open> = sqlx::query_as(
        "SELECT id, at, instance_id, indexer_id, title FROM grab_offer WHERE seen IS NULL ORDER BY id LIMIT ?",
    )
    .bind(SETTLE_BATCH)
    .fetch_all(db)
    .await?;
    let Some(last) = open.last().map(|o| o.id) else { return Ok(0) };
    // Read before the answers: one written meanwhile is read again by the next pass, never missed.
    let newest: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM arr_request").fetch_one(db).await?;
    // The log was emptied, and SQLite gives its ids out again from the start.
    if newest < looked.request {
        *looked = Looked::default();
    }
    let fresh = open.split_off(open.partition_point(|o| o.id <= looked.offer));
    let mut found = offered(db, &open, looked.request).await?;
    found.extend(offered(db, &fresh, 0).await?);
    let mut settled: Vec<(i64, bool, Vec<i64>)> = Vec::new();
    let mut waiting = 0;
    for o in open.iter().chain(&fresh) {
        match found.remove(&o.id) {
            Some(others) => settled.push((o.id, true, others.into_iter().collect())),
            None if now - o.at >= SETTLE_AFTER => settled.push((o.id, false, Vec::new())),
            None => waiting += 1,
        }
    }
    if !settled.is_empty() {
        let mut tx = super::begin_write(db).await?;
        for (id, seen, others) in &settled {
            sqlx::query("UPDATE grab_offer SET seen = ?, others = ? WHERE id = ? AND seen IS NULL")
                .bind(seen)
                .bind(ids_json(others))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
    }
    *looked = Looked { offer: last, request: newest };
    Ok(waiting)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct OfferRow {
    pub at: i64,
    pub instance_id: i64,
    pub indexer_id: i64,
    pub title: String,
    pub sent_title: Option<String>,
    pub seen: Option<bool>,
    pub others: String,
}

/// The downloads of `[from, to)`, of one instance or all.
pub async fn between(db: &SqlitePool, from: i64, to: i64, instance: Option<i64>) -> Result<Vec<OfferRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT at, instance_id, indexer_id, title, sent_title, seen, others FROM grab_offer
         WHERE at >= ?1 AND at < ?2 AND (?3 IS NULL OR instance_id = ?3) ORDER BY at DESC, id DESC LIMIT ?4",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(REPORT_ROWS)
    .fetch_all(db)
    .await
}

/// The hunts' grabs that name their release, from `from` to `to`: (instance, when, release, fixed).
pub async fn hunt_grabs(
    db: &SqlitePool,
    from: i64,
    to: i64,
    instance: Option<i64>,
) -> Result<Vec<(i64, i64, String, bool)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT instance_id, grabbed_at, release, COALESCE(result = 'fixed', 0) FROM grab
         WHERE release IS NOT NULL AND grabbed_at >= ?1 AND grabbed_at < ?2 AND (?3 IS NULL OR instance_id = ?3)
         ORDER BY grabbed_at DESC LIMIT ?4",
    )
    .bind(from)
    .bind(to)
    .bind(instance)
    .bind(REPORT_ROWS)
    .fetch_all(db)
    .await
}

/// When the first download on record was made.
pub async fn recorded_since(db: &SqlitePool, instance: Option<i64>) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT MIN(at) FROM grab_offer WHERE (?1 IS NULL OR instance_id = ?1)")
        .bind(instance)
        .fetch_one(db)
        .await
}

/// Delete the downloads from before `before`.
pub async fn trim(db: &SqlitePool, before: i64) -> Result<u64, sqlx::Error> {
    super::delete_batched(
        db,
        "DELETE FROM grab_offer WHERE id IN (SELECT id FROM grab_offer WHERE at < ? LIMIT ?)",
        |q| q.bind(before),
    )
    .await
}

/// How far back [`attribute`] looks each minute; the first pass after a start looks at everything.
pub const ATTRIBUTE_SECS: i64 = 86_400;

/// Name the real indexer on the hunts' grabs since `since`. The *arr sees one shared predatarr
/// entry per protocol, so its history names that entry for every grab; the download predatarr
/// served for it names the indexer. A grab without such a download keeps the entry's name.
/// Returns how many grabs were named.
pub async fn attribute(db: &SqlitePool, since: i64) -> Result<u64, sqlx::Error> {
    use crate::indexers::overlap::SAME_DOWNLOAD_SECS;
    let open: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "SELECT id, instance_id, grabbed_at, release FROM grab
         WHERE grabbed_at >= ? AND release IS NOT NULL AND indexer LIKE '%' || ? ORDER BY id DESC LIMIT ?",
    )
    .bind(since)
    .bind(crate::indexers::sync::SUFFIX)
    .bind(REPORT_ROWS)
    .fetch_all(db)
    .await?;
    if open.is_empty() {
        return Ok(0);
    }
    let from = open.iter().map(|g| g.2).min().unwrap_or(since) - SAME_DOWNLOAD_SECS;
    let served: Vec<(i64, i64, String, Option<String>, String)> = sqlx::query_as(
        "SELECT o.instance_id, o.at, o.title, o.sent_title, i.name
         FROM grab_offer o JOIN indexer i ON i.id = o.indexer_id WHERE o.at >= ?",
    )
    .bind(from)
    .fetch_all(db)
    .await?;
    let mut by_name: HashMap<(i64, String), Vec<(i64, &str)>> = HashMap::new();
    for (instance, at, title, sent, indexer) in &served {
        for name in [Some(title), sent.as_ref()].into_iter().flatten() {
            by_name.entry((*instance, words(name))).or_default().push((*at, indexer));
        }
    }
    let named: Vec<(i64, &str)> = open
        .iter()
        .filter_map(|(id, instance, at, release)| {
            let near = by_name.get(&(*instance, words(release)))?;
            let (_, indexer) = near
                .iter()
                .filter(|(served, _)| (served - at).abs() <= SAME_DOWNLOAD_SECS)
                .min_by_key(|(served, _)| (served - at).abs())?;
            Some((*id, *indexer))
        })
        .collect();
    if named.is_empty() {
        return Ok(0);
    }
    let mut tx = super::begin_write(db).await?;
    for (id, indexer) in &named {
        sqlx::query("UPDATE grab SET indexer = ? WHERE id = ?").bind(indexer).bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(named.len() as u64)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    async fn seed(db: &SqlitePool) {
        sqlx::query("INSERT INTO instance (id, kind, name, base_url, api_key_enc, settings_json, created_at, updated_at) VALUES (1, 'radarr', 'r', 'http://r', x'', '{}', 0, 0)")
            .execute(db)
            .await
            .unwrap();
        for id in 1..=3 {
            sqlx::query(
                "INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, created_at, updated_at) VALUES (?, 'ix' || ?, 'usenet', 'http://i', x'00', 0, 0)",
            )
            .bind(id)
            .bind(id)
            .execute(db)
            .await
            .unwrap();
        }
    }

    async fn answer(db: &SqlitePool, id: i64, releases: &[(i64, &str, &str)]) {
        sqlx::query(
            "INSERT INTO arr_request (id, at, instance_id, entry, kind, query, ms) VALUES (?, 100, 1, 'usenet', 'search', 'q', 1)",
        )
        .bind(id)
        .execute(db)
        .await
        .unwrap();
        for (pos, (indexer, title, decision)) in releases.iter().enumerate() {
            sqlx::query(
                "INSERT INTO arr_request_release (request_id, pos, indexer_id, title, size, decision)
                 VALUES (?, ?, ?, ?, 1, ?)",
            )
            .bind(id)
            .bind(pos as i64)
            .bind(indexer)
            .bind(title)
            .bind(decision)
            .execute(db)
            .await
            .unwrap();
        }
    }

    async fn add(db: &SqlitePool, at: i64, indexer: i64, title: &str) {
        let mut conn = db.acquire().await.unwrap();
        let r =
            OfferAdd { at, instance_id: 1, indexer_id: indexer, title: title.into(), sent_title: None, others: None };
        insert(&mut conn, &r).await.unwrap();
    }

    async fn rows(db: &SqlitePool) -> Vec<(String, Option<bool>, String)> {
        sqlx::query_as("SELECT title, seen, others FROM grab_offer ORDER BY id").fetch_all(db).await.unwrap()
    }

    #[tokio::test]
    async fn a_download_learns_who_else_offered_the_same_name() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        answer(
            &db,
            1,
            &[
                (1, "Some.Movie.2020.1080p.WEB-GRP", "sent"),
                (2, "Some Movie 2020 1080p WEB GRP", "sent"),
                // Not offered to the *arr, and another release: neither counts.
                (3, "Some.Movie.2020.1080p.WEB-GRP", "filtered"),
                (3, "Some.Movie.2020.720p.WEB-GRP", "sent"),
                (1, "Only.Here.2021.1080p.WEB-GRP", "sent"),
            ],
        )
        .await;
        // Each indexer as an entry of its own in the *arr: the other one's answer is another request.
        answer(&db, 2, &[(3, "Apart.2022.1080p.WEB-GRP", "sent")]).await;
        add(&db, 200, 1, "Apart 2022 1080p WEB GRP").await;
        add(&db, 200, 1, "Some.Movie.2020.1080p.WEB-GRP").await;
        add(&db, 200, 1, "Only.Here.2021.1080p.WEB-GRP").await;
        assert_eq!(settle(&db, 210, &mut Looked::default()).await.unwrap(), 0);
        assert_eq!(
            rows(&db).await,
            [
                ("Apart 2022 1080p WEB GRP".to_owned(), Some(true), "[3]".to_owned()),
                ("Some.Movie.2020.1080p.WEB-GRP".to_owned(), Some(true), "[2]".to_owned()),
                ("Only.Here.2021.1080p.WEB-GRP".to_owned(), Some(true), "[]".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn names_are_found_however_they_are_written_and_however_many_wait() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        let names = [
            ("Größe.2020.GERMAN-GRP", "GRÖSSE 2020 german grp", false),
            ("Größe.2021.GERMAN-GRP", "[GRÖßE]_2021_german_grp", true),
            ("ÄÖÜ", "äöü", true),
            ("100%.Real_2022-GRP", "100 real 2022 GRP", true),
            ("Real.2022.100-GRP", "100 real 2022 GRP", false),
        ];
        let kept: Vec<(i64, &str, &str)> = names.iter().map(|n| (2, n.1, "sent")).collect();
        answer(&db, 1, &kept).await;
        for extra in [0, NAMES_IN_SQL] {
            sqlx::query("DELETE FROM grab_offer").execute(&db).await.unwrap();
            for n in &names {
                add(&db, 200, 1, n.0).await;
            }
            for i in 0..extra {
                add(&db, 200, 1, &format!("Another.{i}.2020-GRP")).await;
            }
            settle(&db, 200 + SETTLE_AFTER, &mut Looked::default()).await.unwrap();
            let got: Vec<bool> = rows(&db).await.into_iter().take(names.len()).map(|r| r.1 == Some(true)).collect();
            assert_eq!(got, names.map(|n| n.2), "{extra} more names");
        }
    }

    #[tokio::test]
    async fn a_download_no_kept_answer_names_waits_and_then_is_unknown() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        // Another release, and the same one held back from the *arr: no answer offered it.
        answer(&db, 1, &[(2, "Gone.2020.720p.WEB-GRP", "sent"), (2, "Gone.2020.1080p.WEB-GRP", "min_seeders")]).await;
        add(&db, 200, 1, "Gone.2020.1080p.WEB-GRP").await;
        assert_eq!(
            settle(&db, 200 + SETTLE_AFTER - 1, &mut Looked::default()).await.unwrap(),
            1,
            "its answer may still be written"
        );
        assert_eq!(rows(&db).await[0].1, None);
        assert_eq!(settle(&db, 200 + SETTLE_AFTER, &mut Looked::default()).await.unwrap(), 0);
        assert_eq!(rows(&db).await[0], ("Gone.2020.1080p.WEB-GRP".to_owned(), Some(false), "[]".to_owned()));
    }

    #[tokio::test]
    async fn a_waiting_download_is_compared_only_with_answers_written_since() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        let mut looked = Looked::default();
        answer(&db, 5, &[(2, "Other.2020.1080p.WEB-GRP", "sent")]).await;
        add(&db, 200, 1, "Late.2020.1080p.WEB-GRP").await;
        assert_eq!(settle(&db, 210, &mut looked).await.unwrap(), 1);
        // Put under an answer already read, which never happens: proof that it is not read again.
        sqlx::query("UPDATE arr_request_release SET title = 'Late.2020.1080p.WEB-GRP'").execute(&db).await.unwrap();
        assert_eq!(settle(&db, 270, &mut looked).await.unwrap(), 1);
        // A download new to this pass is still compared with every kept answer beside it.
        add(&db, 280, 1, "Late 2020 1080p WEB GRP").await;
        assert_eq!(settle(&db, 290, &mut looked).await.unwrap(), 1);
        answer(&db, 6, &[(3, "Late.2020.1080p.WEB-GRP", "sent")]).await;
        assert_eq!(settle(&db, 330, &mut looked).await.unwrap(), 0);
        let got: Vec<_> = rows(&db).await.into_iter().map(|r| (r.1, r.2)).collect();
        assert_eq!(got, [(Some(true), "[3]".to_owned()), (Some(true), "[2]".to_owned())]);
        // The log emptied: its ids start over, and what they hold is read.
        add(&db, 400, 1, "Again.2020.1080p.WEB-GRP").await;
        assert_eq!(settle(&db, 410, &mut looked).await.unwrap(), 1);
        sqlx::query("DELETE FROM arr_request").execute(&db).await.unwrap();
        answer(&db, 1, &[(2, "Again.2020.1080p.WEB-GRP", "sent")]).await;
        assert_eq!(settle(&db, 420, &mut looked).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_download_served_elsewhere_is_settled_at_once_and_old_rows_are_trimmed() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        let mut conn = db.acquire().await.unwrap();
        let r = OfferAdd {
            at: 50,
            instance_id: 1,
            indexer_id: 2,
            title: "A.2020.1080p.WEB-GRP".into(),
            sent_title: Some("B.2020.1080p.WEB-GRP".into()),
            others: Some(vec![1]),
        };
        insert(&mut conn, &r).await.unwrap();
        // A deleted indexer's download is dropped, not an error.
        insert(&mut conn, &OfferAdd { indexer_id: 9, ..r.clone() }).await.unwrap();
        drop(conn);
        assert_eq!(rows(&db).await, [("A.2020.1080p.WEB-GRP".to_owned(), Some(true), "[1]".to_owned())]);
        assert_eq!(recorded_since(&db, None).await.unwrap(), Some(50));
        assert_eq!(recorded_since(&db, Some(7)).await.unwrap(), None);
        assert_eq!(trim(&db, 50).await.unwrap(), 0);
        assert_eq!(trim(&db, 51).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn a_grab_through_the_shared_entry_is_named_after_the_indexer_that_served_it() {
        let db = crate::db::open_memory().await.unwrap();
        seed(&db).await;
        for (id, at, release, indexer) in [
            (1, 1000, Some("A Film 2020 1080p WEB GRP"), "Usenet indexers (predatarr)"),
            (2, 1000, Some("B.Film.2020.1080p.WEB-GRP"), "Usenet indexers (predatarr)"),
            (3, 9000, Some("A.Film.2020.1080p.WEB-GRP"), "Usenet indexers (predatarr)"),
            (4, 1000, Some("A.Film.2020.1080p.WEB-GRP"), "Prowlarr entry"),
            (5, 1000, None, "Usenet indexers (predatarr)"),
        ] {
            sqlx::query(
                "INSERT INTO item (id, instance_id, kind, arr_id, title, sort_title, monitored, available, synced_at)
                 VALUES (?1, 1, 'movie', ?1, 't', 't', 1, 1, 1)",
            )
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO grab (id, instance_id, item_id, indexer, grabbed_at, release) VALUES (?1, 1, ?1, ?2, ?3, ?4)")
                .bind(id)
                .bind(indexer)
                .bind(at)
                .bind(release)
                .execute(&db)
                .await
                .unwrap();
        }
        let mut conn = db.acquire().await.unwrap();
        for (at, indexer_id, title, sent) in [
            (500, 1, "A.Film.2020.1080p.WEB-GRP", None),
            (990, 2, "Ein.Film.2020.1080p.WEB-GRP", Some("A.Film.2020.1080p.WEB-GRP".to_owned())),
        ] {
            let offer =
                OfferAdd { at, instance_id: 1, indexer_id, title: title.into(), sent_title: sent, others: None };
            insert(&mut conn, &offer).await.unwrap();
        }
        drop(conn);
        assert_eq!(attribute(&db, 0).await.unwrap(), 1);
        let names: Vec<String> =
            sqlx::query_scalar("SELECT indexer FROM grab ORDER BY id").fetch_all(&db).await.unwrap();
        let shared = "Usenet indexers (predatarr)";
        // The nearest download by the name the *arr got; no download, one too long ago, another
        // entry and a grab without a name stay as they are.
        assert_eq!(names, ["ix2", shared, shared, "Prowlarr entry", shared]);
        assert_eq!(attribute(&db, 0).await.unwrap(), 0, "nothing left to name");
    }
}
