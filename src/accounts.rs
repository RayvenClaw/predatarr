//! The day a paid indexer or Usenet account ends, typed by the user, and the reminders before it
//! (docs/specs/notifications.md §8). Days are day numbers: days since 1970-01-01, UTC.

use std::time::Duration;

use sqlx::SqlitePool;

use crate::date::{self, Date};
use crate::notify::{self, Event, Kind};

/// The first reminder goes out this many days before the date, the second this many.
pub const WARN_DAYS: i64 = 14;
pub const SOON_DAYS: i64 = 3;
/// How often the dates are compared with today.
const EVERY: Duration = Duration::from_secs(3600);
const SECS_PER_DAY: i64 = 86_400;

/// 2000-01-01 and 2199-12-31 as day numbers: what the tables' checks allow.
const FIRST_DAY: i64 = 10_957;
const LAST_DAY: i64 = 84_005;

/// Whose account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    Indexer,
    Usenet,
}

impl Account {
    const ALL: [Account; 2] = [Account::Indexer, Account::Usenet];

    fn table(self) -> &'static str {
        match self {
            Account::Indexer => "indexer",
            Account::Usenet => "usenet_provider",
        }
    }

    /// The code a reminder of `stage` carries.
    fn detail(self, stage: i64) -> &'static str {
        match (self, stage) {
            (Account::Indexer, 1) => "indexer_14",
            (Account::Indexer, 2) => "indexer_3",
            (Account::Indexer, _) => "indexer_ended",
            (Account::Usenet, 1) => "usenet_14",
            (Account::Usenet, 2) => "usenet_3",
            (Account::Usenet, _) => "usenet_ended",
        }
    }
}

/// `YYYY-MM-DD` as a day number. `None` for anything else, a day that does not exist, or one
/// outside 2000–2199.
pub fn parse(text: &str) -> Option<i64> {
    if text.len() != 10 {
        return None;
    }
    let day = date::parse_ymd(text)?.div_euclid(SECS_PER_DAY);
    (FIRST_DAY..=LAST_DAY).contains(&day).then_some(day)
}

/// A day number as `YYYY-MM-DD`.
pub fn format(day: i64) -> Option<String> {
    Date::from_unix_day(day).map(|d| d.to_string())
}

pub fn today() -> i64 {
    crate::now().div_euclid(SECS_PER_DAY)
}

/// How near the end is: 0 more than [`WARN_DAYS`] away, 1 within them, 2 within [`SOON_DAYS`],
/// 3 once the last day has passed. The account still works on the day itself.
pub fn stage(ends_on: i64, today: i64) -> i64 {
    match ends_on - today {
        left if left < 0 => 3,
        left if left <= SOON_DAYS => 2,
        left if left <= WARN_DAYS => 1,
        _ => 0,
    }
}

/// `expiring` or `expired` from [`WARN_DAYS`] before the date on, for the problems list.
pub fn state(ends_on: i64, today: i64) -> Option<&'static str> {
    match stage(ends_on, today) {
        0 => None,
        3 => Some("expired"),
        _ => Some("expiring"),
    }
}

/// Store the date of one account, or remove it. A changed date starts its reminders over.
pub async fn set(
    db: impl sqlx::SqliteExecutor<'_>,
    account: Account,
    id: i64,
    ends_on: Option<i64>,
) -> Result<(), sqlx::Error> {
    let sql = format!(
        "UPDATE {} SET account_told = CASE WHEN account_ends_on IS ?1 THEN account_told ELSE 0 END,
           account_ends_on = ?1 WHERE id = ?2",
        account.table()
    );
    sqlx::query(sqlx::AssertSqlSafe(sql)).bind(ends_on).bind(id).execute(db).await?;
    Ok(())
}

/// The enabled accounts with a date near or past: (whose, name, `expiring` or `expired`).
pub async fn ending(db: &SqlitePool, today: i64) -> Result<Vec<(Account, String, &'static str)>, sqlx::Error> {
    let mut out = Vec::new();
    for account in Account::ALL {
        let sql = format!(
            "SELECT name, account_ends_on FROM {} WHERE enabled = 1 AND account_ends_on IS NOT NULL ORDER BY id",
            account.table()
        );
        let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(db).await?;
        out.extend(rows.into_iter().filter_map(|(name, ends)| Some((account, name, state(ends, today)?))));
    }
    Ok(out)
}

/// The reminders due today: each enabled account whose date is nearer than what it was last told
/// about is marked as told, and its event returned. A date that moved away again (never by itself:
/// `set` starts over) tells nothing.
pub async fn due(db: &SqlitePool, today: i64) -> Result<Vec<Event>, sqlx::Error> {
    let mut events = Vec::new();
    for account in Account::ALL {
        let sql = format!(
            "SELECT id, account_ends_on, account_told FROM {} WHERE enabled = 1 AND account_ends_on IS NOT NULL
             ORDER BY id",
            account.table()
        );
        let rows: Vec<(i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(db).await?;
        for (id, ends_on, told) in rows {
            let now = stage(ends_on, today);
            if now <= told {
                continue;
            }
            // Only the row as it was read: a date changed meanwhile has started over by itself.
            let sql = format!(
                "UPDATE {} SET account_told = ?1 WHERE id = ?2 AND account_ends_on = ?3 AND account_told = ?4",
                account.table()
            );
            let marked = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(now)
                .bind(id)
                .bind(ends_on)
                .bind(told)
                .execute(db)
                .await?
                .rows_affected();
            if marked > 0 {
                events.push(Event::new(Kind::AccountExpiring).detail(account.detail(now)));
            }
        }
    }
    Ok(events)
}

/// Compare the dates with today at start and every hour after, and tell the channels.
pub fn start(db: SqlitePool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            match due(&db, today()).await {
                Ok(events) => {
                    for e in events {
                        tracing::warn!(account = e.detail, "a paid account nears its end date");
                        notify::raise(e);
                    }
                }
                Err(e) => tracing::warn!(error = %e, "checking the account end dates failed"),
            }
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_a_real_day_between_2000_and_2199() {
        assert_eq!(parse("2000-01-01"), Some(FIRST_DAY));
        assert_eq!(parse("2199-12-31"), Some(LAST_DAY));
        assert_eq!(parse("2027-03-01").and_then(format).as_deref(), Some("2027-03-01"));
        for bad in
            ["", "1999-12-31", "2200-01-01", "2027-02-30", "2027-2-3", "+027-02-03", "2027-02-03T00:00", "tomorrow"]
        {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_stages_follow_the_days_left() {
        let end = 20_000;
        assert_eq!([stage(end, end - 15), stage(end, end - 14), stage(end, end - 4)], [0, 1, 1]);
        assert_eq!([stage(end, end - 3), stage(end, end), stage(end, end + 1)], [2, 2, 3]);
        assert_eq!(state(end, end - 15), None);
        assert_eq!(state(end, end), Some("expiring"), "the last day still works");
        assert_eq!(state(end, end + 1), Some("expired"));
    }

    async fn pool() -> SqlitePool {
        let db = crate::db::open_memory().await.unwrap();
        for sql in [
            "INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, created_at, updated_at)
             VALUES (1, 'geek', 'usenet', 'https://a', x'00', 0, 0), (2, 'off', 'usenet', 'https://b', x'00', 0, 0)",
            "UPDATE indexer SET enabled = 0 WHERE id = 2",
            "INSERT INTO usenet_provider (id, name, host, port, username, password_enc, max_connections, created_at, updated_at)
             VALUES (1, 'news', 'news.example', 563, 'u', x'00', 10, 0, 0)",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        db
    }

    fn details(events: &[Event]) -> Vec<&'static str> {
        events.iter().map(|e| e.detail).collect()
    }

    #[tokio::test]
    async fn each_stage_is_told_once_and_a_new_date_starts_over() {
        let db = pool().await;
        let end = 20_000;
        set(&db, Account::Indexer, 1, Some(end)).await.unwrap();
        set(&db, Account::Indexer, 2, Some(end)).await.unwrap();
        set(&db, Account::Usenet, 1, Some(end + 30)).await.unwrap();
        assert!(due(&db, end - 15).await.unwrap().is_empty());
        assert_eq!(details(&due(&db, end - 14).await.unwrap()), ["indexer_14"], "a disabled indexer is left out");
        assert!(due(&db, end - 13).await.unwrap().is_empty(), "told once, also after a restart");
        assert_eq!(details(&due(&db, end - 2).await.unwrap()), ["indexer_3"]);
        assert_eq!(details(&due(&db, end + 1).await.unwrap()), ["indexer_ended"]);
        assert!(due(&db, end + 9).await.unwrap().is_empty());
        assert_eq!(
            ending(&db, end + 20).await.unwrap(),
            [(Account::Indexer, "geek".to_owned(), "expired"), (Account::Usenet, "news".to_owned(), "expiring")]
        );

        // Saved again as it was, nothing starts over; renewed, the next date is told about afresh.
        set(&db, Account::Indexer, 1, Some(end)).await.unwrap();
        assert!(due(&db, end + 9).await.unwrap().is_empty());
        set(&db, Account::Indexer, 1, Some(end + 365)).await.unwrap();
        assert!(due(&db, end + 9).await.unwrap().is_empty());
        // A date typed when it is already near sends the one message that fits.
        assert_eq!(details(&due(&db, end + 364).await.unwrap()), ["indexer_3", "usenet_ended"]);
        set(&db, Account::Usenet, 1, None).await.unwrap();
        assert_eq!(ending(&db, end + 364).await.unwrap().len(), 1);
    }
}
