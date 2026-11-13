//! What each indexer alone brought (indexer-proxy spec §8.3.1). Pure: the recorded downloads and
//! the hunts' grabs in, the counts per indexer out.

use std::collections::{BTreeMap, HashMap};

use super::elsewhere::words;

/// A hunt's grab and a recorded download are the same download when this close in time.
pub const SAME_DOWNLOAD_SECS: i64 = 900;
/// Other indexers named per indexer.
pub const WITH_MAX: usize = 3;

/// A download through `/dl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub at: i64,
    pub instance_id: i64,
    pub indexer_id: i64,
    pub title: String,
    pub sent_title: Option<String>,
    /// Whether a kept answer named the release; `None` while that is not looked up.
    pub seen: Option<bool>,
    pub others: Vec<i64>,
}

/// A hunt's grab that names its release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuntGrab {
    pub instance_id: i64,
    pub at: i64,
    pub release: String,
    pub fixed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub grabs: i64,
    /// No other indexer offered the release.
    pub only_here: i64,
    /// Another indexer offered it too.
    pub elsewhere: i64,
    /// No kept answer named the release, so who else had it is not known.
    pub unknown: i64,
    /// Downloads a hunt made that fixed their item.
    pub fixed: i64,
    pub fixed_only_here: i64,
    /// The other indexers and how many of these downloads each had too, most first.
    pub with: Vec<(i64, i64)>,
}

/// A hunt's grab while the downloads are matched to it.
struct Open {
    at: i64,
    fixed: bool,
    used: bool,
}

/// Count per indexer. Each hunt grab settles one download at most, the nearest in time.
pub fn summarize(offers: &[Offer], grabs: &[HuntGrab]) -> BTreeMap<i64, Row> {
    let mut by_name: HashMap<(i64, String), Vec<Open>> = HashMap::new();
    for g in grabs {
        by_name.entry((g.instance_id, words(&g.release))).or_default().push(Open {
            at: g.at,
            fixed: g.fixed,
            used: false,
        });
    }
    let mut rows: BTreeMap<i64, Row> = BTreeMap::new();
    let mut with: BTreeMap<i64, BTreeMap<i64, i64>> = BTreeMap::new();
    let mut ordered: Vec<&Offer> = offers.iter().collect();
    ordered.sort_by_key(|o| o.at);
    for o in ordered {
        let row = rows.entry(o.indexer_id).or_default();
        row.grabs += 1;
        let only_here = match o.seen {
            Some(true) if o.others.is_empty() => {
                row.only_here += 1;
                true
            }
            Some(true) => {
                row.elsewhere += 1;
                for other in &o.others {
                    *with.entry(o.indexer_id).or_default().entry(*other).or_default() += 1;
                }
                false
            }
            _ => {
                row.unknown += 1;
                false
            }
        };
        let mut fixed = false;
        for name in [Some(&o.title), o.sent_title.as_ref()].into_iter().flatten() {
            let Some(list) = by_name.get_mut(&(o.instance_id, words(name))) else { continue };
            let nearest = list
                .iter_mut()
                .filter(|g| !g.used && (g.at - o.at).abs() <= SAME_DOWNLOAD_SECS)
                .min_by_key(|g| (g.at - o.at).abs());
            if let Some(g) = nearest {
                g.used = true;
                fixed = g.fixed;
                break;
            }
        }
        if fixed {
            row.fixed += 1;
            row.fixed_only_here += i64::from(only_here);
        }
    }
    for (indexer, others) in with {
        let mut list: Vec<(i64, i64)> = others.into_iter().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        list.truncate(WITH_MAX);
        if let Some(row) = rows.get_mut(&indexer) {
            row.with = list;
        }
    }
    rows
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn offer(at: i64, indexer: i64, title: &str, seen: Option<bool>, others: &[i64]) -> Offer {
        Offer {
            at,
            instance_id: 1,
            indexer_id: indexer,
            title: title.into(),
            sent_title: None,
            seen,
            others: others.to_vec(),
        }
    }

    fn grab(at: i64, release: &str, fixed: bool) -> HuntGrab {
        HuntGrab { instance_id: 1, at, release: release.into(), fixed }
    }

    #[test]
    fn downloads_are_split_by_who_else_had_them() {
        let offers = [
            offer(100, 1, "A.2020.1080p.WEB-GRP", Some(true), &[]),
            offer(200, 1, "B.2020.1080p.WEB-GRP", Some(true), &[2, 3]),
            offer(300, 1, "C.2020.1080p.WEB-GRP", Some(true), &[2]),
            offer(400, 1, "D.2020.1080p.WEB-GRP", Some(false), &[]),
            offer(500, 1, "E.2020.1080p.WEB-GRP", None, &[]),
            offer(600, 2, "F.2020.1080p.WEB-GRP", Some(true), &[1]),
        ];
        let rows = summarize(&offers, &[]);
        let one = &rows[&1];
        assert_eq!((one.grabs, one.only_here, one.elsewhere, one.unknown), (5, 1, 2, 2));
        assert_eq!(one.with, [(2, 2), (3, 1)], "most shared first");
        assert_eq!((rows[&2].grabs, rows[&2].elsewhere, rows[&2].only_here), (1, 1, 0));
        assert_eq!((one.fixed, one.fixed_only_here), (0, 0), "no hunt, no fix");
    }

    #[test]
    fn a_fix_belongs_to_the_download_of_that_name_and_time() {
        let mut renamed = offer(1_000, 1, "Der.Film.2020.1080p.WEB-GRP", Some(true), &[]);
        renamed.sent_title = Some("The.Movie.2020.1080p.WEB-GRP".into());
        let offers = [
            renamed,
            offer(2_000, 2, "Shared.2020.1080p.WEB-GRP", Some(true), &[1]),
            // Too far from the hunt's grab, another instance, and a grab that fixed nothing.
            offer(9_000, 1, "Late.2020.1080p.WEB-GRP", Some(true), &[]),
            Offer { instance_id: 2, ..offer(3_000, 1, "Other.2020.1080p.WEB-GRP", Some(true), &[]) },
            offer(4_000, 1, "NoFix.2020.1080p.WEB-GRP", Some(true), &[]),
        ];
        let grabs = [
            grab(1_030, "The Movie 2020 1080p WEB GRP", true),
            grab(2_010, "Shared.2020.1080p.WEB-GRP", true),
            grab(9_000 + SAME_DOWNLOAD_SECS + 1, "Late.2020.1080p.WEB-GRP", true),
            grab(3_000, "Other.2020.1080p.WEB-GRP", true),
            grab(4_000, "NoFix.2020.1080p.WEB-GRP", false),
        ];
        let rows = summarize(&offers, &grabs);
        assert_eq!((rows[&1].fixed, rows[&1].fixed_only_here), (1, 1), "by the name the *arr got");
        assert_eq!((rows[&2].fixed, rows[&2].fixed_only_here), (1, 0));
    }

    #[test]
    fn one_hunt_grab_settles_one_download() {
        // The *arr fetched the link twice: one fix, not two.
        let offers = [
            offer(100, 1, "A.2020.1080p.WEB-GRP", Some(true), &[]),
            offer(130, 1, "A.2020.1080p.WEB-GRP", Some(true), &[]),
        ];
        let rows = summarize(&offers, &[grab(120, "A.2020.1080p.WEB-GRP", true)]);
        assert_eq!((rows[&1].grabs, rows[&1].fixed), (2, 1));
    }
}
