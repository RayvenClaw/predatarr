//! What to ask Bazarr for an item, decided from what the target wants and
//! what Bazarr says it lacks. Pure: no I/O.

use std::collections::HashSet;

use super::client::{BzLang, Want};
use crate::lang::Lang;
use crate::rules::{Forced, Sdh, WantedSub};

/// Most subtitles asked for per item.
const MAX_WANTS: usize = 4;

/// What Bazarr knows of one item.
#[derive(Debug, Clone)]
pub struct BzState {
    pub missing: Vec<BzLang>,
    pub profile_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Ask Bazarr for these subtitles.
    Search(Vec<Want>),
    /// Bazarr keeps subtitles in the wanted language and lacks none: the file
    /// may already be there and only the *arr has not seen it.
    Present,
    /// The item's Bazarr language profile holds none of the wanted languages,
    /// so Bazarr never fetches them.
    ProfileMismatch,
    /// Bazarr does not know the item (not synced yet, or not in its library).
    NotInBazarr,
}

/// The language Bazarr's entry stands for.
pub fn lang_of(e: &BzLang) -> Option<Lang> {
    Lang::parse(&e.code3).or_else(|| Lang::parse(&e.code2))
}

/// Does a missing-subtitle entry count towards what the target wants?
fn matches(w: &WantedSub, e: &BzLang) -> bool {
    lang_of(e) == Some(w.lang)
        && match w.forced {
            Forced::Exclude => !e.forced,
            Forced::Include => true,
            Forced::Only => e.forced,
        }
        && match w.sdh {
            Sdh::Include => true,
            Sdh::Exclude => !e.hi,
        }
}

/// `state`: `None` when Bazarr does not list the item. `profile_langs`: the
/// languages of the item's Bazarr profile, when it has one.
pub fn decide(wants: &[WantedSub], state: Option<&BzState>, profile_langs: Option<&HashSet<Lang>>) -> Decision {
    let Some(state) = state else { return Decision::NotInBazarr };
    let mut asks: Vec<Want> = Vec::new();
    for e in &state.missing {
        if wants.iter().any(|w| matches(w, e)) {
            let ask = Want { code2: e.code2.to_ascii_lowercase(), forced: e.forced, hi: e.hi };
            if !ask.code2.is_empty() && !asks.contains(&ask) {
                asks.push(ask);
            }
        }
    }
    asks.truncate(MAX_WANTS);
    if !asks.is_empty() {
        return Decision::Search(asks);
    }
    match profile_langs {
        Some(langs) if wants.iter().any(|w| langs.contains(&w.lang)) => Decision::Present,
        _ => Decision::ProfileMismatch,
    }
}

/// Has Bazarr got every subtitle that was asked for? True once none of the
/// asked-for languages is on its missing list any more (or the item is gone).
pub fn fulfilled(asked: &[Want], state: Option<&BzState>) -> bool {
    let Some(state) = state else { return true };
    !state
        .missing
        .iter()
        .any(|e| asked.iter().any(|a| a.code2.eq_ignore_ascii_case(&e.code2) && a.forced == e.forced && a.hi == e.hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(lang: &str, forced: Forced, sdh: Sdh) -> WantedSub {
        WantedSub { lang: Lang::parse(lang).unwrap(), forced, sdh }
    }

    fn entry(code2: &str, forced: bool, hi: bool) -> BzLang {
        BzLang { code2: code2.into(), code3: String::new(), forced, hi }
    }

    fn state(missing: Vec<BzLang>) -> BzState {
        BzState { missing, profile_id: Some(1) }
    }

    fn profile(langs: &[&str]) -> HashSet<Lang> {
        langs.iter().filter_map(|l| Lang::parse(l)).collect()
    }

    #[test]
    fn asks_for_the_wanted_language_only() {
        let wants = [want("deu", Forced::Exclude, Sdh::Include)];
        let s = state(vec![entry("de", false, false), entry("en", false, false)]);
        assert_eq!(
            decide(&wants, Some(&s), Some(&profile(&["de", "en"]))),
            Decision::Search(vec![Want { code2: "de".into(), forced: false, hi: false }])
        );
    }

    #[test]
    fn forced_and_sdh_follow_the_target() {
        let s = state(vec![entry("de", true, false), entry("de", false, true)]);
        let p = profile(&["de"]);
        // Forced excluded: only the full-length (here SDH) one is asked for.
        assert_eq!(
            decide(&[want("deu", Forced::Exclude, Sdh::Include)], Some(&s), Some(&p)),
            Decision::Search(vec![Want { code2: "de".into(), forced: false, hi: true }])
        );
        // SDH excluded as well: nothing to ask, but the profile has German.
        assert_eq!(decide(&[want("deu", Forced::Exclude, Sdh::Exclude)], Some(&s), Some(&p)), Decision::Present);
        assert_eq!(
            decide(&[want("deu", Forced::Only, Sdh::Include)], Some(&s), Some(&p)),
            Decision::Search(vec![Want { code2: "de".into(), forced: true, hi: false }])
        );
        let both = decide(&[want("deu", Forced::Include, Sdh::Include)], Some(&s), Some(&p));
        assert!(matches!(both, Decision::Search(v) if v.len() == 2));
    }

    #[test]
    fn nothing_missing_is_present_or_a_profile_mismatch() {
        let wants = [want("deu", Forced::Exclude, Sdh::Include)];
        let none = state(vec![]);
        assert_eq!(decide(&wants, Some(&none), Some(&profile(&["de"]))), Decision::Present);
        assert_eq!(decide(&wants, Some(&none), Some(&profile(&["en"]))), Decision::ProfileMismatch);
        assert_eq!(decide(&wants, Some(&none), None), Decision::ProfileMismatch, "no profile at all");
        // Bazarr lacks only English, which the target does not want.
        let en = state(vec![entry("en", false, false)]);
        assert_eq!(decide(&wants, Some(&en), Some(&profile(&["en"]))), Decision::ProfileMismatch);
    }

    #[test]
    fn unknown_items_and_odd_codes() {
        let wants = [want("deu", Forced::Exclude, Sdh::Include)];
        assert_eq!(decide(&wants, None, None), Decision::NotInBazarr);
        // The three-letter code identifies the language when the two-letter one is odd.
        let s = state(vec![BzLang { code2: "de".into(), code3: "deu".into(), forced: false, hi: false }]);
        assert!(matches!(decide(&wants, Some(&s), None), Decision::Search(_)));
        let junk = state(vec![entry("zz", false, false)]);
        assert_eq!(decide(&wants, Some(&junk), Some(&profile(&["de"]))), Decision::Present);
    }

    #[test]
    fn fulfilled_once_the_asked_languages_leave_the_missing_list() {
        let asked = [Want { code2: "de".into(), forced: false, hi: false }];
        assert!(!fulfilled(&asked, Some(&state(vec![entry("de", false, false)]))));
        assert!(fulfilled(&asked, Some(&state(vec![entry("en", false, false)]))));
        assert!(fulfilled(&asked, Some(&state(vec![entry("de", true, false)]))), "forced German is another track");
        assert!(fulfilled(&asked, None));
    }
}
