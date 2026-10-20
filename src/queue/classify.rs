//! Sorting queue entries into healthy, failed, stalled and waiting for import.
//! Pure: the engine feeds in what it saw last time and what the *arr says now.

use std::collections::HashMap;

use crate::arr::models::QueueRecord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Healthy,
    /// The download client reports the download as failed.
    Failed,
    /// Downloading, but no byte arrived for the configured time.
    Stalled,
    /// Finished, and the *arr has not imported it.
    ImportWait,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Failed => "failed",
            Self::Stalled => "stalled",
            Self::ImportWait => "import_wait",
        }
    }
}

/// Why the *arr itself holds a finished download back, read from the
/// `statusMessages` it shows as "Unable to Import Automatically" or "Waiting
/// to Import".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrBlock {
    /// The existing file is as good or better by the *arr's own rules
    /// (quality, revision, custom format score, cutoff).
    NotUpgrade,
    /// Matched to the series or movie by id only: the *arr wants a manual import.
    MatchedById,
    /// Anything else (unknown episode, sample, no space…).
    Other,
}

impl ArrBlock {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotUpgrade => "not_upgrade",
            Self::MatchedById => "matched_by_id",
            Self::Other => "other",
        }
    }

    fn of_line(line: &str) -> Self {
        let l = line.to_lowercase();
        let not_upgrade = ["meets cutoff", "equal or higher preference", "equal or higher custom format score"];
        if (l.starts_with("not a") && l.contains("upgrade")) || not_upgrade.iter().any(|p| l.contains(p)) {
            Self::NotUpgrade
        } else if l.contains("matched to series by id") || l.contains("matched to movie by id") {
            Self::MatchedById
        } else {
            Self::Other
        }
    }
}

/// The *arr's message lines for the entries (not the file titles they are filed under).
pub fn arr_messages(records: &[QueueRecord]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for line in records.iter().flat_map(|r| &r.status_messages).flat_map(|m| &m.messages) {
        let line = line.trim();
        if !line.is_empty() && !out.iter().any(|o| o == line) {
            out.push(line.to_owned());
        }
    }
    out
}

/// What blocks the download, by the *arr's own account: "not an upgrade" only
/// if every line says so; `None` without any message.
pub fn arr_block(records: &[QueueRecord]) -> Option<ArrBlock> {
    let blocks: Vec<ArrBlock> = arr_messages(records).iter().map(|l| ArrBlock::of_line(l)).collect();
    if blocks.is_empty() {
        None
    } else if blocks.iter().all(|b| *b == ArrBlock::NotUpgrade) {
        Some(ArrBlock::NotUpgrade)
    } else if blocks.contains(&ArrBlock::MatchedById) {
        Some(ArrBlock::MatchedById)
    } else {
        Some(ArrBlock::Other)
    }
}

/// What predatarr remembers about one queue entry between scans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub first_seen_at: i64,
    pub last_progress_at: i64,
    pub sizeleft: Option<i64>,
    pub blocked_since: Option<i64>,
}

/// Finished, not imported, and the *arr is not (or no longer) trying.
pub fn waits_for_import(rec: &QueueRecord) -> bool {
    rec.status == "completed" && matches!(rec.state(), "importPending" | "importBlocked" | "importFailed")
}

/// Update the memory of `rec` with what the *arr reports now.
pub fn next_seen(prev: Option<&Seen>, rec: &QueueRecord, now: i64) -> Seen {
    let left = rec.bytes_left();
    let (first_seen_at, last_progress_at, prev_left, prev_blocked) = match prev {
        Some(p) => (p.first_seen_at, p.last_progress_at, p.sizeleft, p.blocked_since),
        None => (now, now, None, None),
    };
    let progressed = match (prev_left, left) {
        (Some(before), Some(after)) => after < before,
        // No size to compare: a change of the reported figure is as good as progress.
        (before, after) => before != after,
    };
    Seen {
        first_seen_at,
        last_progress_at: if progressed { now } else { last_progress_at },
        sizeleft: left,
        blocked_since: waits_for_import(rec).then(|| prev_blocked.unwrap_or(now)),
    }
}

pub fn class_of(rec: &QueueRecord, seen: &Seen, now: i64, stalled_after: i64) -> Class {
    if rec.state() == "failed" || rec.status == "failed" {
        Class::Failed
    } else if waits_for_import(rec) {
        Class::ImportWait
    } else if matches!(rec.status.as_str(), "downloading" | "warning")
        && matches!(rec.state(), "" | "downloading")
        && now - seen.last_progress_at >= stalled_after
    {
        Class::Stalled
    } else {
        Class::Healthy
    }
}

/// One download: the queue entries that share it.
#[derive(Debug, Clone)]
pub struct Group {
    pub key: String,
    pub records: Vec<QueueRecord>,
    pub class: Class,
    /// Latest `blocked_since` of the entries (all of them must have waited).
    pub blocked_since: Option<i64>,
    /// What the *arr says holds a finished download back.
    pub arr_block: Option<ArrBlock>,
}

impl Group {
    pub fn title(&self) -> String {
        let t = self.records.iter().find_map(|r| r.title.clone().filter(|t| !t.is_empty()));
        t.unwrap_or_else(|| format!("queue entry {}", self.records[0].id)).chars().take(300).collect()
    }

    pub fn queue_ids(&self) -> Vec<i64> {
        self.records.iter().map(|r| r.id).collect()
    }

    pub fn download_id(&self) -> Option<&str> {
        self.records.iter().find_map(|r| r.download_id.as_deref().filter(|d| !d.is_empty()))
    }
}

/// Group entries by download. A group is failed if any entry failed; stalled
/// or waiting only if all of them are; else healthy.
pub fn group(records: Vec<QueueRecord>, seen: &HashMap<i64, Seen>, now: i64, stalled_after: i64) -> Vec<Group> {
    let mut order: Vec<String> = vec![];
    let mut by_key: HashMap<String, Vec<(QueueRecord, Class, Option<i64>)>> = HashMap::new();
    for rec in records {
        let Some(s) = seen.get(&rec.id) else { continue };
        let class = class_of(&rec, s, now, stalled_after);
        let key = rec.group_key();
        if !by_key.contains_key(&key) {
            order.push(key.clone());
        }
        by_key.entry(key).or_default().push((rec, class, s.blocked_since));
    }
    order
        .into_iter()
        .filter_map(|key| {
            let members = by_key.remove(&key)?;
            let classes: Vec<Class> = members.iter().map(|m| m.1).collect();
            let class = if classes.contains(&Class::Failed) {
                Class::Failed
            } else if classes.iter().all(|c| *c == classes[0]) {
                classes[0]
            } else {
                Class::Healthy
            };
            let blocked_since =
                members.iter().map(|m| m.2).collect::<Option<Vec<_>>>().and_then(|v| v.into_iter().max());
            let records: Vec<QueueRecord> = members.into_iter().map(|m| m.0).collect();
            let arr_block = (class == Class::ImportWait).then(|| arr_block(&records)).flatten();
            Some(Group { key, records, class, blocked_since, arr_block })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arr::models::StatusMessage;

    fn rec(id: i64, status: &str, state: &str, left: f64) -> QueueRecord {
        QueueRecord {
            id,
            download_id: Some("DL".into()),
            status: status.into(),
            tracked_download_state: Some(state.into()),
            size: 1000.0,
            sizeleft: left,
            ..QueueRecord::default()
        }
    }

    const H: i64 = 3600;

    #[test]
    fn progress_resets_the_stall_clock() {
        let r = rec(1, "downloading", "downloading", 900.0);
        let s0 = next_seen(None, &r, 0);
        assert_eq!(class_of(&r, &s0, 0, 24 * H), Class::Healthy);
        // Nothing moved for a day.
        let s1 = next_seen(Some(&s0), &r, 24 * H);
        assert_eq!(class_of(&r, &s1, 24 * H, 24 * H), Class::Stalled);
        // A byte arrived.
        let moving = rec(1, "downloading", "downloading", 899.0);
        let s2 = next_seen(Some(&s1), &moving, 24 * H);
        assert_eq!(class_of(&moving, &s2, 24 * H, 24 * H), Class::Healthy);
        assert_eq!(s2.first_seen_at, 0);
    }

    #[test]
    fn paused_queued_and_importing_entries_never_stall() {
        for (status, state) in [("paused", "downloading"), ("queued", "downloading"), ("delay", "downloading")] {
            let r = rec(1, status, state, 900.0);
            let s = next_seen(None, &r, 0);
            assert_eq!(class_of(&r, &s, 1000 * H, H), Class::Healthy, "{status}");
        }
    }

    #[test]
    fn failed_and_waiting_entries() {
        let failed = rec(1, "failed", "failed", 900.0);
        let s = next_seen(None, &failed, 0);
        assert_eq!(class_of(&failed, &s, 0, H), Class::Failed);
        // failedPending: the *arr is about to handle it itself.
        let pending = rec(1, "completed", "failedPending", 0.0);
        assert_eq!(class_of(&pending, &next_seen(None, &pending, 0), 0, H), Class::Healthy);

        let blocked = rec(1, "completed", "importBlocked", 0.0);
        let s0 = next_seen(None, &blocked, 100);
        assert_eq!(s0.blocked_since, Some(100));
        let s1 = next_seen(Some(&s0), &blocked, 500);
        assert_eq!(s1.blocked_since, Some(100), "the wait started at the first sighting");
        assert_eq!(class_of(&blocked, &s1, 500, H), Class::ImportWait);
        // Imported later: the wait ends.
        let done = rec(1, "completed", "imported", 0.0);
        assert_eq!(next_seen(Some(&s1), &done, 600).blocked_since, None);
    }

    #[test]
    fn a_download_is_judged_as_a_whole() {
        let mut seen = HashMap::new();
        let recs: Vec<QueueRecord> = (1..=3).map(|i| rec(i, "completed", "importBlocked", 0.0)).collect();
        for r in &recs {
            seen.insert(r.id, next_seen(None, r, 10 * i64::from(r.id as i32)));
        }
        let groups = group(recs.clone(), &seen, 100, H);
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].class, groups[0].blocked_since), (Class::ImportWait, Some(30)));
        assert_eq!(groups[0].queue_ids(), [1, 2, 3]);

        let mut mixed = recs;
        mixed[1] = rec(2, "downloading", "downloading", 5.0);
        seen.insert(2, next_seen(None, &mixed[1], 20));
        assert_eq!(group(mixed.clone(), &seen, 100, H)[0].class, Class::Healthy);
        mixed[2] = rec(3, "failed", "failed", 5.0);
        seen.insert(3, next_seen(None, &mixed[2], 30));
        assert_eq!(group(mixed, &seen, 100, H)[0].class, Class::Failed);
    }

    fn said(lines: &[&str]) -> QueueRecord {
        let messages = lines.iter().map(|l| (*l).to_owned()).collect();
        QueueRecord {
            status_messages: vec![StatusMessage { title: Some("Release.mkv".into()), messages }],
            ..rec(1, "completed", "importBlocked", 0.0)
        }
    }

    #[test]
    fn the_arrs_reason_is_read_from_its_messages() {
        let cf = "Not a Custom Format upgrade for existing episode file(s). New: [] (0) do not improve on Existing: [Erai-Raws] (10)";
        let by_id = "Found matching series via grab history, but release was matched to series by ID. \
                     Automatic import is not possible. See the FAQ for details.";
        for (lines, want) in [
            (vec![cf], Some(ArrBlock::NotUpgrade)),
            (
                vec!["Not an upgrade for existing movie file(s). Existing quality: Bluray-1080p."],
                Some(ArrBlock::NotUpgrade),
            ),
            (vec!["Not a quality revision upgrade for existing episode file(s)"], Some(ArrBlock::NotUpgrade)),
            (vec!["Existing file meets cutoff: Bluray-1080p", cf], Some(ArrBlock::NotUpgrade)),
            (vec![by_id], Some(ArrBlock::MatchedById)),
            (
                vec![
                    "Found matching movie via grab history, but release was matched to movie by ID. Manual Import required.",
                ],
                Some(ArrBlock::MatchedById),
            ),
            (vec![cf, "Sample"], Some(ArrBlock::Other)),
            (vec!["Episode file already imported"], Some(ArrBlock::Other)),
            (vec![], None),
            (vec!["  "], None),
        ] {
            assert_eq!(arr_block(&[said(&lines)]), want, "{lines:?}");
        }
        // The file title is no message, and repeats across a pack count once.
        assert_eq!(arr_messages(&[said(&[cf]), said(&[cf])]), [cf]);
    }

    #[test]
    fn only_a_waiting_group_carries_the_arrs_reason() {
        let r = said(&["Not an upgrade for existing movie file(s)."]);
        let seen: HashMap<i64, Seen> = [(1, next_seen(None, &r, 0))].into();
        assert_eq!(group(vec![r.clone()], &seen, 0, H)[0].arr_block, Some(ArrBlock::NotUpgrade));
        let moving =
            QueueRecord { status: "downloading".into(), tracked_download_state: Some("downloading".into()), ..r };
        assert_eq!(group(vec![moving], &seen, 0, H)[0].arr_block, None);
    }

    #[test]
    fn entries_without_a_download_id_stand_alone() {
        let a = QueueRecord { id: 1, download_id: None, ..rec(1, "failed", "failed", 0.0) };
        let b = QueueRecord { id: 2, download_id: Some(String::new()), ..rec(2, "failed", "failed", 0.0) };
        let seen: HashMap<i64, Seen> = [&a, &b].iter().map(|r| (r.id, next_seen(None, r, 0))).collect();
        assert_eq!(group(vec![a, b], &seen, 0, H).len(), 2);
    }
}
