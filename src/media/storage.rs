//! What fills the disks (docs/specs/storage.md): the files of every title added up per quality, and
//! how large each title is beside others of the same quality.

use std::collections::{BTreeMap, HashMap};

/// Files of one kind and quality, with a known length, that make a usual rate worth comparing with.
const USUAL_MIN_FILES: usize = 5;

/// `1:58:22` or `47:12` in seconds; `None` for anything else, and for a length no film or episode
/// has (under a minute, over two days), whose rate would say nothing.
pub fn seconds(run_time: &str) -> Option<i64> {
    let parts: Vec<&str> = run_time.split(':').collect();
    let digits = |s: &str, min: usize| (min..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let (first, rest) = parts.split_first()?;
    if !digits(first, 1) || !(1..=2).contains(&rest.len()) || !rest.iter().all(|p| digits(p, 2)) {
        return None;
    }
    let mut total: i64 = first.parse().ok()?;
    for p in rest {
        let n: i64 = p.parse().ok()?;
        if n > 59 {
            return None;
        }
        total = total * 60 + n;
    }
    (60..=172_800).contains(&total).then_some(total)
}

/// One file as the table holds it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct FileRow {
    pub instance_id: i64,
    pub kind: String,
    pub title_arr_id: i64,
    pub quality: Option<String>,
    pub size: i64,
    pub run_seconds: Option<i64>,
}

/// One title that may have files.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct TitleRow {
    pub id: i64,
    pub instance_id: i64,
    pub kind: String,
    pub arr_id: i64,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i64>,
    pub target_id: Option<i64>,
}

/// Files added up.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sum {
    pub files: i64,
    pub bytes: i64,
    /// Bytes and seconds of the files whose length is known.
    pub timed_bytes: i64,
    pub seconds: i64,
    /// Bytes of the files a usual size is known for, and that usual size.
    pub compared_bytes: i64,
    pub usual_bytes: i64,
}

impl Sum {
    pub fn add(&mut self, o: &Sum) {
        self.files += o.files;
        self.bytes = self.bytes.saturating_add(o.bytes);
        self.timed_bytes = self.timed_bytes.saturating_add(o.timed_bytes);
        self.seconds += o.seconds;
        self.compared_bytes = self.compared_bytes.saturating_add(o.compared_bytes);
        self.usual_bytes = self.usual_bytes.saturating_add(o.usual_bytes);
    }

    /// Bytes per hour of video.
    pub fn rate(&self) -> Option<i64> {
        (self.seconds > 0).then(|| (self.timed_bytes as f64 * 3600.0 / self.seconds as f64) as i64)
    }

    /// How many times the usual size this is.
    pub fn times_usual(&self) -> Option<f64> {
        (self.usual_bytes > 0).then(|| (self.compared_bytes as f64 / self.usual_bytes as f64 * 10.0).round() / 10.0)
    }

    /// Bytes above the usual size; 0 when at or below it.
    pub fn extra(&self) -> i64 {
        if self.usual_bytes > 0 { (self.compared_bytes - self.usual_bytes).max(0) } else { 0 }
    }
}

/// A title with its files per quality.
#[derive(Debug, Clone)]
pub struct Title {
    pub row: TitleRow,
    pub qualities: BTreeMap<String, Sum>,
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.len() < USUAL_MIN_FILES {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 1 { v[mid] } else { f64::midpoint(v[mid - 1], v[mid]) })
}

/// The titles that hold files, with what each quality of them takes.
pub fn add_up(titles: Vec<TitleRow>, files: &[FileRow]) -> Vec<Title> {
    // The usual rate per kind and quality: the median, which a few huge files do not move.
    let mut rates: HashMap<(&str, &str), Vec<f64>> = HashMap::new();
    for f in files {
        if let (Some(s), Some(q), true) = (f.run_seconds.filter(|s| *s > 0), f.quality.as_deref(), f.size > 0) {
            rates.entry((&f.kind, q)).or_default().push(f.size as f64 / s as f64);
        }
    }
    let usual: HashMap<(&str, &str), f64> = rates.into_iter().filter_map(|(k, v)| Some((k, median(v)?))).collect();

    let mut at: HashMap<(i64, String, i64), usize> = HashMap::new();
    let mut out: Vec<Title> = Vec::with_capacity(titles.len());
    for row in titles {
        at.insert((row.instance_id, row.kind.clone(), row.arr_id), out.len());
        out.push(Title { row, qualities: BTreeMap::new() });
    }
    for f in files {
        let Some(&i) = at.get(&(f.instance_id, f.kind.clone(), f.title_arr_id)) else { continue };
        let size = f.size.max(0);
        let mut one = Sum { files: 1, bytes: size, ..Sum::default() };
        if let Some(s) = f.run_seconds.filter(|s| *s > 0 && size > 0) {
            one.timed_bytes = size;
            one.seconds = s;
            if let Some(rate) = f.quality.as_deref().and_then(|q| usual.get(&(f.kind.as_str(), q))) {
                one.compared_bytes = size;
                one.usual_bytes = (rate * s as f64) as i64;
            }
        }
        out[i].qualities.entry(f.quality.clone().unwrap_or_else(|| "Unknown".to_owned())).or_default().add(&one);
    }
    out.retain(|t| !t.qualities.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_read_only_when_it_is_one() {
        assert_eq!(seconds("1:58:22"), Some(7102));
        assert_eq!(seconds("47:12"), Some(2832));
        assert_eq!(seconds("01:00"), Some(60));
        for bad in ["", "0:30", "90", "1:60", "1:2:3", "1:00:00:00", "-1:00", "1:0a", "99:00:00", "a:00", "١:00"] {
            assert_eq!(seconds(bad), None, "{bad}");
        }
    }

    fn title(arr_id: i64) -> TitleRow {
        TitleRow {
            id: arr_id,
            instance_id: 1,
            kind: "movie".into(),
            arr_id,
            title: format!("Film {arr_id}"),
            sort_title: format!("film {arr_id}"),
            year: None,
            target_id: None,
        }
    }

    fn file(title: i64, gb: i64, secs: Option<i64>) -> FileRow {
        FileRow {
            instance_id: 1,
            kind: "movie".into(),
            title_arr_id: title,
            quality: Some("Bluray-1080p".into()),
            size: gb * 1_000_000_000,
            run_seconds: secs,
        }
    }

    #[test]
    fn a_title_is_compared_with_the_usual_rate_of_its_quality() {
        let titles: Vec<TitleRow> = (1..=8).map(title).collect();
        // Five usual films of two hours, one five times as large, one without a length, one without a file.
        let mut files: Vec<FileRow> = (1..=5).map(|t| file(t, 12, Some(7200))).collect();
        files.push(file(6, 60, Some(7200)));
        files.push(file(7, 40, None));
        files.push(file(99, 40, None));
        let all = add_up(titles, &files);
        assert_eq!(all.len(), 7, "a title without files and a file without a title are left out");
        let sum = |id: i64| all.iter().find(|t| t.row.id == id).unwrap().qualities["Bluray-1080p"];
        assert_eq!((sum(6).rate(), sum(6).times_usual()), (Some(30_000_000_000), Some(5.0)));
        assert_eq!((sum(6).extra(), sum(1).extra()), (48_000_000_000, 0));
        assert_eq!((sum(7).rate(), sum(7).times_usual(), sum(7).extra()), (None, None, 0));
    }

    #[test]
    fn too_few_files_make_no_usual_size() {
        let all = add_up((1..=4).map(title).collect(), &(1..=4).map(|t| file(t, t, Some(3600))).collect::<Vec<_>>());
        assert!(all.iter().all(|t| t.qualities["Bluray-1080p"].times_usual().is_none()));
    }
}
