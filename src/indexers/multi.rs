//! What MULTi means on an indexer (docs/specs/indexer-proxy.md §5.13). The *arr read a MULTi release as the
//! title's original language alone unless something says which languages it holds. Their own setting for that
//! belongs to one of their indexer entries, and all of predatarr's indexers share one, so predatarr says it
//! per release: as `language` attributes, which both *arr believe before the name.

use super::xml::Release;
use crate::arr::MainKind;
use crate::filter::language::{self, Lang};
use crate::rules::LangRef;

pub const MAX_LANGUAGES: usize = 8;

/// The stored setting. Anything unreadable counts as not set.
pub fn parse(json: &str) -> Vec<LangRef> {
    serde_json::from_str(json).unwrap_or_default()
}

/// A setting fit to be stored: `$original` alone says nothing the *arr do not assume already.
pub fn valid(langs: &[LangRef]) -> bool {
    let distinct = langs.iter().enumerate().all(|(i, l)| !langs[..i].contains(l));
    langs.is_empty() || (langs.len() <= MAX_LANGUAGES && distinct && langs.iter().any(|l| *l != LangRef::Original))
}

/// Whether the release is one the setting may speak for: a MULTi name the feed gives no language the *arr
/// know. A feed that names languages knows the release better.
pub fn applies(kind: MainKind, torrent: bool, r: &Release) -> bool {
    language::has_multi(&r.title)
        && language::from_attrs(kind, torrent, r.attrs.iter().filter(|(k, _)| k == "language").map(|(_, v)| v.as_str()))
            .is_empty()
}

/// The languages to give a MULTi release, by the *arr's names. `None` leaves it as it came:
/// - `$original` is set and the title's original language is not known (`original` is the *arr's name for
///   it). The *arr take no "Original" from a feed, and the rest alone would deny the original track;
/// - the name itself names a language outside the setting (`MULTi.GERMAN` on a French indexer);
/// - this *arr knows none of the languages set.
pub fn languages(kind: MainKind, setting: &[LangRef], title: &str, original: Option<&str>) -> Option<Vec<Lang>> {
    let mut out: Vec<Lang> = Vec::new();
    let mut real = false;
    for l in setting {
        let name = match l {
            LangRef::Original => Some(language::by_name(kind, original?)?),
            LangRef::Code(l) => language::by_code(kind, *l),
        };
        real |= name.is_some() && *l != LangRef::Original;
        out.extend(name.filter(|n| !out.contains(n)));
    }
    let named = language::parse(kind, title);
    let fits = named.iter().all(|l| [language::UNKNOWN, language::ORIGINAL].contains(l) || out.contains(l));
    (real && fits).then_some(out)
}

/// Write the languages into the release, one attribute each: Torznab takes no list in one (P7).
pub fn write(r: &mut Release, langs: &[Lang]) {
    r.attrs.retain(|(k, _)| k != "language");
    r.attrs.extend(langs.iter().map(|l| ("language".to_owned(), (*l).to_owned())));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(codes: &[&str]) -> Vec<LangRef> {
        parse(&serde_json::to_string(codes).unwrap())
    }

    #[test]
    fn a_multi_release_gets_the_languages_set() {
        let fr = setting(&["$original", "fra"]);
        for kind in [MainKind::Radarr, MainKind::Sonarr] {
            let of = |title: &str, original| languages(kind, &fr, title, original);
            let title = if kind == MainKind::Radarr { "A.Film.2020" } else { "A.Show.S01E01" };
            let plain = format!("{title}.MULTi.1080p.WEB.H264-GRP");
            assert_eq!(of(&plain, Some("Japanese")), Some(vec!["Japanese", "French"]));
            assert_eq!(of(&plain, Some("French")), Some(vec!["French"]));
            assert_eq!(
                of(&format!("{title}.MULTi.VFF.1080p.WEB-GRP"), Some("English")),
                Some(vec!["English", "French"])
            );
            // Without the original language, saying French alone would deny the original track.
            assert_eq!(of(&plain, None), None);
            assert_eq!(of(&plain, Some("Unknown")), None);
            // The name knows better.
            assert_eq!(of(&format!("{title}.MULTi.German.1080p.WEB-GRP"), Some("English")), None);
            assert_eq!(languages(kind, &setting(&["fra", "deu"]), &plain, None), Some(vec!["French", "German"]));
            assert_eq!(languages(kind, &setting(&["por"]), &plain, None), Some(vec!["Portuguese"]));
        }
        // Radarr knows Bengali, Sonarr does not: alone it says nothing there.
        let ben = setting(&["$original", "ben"]);
        let of = |kind| languages(kind, &ben, "A.Name.S01E01.2020.MULTi.1080p-GRP", Some("English"));
        assert_eq!(of(MainKind::Radarr), Some(vec!["English", "Bengali"]));
        assert_eq!(of(MainKind::Sonarr), None);
    }

    #[test]
    fn only_multi_names_without_a_language_in_the_feed_are_touched() {
        let r = |title: &str, langs: &[&str]| Release {
            title: title.into(),
            attrs: langs.iter().map(|l| ("language".into(), (*l).into())).collect(),
            ..Release::default()
        };
        let on = |r: &Release| applies(MainKind::Radarr, true, r);
        assert!(on(&r("A.Film.2020.MULTi.1080p-GRP", &[])));
        assert!(!on(&r("A.Film.2020.1080p-GRP", &[])));
        assert!(!on(&r("Multiplicity.1996.1080p-GRP", &[])));
        assert!(!on(&r("A.Film.2020.MULTi.1080p-GRP", &["German"])));
        // "fr" is no name the *arr know, so the feed said nothing to them.
        let mut odd = r("A.Film.2020.MULTi.1080p-GRP", &["fr"]);
        assert!(on(&odd));
        write(&mut odd, &["English", "French"]);
        let attrs: Vec<&str> = odd.attrs.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(attrs, ["English", "French"]);
    }

    #[test]
    fn a_setting_names_a_real_language() {
        assert!(valid(&setting(&[])) && valid(&setting(&["$original", "fra"])) && valid(&setting(&["deu"])));
        assert!(!valid(&setting(&["$original"])));
        assert!(!valid(&setting(&["fra", "fra"])));
        assert!(!valid(&setting(&["fra", "deu", "eng", "spa", "ita", "por", "nld", "pol", "jpn"])));
        assert!(parse("[\"klingon\"]").is_empty());
    }
}
