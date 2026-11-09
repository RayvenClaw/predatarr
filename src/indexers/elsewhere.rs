//! The same release on another indexer, for a grab the first one refused because its download
//! limit is spent (indexer-proxy spec §5.9). Pure: what to search for and what counts as the same.

use super::xml::Release;

/// Indexers asked at most for one grab.
pub const MAX_INDEXERS: usize = 3;
/// The whole look elsewhere, searches and download included: the *arr waits on the answer.
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(20);
/// Sizes of the same post differ a little between indexers (some count the encoded size, some the
/// files'); more than this and it is another release.
const SIZE_TOLERANCE: f64 = 0.02;

/// What a download link knows about its release.
#[derive(Debug, Clone, Default)]
pub struct Wanted<'a> {
    /// The indexer's own name of the release (before any language-title rename).
    pub title: &'a str,
    pub size: Option<u64>,
    /// A torrent's info hash, lower-case hex.
    pub infohash: Option<&'a str>,
}

/// A title reduced to its words: lower-case ASCII letters and digits, everything else one space.
/// `Some.Movie.2020.1080p.WEB-GRP` and `Some Movie 2020 1080p WEB GRP` are the same.
pub fn words(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut gap = false;
    for c in title.chars() {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.extend(c.to_lowercase());
        } else {
            gap = true;
        }
    }
    out
}

/// The text search sent to the other indexers: the title's words, at most 256 characters (the
/// proxy's own limit on `q`), cut at a word.
pub fn query_text(title: &str) -> Option<String> {
    let w = words(title);
    if w.len() < 3 {
        return None;
    }
    if w.len() <= 256 {
        return Some(w);
    }
    let cut = w.get(..256)?;
    Some(cut.rsplit_once(' ').map_or(cut, |(head, _)| head).to_owned())
}

fn attr<'a>(r: &'a Release, name: &str) -> Option<&'a str> {
    r.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Whether `r` is the release `want` names: the same info hash when both have one, else the same
/// words of the title and (when the link knew it) a size within [`SIZE_TOLERANCE`].
pub fn same(want: &Wanted<'_>, r: &Release) -> bool {
    if let (Some(a), Some(b)) = (want.infohash, attr(r, "infohash")) {
        return a.eq_ignore_ascii_case(b);
    }
    if words(want.title) != words(attr(r, "predatarr_original_title").unwrap_or(&r.title)) {
        return false;
    }
    want.size.is_none_or(|size| sizes_match(size, r.size))
}

/// Whether two sizes of a post are the same post's, within [`SIZE_TOLERANCE`]. Without a size on
/// either side (0) the title alone decides: it names one post.
pub fn sizes_match(a: u64, b: u64) -> bool {
    if a == 0 || b == 0 {
        return true;
    }
    let (a, b) = (a as f64, b as f64);
    (a - b).abs() <= a.max(b) * SIZE_TOLERANCE
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn rel(title: &str, size: u64, attrs: &[(&str, &str)]) -> Release {
        Release {
            title: title.into(),
            guid: "g".into(),
            link: "l".into(),
            pub_date: None,
            size,
            categories: vec![],
            comments: None,
            attrs: attrs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
        }
    }

    #[test]
    fn titles_compare_by_their_words() {
        assert_eq!(words("Some.Movie.2020.1080p.WEB-DL.x264-GRP"), "some movie 2020 1080p web dl x264 grp");
        assert_eq!(words("  Some_Movie (2020) "), "some movie 2020");
        assert_eq!(query_text("a"), None);
        let long = "Word.".repeat(80);
        let q = query_text(&long).unwrap();
        assert!(q.len() <= 256 && q.ends_with("word"));
    }

    #[test]
    fn the_same_post_matches_and_a_neighbour_does_not() {
        let want = Wanted { title: "Some.Movie.2020.1080p.WEB.x264-GRP", size: Some(1_500_000_000), infohash: None };
        assert!(same(&want, &rel("Some Movie 2020 1080p WEB x264-GRP", 1_510_000_000, &[])));
        assert!(!same(&want, &rel("Some.Movie.2020.1080p.WEB.x264-GRP", 1_600_000_000, &[])), "another size");
        assert!(!same(&want, &rel("Some.Movie.2020.720p.WEB.x264-GRP", 1_500_000_000, &[])), "another title");
        assert!(!same(&want, &rel("Some.Movie.2020.1080p.WEB.x264-GRP.PROPER", 1_500_000_000, &[])));
        // A renamed release is compared by the indexer's own name.
        let renamed = rel(
            "Ein.Film.2020.1080p",
            1_500_000_000,
            &[("predatarr_original_title", "Some.Movie.2020.1080p.WEB.x264-GRP")],
        );
        assert!(same(&want, &renamed));
        let nosize = Wanted { size: None, ..want.clone() };
        assert!(same(&nosize, &rel("Some.Movie.2020.1080p.WEB.x264-GRP", 9, &[])));
    }

    #[test]
    fn an_info_hash_decides_when_both_have_one() {
        let want = Wanted { title: "x", size: None, infohash: Some("ABCDEF0123") };
        assert!(same(&want, &rel("other name", 1, &[("infohash", "abcdef0123")])));
        assert!(!same(&want, &rel("x", 1, &[("infohash", "0000")])));
    }
}
