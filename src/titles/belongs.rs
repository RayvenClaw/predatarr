//! Does a release belong to the item an id search was for (indexer-proxy spec §5.7)? Some indexers
//! answer `tvsearch&tvdbid=…&season=2&ep=7` with the newest `S02E07` of every series. Such a
//! release names another title, and the *arr refuses it anyway ("unknown series"); predatarr drops
//! it before the release filter and the *arr see it.
//!
//! Dropping a release that does belong would lose it, so the check is lenient on purpose: a
//! release is "other" only when its title can be told apart from the rest of the name (a season or
//! episode marker, a year, a quality tag follows it) and it fits none of the item's names, which
//! are the *arr's title, its original title, the *arr's alternate (scene) titles and the language
//! aliases. Names are compared with separators, punctuation, accents, leading articles and a
//! trailing year ignored, and with the common romaji spelling differences folded away
//! (`Mahoutsukai` = `Mahou Tsukai`, `Shingeki no Kyojin` = `Shingeki no Kyoujin`, `Shimbun` =
//! `Shinbun`). A release that carries one of the names whole anywhere in its title part belongs
//! too: uploaders put their own word before the name. Anything unclear belongs.

use super::index::{ends_title, is_boundary, release_year};
use super::normalize::{self, Scratch};

/// What a release's name says about the searched item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Belongs {
    /// The release names the item.
    Yes,
    /// The release names another title.
    No,
    /// The name cannot be read well enough to tell (no title part found).
    Unclear,
}

/// One form of a name: its tokens and their romaji-folded, separator-free spelling.
#[derive(Debug, Clone)]
struct Form {
    tokens: Vec<String>,
    compact: String,
}

/// The names of one library item, prepared once per *arr request.
#[derive(Debug, Clone, Default)]
pub struct ItemNames {
    forms: Vec<Form>,
}

/// Words too common to carry a name in the token comparison.
const FILLER: &[&str] =
    &["the", "a", "an", "of", "no", "to", "and", "und", "der", "die", "das", "wa", "ga", "ni", "de"];

impl ItemNames {
    pub fn new(names: &[String]) -> Self {
        let mut forms: Vec<Form> = Vec::new();
        let mut push = |tokens: Vec<String>| {
            if tokens.is_empty() {
                return;
            }
            let compact = compact(&tokens);
            if compact.is_empty() || forms.iter().any(|f| f.compact == compact) {
                return;
            }
            forms.push(Form { tokens, compact });
        };
        for name in names {
            // However long: a name past an index key's twelve words is still what its releases carry.
            let Some(norm) = normalize::normalize_name(name) else { continue };
            for v in normalize::spellings(&norm, None) {
                let tokens: Vec<String> = v.split(' ').map(str::to_owned).collect();
                push(without_article(&tokens).to_vec());
                // "Dark Matter 2024" is released as "Dark.Matter.S01E01" too.
                if let Some(y) = normalize::trailing_year(&v) {
                    let head = v[..v.len() - y.len()].trim_end();
                    let tokens: Vec<String> = head.split(' ').map(str::to_owned).collect();
                    push(without_article(&tokens).to_vec());
                }
            }
        }
        Self { forms }
    }

    pub fn is_empty(&self) -> bool {
        self.forms.is_empty()
    }

    /// Whether `release` is surely not this **movie**, whatever name or id it comes with: it is a
    /// season or an episode of a series, or it gives a year and none it gives is the movie's
    /// (`year`, one more or less). A year that is part of one of the movie's names says nothing
    /// (`Blade.Runner.2049`). A release titled exactly like the movie may be up to three years
    /// off: a festival's year and the release's differ, and remakes are further apart.
    pub fn other_film(&self, release: &str, year: Option<i32>, sc: &mut Scratch) -> bool {
        normalize::tokenize(strip_tags(release), sc);
        let tokens: Vec<&str> = (0..sc.len()).map(|i| sc.token(i)).collect();
        let named = |t: &str| self.forms.iter().any(|f| f.tokens.iter().any(|n| n == t));
        let hard = |i: usize| release_year(tokens[i]).is_none() && ends_title(tokens[i], tokens.get(i + 1).copied());
        // Where the title ends for good: the first marker that is no year (a number may be a part's).
        let end = (1..tokens.len()).find(|&i| hard(i)).unwrap_or(tokens.len());
        if tokens.get(end).is_some_and(|t| is_season(t) && !named(t)) {
            return true;
        }
        let Some(year) = year else { return false };
        // Years before that marker, and a few tags on (`Title.German.AC3.1995.DVDRip`).
        let years: Vec<(usize, i32)> = (0..tokens.len().min(end + YEAR_WITHIN))
            .filter(|&i| !named(tokens[i]))
            .filter_map(|i| release_year(tokens[i]).map(|y| (i, y)))
            .collect();
        let Some(off) = years.iter().map(|(_, y)| (y - year).abs()).min() else { return false };
        if off <= 1 {
            return false;
        }
        let title = without_article(&tokens[..years[0].0.min(end)]);
        off > 3 || !self.forms.iter().any(|f| f.compact == compact(title))
    }

    /// Whether `release` names this item. `sc` is reused between calls.
    pub fn judge(&self, release: &str, sc: &mut Scratch) -> Belongs {
        if self.forms.is_empty() {
            return Belongs::Unclear;
        }
        normalize::tokenize(strip_tags(release), sc);
        let tokens: Vec<&str> = (0..sc.len()).map(|i| sc.token(i)).collect();
        let tokens = without_article(&tokens);
        if tokens.is_empty() {
            return Belongs::Unclear;
        }
        // The release starts with one of the names, however it runs on.
        if self.forms.iter().any(|f| starts_with(tokens, f)) {
            return Belongs::Yes;
        }
        // The release's own title: everything before the first marker. Without a marker there is
        // no telling where its title ends. Numbers it starts with belong to it ("40 Day …",
        // "9-1-1", "24"): a bare number only ends a title once words precede it.
        let lead = tokens.iter().take_while(|t| t.bytes().all(|b| b.is_ascii_digit())).count();
        let Some(end) = (lead..tokens.len()).find(|&i| is_marker(tokens[i], tokens.get(i + 1).copied())) else {
            return Belongs::Unclear;
        };
        let title = &tokens[..end];
        if title.is_empty() {
            return Belongs::Unclear;
        }
        let title_compact = compact(title);
        let fits = |f: &Form| {
            // An abbreviated release title: "Mahou Tsukai no Niwa" for "… Umibe no Shounen …".
            (title.len() >= 2 || title_compact.len() >= 6) && f.compact.starts_with(&title_compact)
                || words_within(&f.tokens, title)
                || words_within(title, &f.tokens)
        };
        if self.forms.iter().any(fits) || self.forms.iter().any(|f| carries(title, f)) {
            Belongs::Yes
        } else {
            Belongs::No
        }
    }
}

/// How many tokens from the end of a title on are searched for its year.
const YEAR_WITHIN: usize = 5;

/// A season or episode marker: `s01`, `s01e02`, `s01e02e03`.
fn is_season(t: &str) -> bool {
    t.starts_with('s') && t.as_bytes().get(1).is_some_and(u8::is_ascii_digit) && t.len() >= 3 && is_boundary(t)
}

/// Whether a movie's release is a disc of extras and not the film: `Title.2019.Extras.1080p…`,
/// `Title.2023.BONUS.COMPLETE.BLURAY`. The word must follow the year at once: a film with its
/// extras (`…REMUX.WITH.EXTRAS`) is the film, and `The.Extras.2011` is a title.
pub fn is_bonus_disc(release: &str, sc: &mut Scratch) -> bool {
    normalize::tokenize(strip_tags(release), sc);
    (2..sc.len()).any(|i| release_year(sc.token(i - 1)).is_some() && matches!(sc.token(i), "extras" | "bonus"))
}

/// Leading `[group]`, `(…)`, `{…}`, `【…】` tags, usenet subject parts (`[1/11] - "`) and quotes.
pub(crate) fn strip_tags(release: &str) -> &str {
    let mut rest = release;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-' | '"' | '\''));
        let close = match rest.chars().next() {
            Some('[') => ']',
            Some('(') => ')',
            Some('{') => '}',
            Some('【') => '】',
            _ => break,
        };
        match rest.find(close) {
            Some(end) => rest = &rest[end + close.len_utf8()..],
            None => break,
        }
    }
    rest
}

fn without_article<T: AsRef<str>>(tokens: &[T]) -> &[T] {
    match tokens.split_first() {
        Some((first, rest)) if !rest.is_empty() && normalize::ARTICLES.contains(&first.as_ref()) => rest,
        _ => tokens,
    }
}

/// A token that ends a release's title: a season or episode marker (also a split one, `S02E07b`),
/// a year, a resolution or tag, or a bare number (an anime episode, `Show - 05`, also a second
/// version of one, `Show - 05v2`). `next` is the token after it.
fn is_marker(t: &str, next: Option<&str>) -> bool {
    if ends_title(t, next) || t.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((number, version)) = t.split_once('v')
        && (2..=4).contains(&number.len())
        && version.len() == 1
        && number.bytes().chain(version.bytes()).all(|b| b.is_ascii_digit())
    {
        return true;
    }
    let head = t.trim_end_matches(|c: char| c.is_ascii_lowercase());
    head.len() < t.len() && head.ends_with(|c: char| c.is_ascii_digit()) && is_boundary(head)
}

/// Whether the release tokens start with the form, ending at a token boundary: compared on the
/// folded spelling, so `mahoutsukai no niwa` starts with `mahou tsukai no niwa`. A one-word name
/// must be followed by a marker or nothing ("Dark" does not start `Dark.Matter.S01E01`).
fn starts_with(tokens: &[&str], f: &Form) -> bool {
    let mut acc = String::new();
    for (k, t) in tokens.iter().enumerate() {
        acc.push_str(t);
        let folded = fold_romaji(&acc);
        if folded.len() > f.compact.len() + 8 {
            return false;
        }
        if folded == f.compact {
            let next = tokens.get(k + 1);
            return f.tokens.len() >= 2 || k + 1 >= 2 || next.is_none_or(|n| is_marker(n, tokens.get(k + 2).copied()));
        }
    }
    false
}

/// A name must be this long, folded and without separators, to be looked for inside a release's
/// title: a short one (`Dark`, `Lost`, `Heroes`) is a word of many other titles.
const MIN_CARRIED: usize = 7;

/// The longest release title searched for a name inside it.
const MAX_CARRIED_TOKENS: usize = 24;

/// Whether the release's title has the whole name somewhere in it, as full tokens: behind an
/// uploader's word (`Uploader Title - 23`, `uploader-title.e07`) or twice in a usenet subject
/// (`Title - yEnc "[Group]_Title_-_24…"`).
fn carries(title: &[&str], f: &Form) -> bool {
    if f.compact.len() < MIN_CARRIED || title.len() > MAX_CARRIED_TOKENS {
        return false;
    }
    let mut acc = String::new();
    (0..title.len()).any(|from| {
        acc.clear();
        for t in &title[from..] {
            acc.push_str(t);
            let folded = fold_romaji(&acc);
            if folded == f.compact {
                return true;
            }
            if folded.len() > f.compact.len() + 8 {
                break;
            }
        }
        false
    })
}

/// Every meaningful word of `a` (at least two of them) is in `b`, spelled the same once folded.
fn words_within<A: AsRef<str>, B: AsRef<str>>(a: &[A], b: &[B]) -> bool {
    let words: Vec<String> = a.iter().map(AsRef::as_ref).filter(|w| !FILLER.contains(w)).map(fold_romaji).collect();
    if words.len() < 2 {
        return false;
    }
    let pool: Vec<String> = b.iter().map(|w| fold_romaji(w.as_ref())).collect();
    words.iter().all(|w| pool.contains(w))
}

fn compact<T: AsRef<str>>(tokens: &[T]) -> String {
    fold_romaji(&tokens.iter().map(AsRef::as_ref).collect::<String>())
}

/// Spelling differences between romanisations of one Japanese title: Hepburn and Kunrei
/// (`shi`/`si`, `tsu`/`tu`, `chi`/`ti`, `fu`/`hu`, `ji`/`zi`), `m` before `b`/`p`, and long vowels
/// written doubled, with `u`/`h`, or not at all (`Kyoujin`, `Kyōjin`, `Kyojin`, `Ohno`).
fn fold_romaji(s: &str) -> String {
    let mut t = s.to_owned();
    for (from, to) in [
        ("shi", "si"),
        ("chi", "ti"),
        ("tsu", "tu"),
        ("fu", "hu"),
        ("ji", "zi"),
        ("mb", "nb"),
        ("mp", "np"),
        ("ou", "o"),
        ("oh", "o"),
        ("uu", "u"),
    ] {
        t = t.replace(from, to);
    }
    let mut out = String::with_capacity(t.len());
    for c in t.chars() {
        // A doubled vowel is one long vowel.
        if matches!(c, 'a' | 'e' | 'i' | 'o' | 'u') && out.ends_with(c) {
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> ItemNames {
        ItemNames::new(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    fn judge(n: &ItemNames, release: &str) -> Belongs {
        n.judge(release, &mut Scratch::default())
    }

    #[test]
    fn other_series_from_an_id_search_that_was_ignored_are_told_apart() {
        // What an indexer that ignores the id answers to `tvsearch&tvdbid=…&season=2&ep=7`.
        let mudlarks = names(&["Mudlarks"]);
        for other in [
            "DryDock.S02E07.Set.of.Shells.XviD-GRP",
            "Day.and.a.Half.Off.S02E07.The.Neighbour.Who.Borrowed.Our.Ladders.1080p.BluRay.DDP.2.0.x265-team2020",
            "The.Old.Corn.Market.S02E07.1080p.BluRay.x265-GRP1",
            "DryDock_S02E07_Set_of_Shells_1080p_AMZN_WEB-DL_DDP5_1_H_264-AB-CD-NLsubs",
            r#"[1/11] - "Paper.Hunters.S02E07.Midnight.NF.x264.AAC.ENJA.EN.WEBDL-1080p.-someone.mp4""#,
            r#"[2/11] - "Lodestar.S02E07.The.Light.in.Fall.NF.h265.EAC3.EN.WEBDL-1080p.-someone.mp4.blake3""#,
            "Quiet.Corners.2025.S02E07.Kind.of.a.Blue.Door.Grey.Door.Pink.Door.Situation.XviD-GRP",
        ] {
            assert_eq!(judge(&mudlarks, other), Belongs::No, "{other}");
        }
        for own in [
            "Mudlarks.S02E07b.Nach.Hause.German.Dubbed.DL.1080p.WEB-DL.x264-GR",
            "Mudlarks.2019.S02E07-E08.Lighthouse.Road.&amp;.Boatbuilder.1080p.DSNP.Webrip.AV1.10bit.AAC.2.0-Some-Team",
            "Mudlarks.S02E07.XviD-GRP",
        ] {
            assert_eq!(judge(&mudlarks, own), Belongs::Yes, "{own}");
        }
    }

    #[test]
    fn a_release_of_another_year_or_of_a_series_is_another_film() {
        let other = |names_: &[&str], year: i32, release: &str| {
            names(names_).other_film(release, Some(year), &mut Scratch::default())
        };
        // Other films an indexer lists beside the first name.
        for (name, year, release) in [
            ("The Crooked Lantern", 2026, "The.Crooked.Lantern.2007.1080p.WEB.H264-SOMEGROUP"),
            ("The Crooked Lantern", 2026, "The Crooked Lantern-2007-1080p WEBRip 5.1-TEAM"),
            ("Miner's Lamp", 1988, "Miners.Lamp.2.1990.1080p.BluRay.REMUX.AVC-GRP8"),
            ("Miner's Lamp 2", 1990, "Miners.Lamp.1988.BluRay.1080p.TrueHD.Atmos.7.1.AVC.REMUX-SomeGroup"),
            ("The Kite Maker 2: The Second Wind", 2019, "The.Kite.Maker.2014.German.1080p.DL.AC3.BluRay.AVC.Remux-GRP"),
            (
                "Harbour: Unfinished - Cold Lightship Part One",
                2023,
                "Cold.Day.1995.German.DL.1080p.BluRay.REMUX-4people",
            ),
            ("Harbour: Unfinished - Cold Lightship Part One", 2023, "Cold.Day.German.1995.DL.PAL.DVDR.iNTERNAL-GrP"),
            ("Das Bergwerk", 2021, "Das.Bergwerk.GERMAN.2011.COMPLETE.PAL.DVDR-SomeGrp"),
            ("Row Us to the Isle", 2024, "Isle (2009) 1080p BluRay x264-GRP NL subs"),
            ("Blade Runner", 1982, "Blade.Runner.2049.2017.1080p.BluRay.x264-GRP"),
            // A series, whatever the year.
            ("Evening Club: The Movie", 2015, "Evening.Club.S05.GERMAN.DL.1080p.MAX.WEB-DL.DDP2.0.H265-GROUP2"),
            ("Stormkeeper", 2013, "Stormkeeper.S01E02.Nach.dem.Sturm.German.DL.1080p.BluRay.x264.RERiP-SOMEBODY"),
        ] {
            assert!(other(&[name], year, release), "{release} is not {name} ({year})");
        }
        for (name, year, release) in [
            ("The Crooked Lantern", 2026, "The.Crooked.Lantern.2026.1080p.WEB.H264-GRP"),
            ("The Crooked Lantern", 2026, "The.Crooked.Lantern.1080p.WEB.H264-GRP"),
            // One year off, and another cut's year beside the film's.
            (
                "Henry Bolton and the Tall Grass",
                1975,
                "Henry.Bolton.Die.Herren.der.Haselnuss.1974.German.DL.1080p.BluRay-GRP",
            ),
            ("Blade Runner", 1982, "Blade.Runner.1982.The.Final.Cut.2007.1080p.BluRay.x264-GRP"),
            // Years that are the title's.
            ("Blade Runner 2049", 2017, "Blade.Runner.2049.1080p.BluRay.x264-GRP"),
            ("Death Race 2000", 1975, "Death.Race.2000.German.DL.1080p.BluRay.x264-GRP"),
            ("1917", 2019, "1917.German.DL.1080p.BluRay.x264-GRP"),
            ("1917", 2019, "1917.2019.German.DL.1080p.BluRay.x264-GRP"),
            ("2012", 2009, "2012.2009.1080p.BluRay.x264-GRP"),
            ("2001: A Space Odyssey", 1968, "2001.A.Space.Odyssey.1080p.BluRay.x264-GRP"),
            ("S21: The Night Train Through Dresden", 2003, "S21.The.Night.Train.Through.Dresden.1080p.WEB-GRP"),
            // The festival's year, under the whole title.
            ("Das Bergwerk", 2021, "Das.Bergwerk.2018.German.1080p.BluRay.x264-GRP"),
            // A resolution and a hash are no years, nor is what a leading tag says.
            ("Some Film", 2020, "[Group 1999] Some Film [1920x1080][20012002]"),
        ] {
            assert!(!other(&[name], year, release), "{release} may be {name} ({year})");
        }
        // No year known: only a series tells.
        let n = names(&["Stormkeeper"]);
        assert!(!n.other_film("Stormkeeper.1999.1080p", None, &mut Scratch::default()));
        assert!(n.other_film("Stormkeeper S01 -- 1080p AMZN WEB-DL", None, &mut Scratch::default()));
    }

    #[test]
    fn a_disc_of_extras_is_told_by_the_word_after_the_year() {
        let bonus = |r: &str| is_bonus_disc(r, &mut Scratch::default());
        // Radarr takes the first two for the films themselves.
        assert!(bonus("Tower.Has.Closed.2019.Extras.1080p.BluRay.REMUX.AVC.DTS-HD.MA.2.0-somebody"));
        assert!(bonus("The.Jam.2026.Extras.1080p.BluRay.Remux.AVC.DD2.0-GRP"));
        assert!(bonus("Harbour.Unfinished.Cold.Lightship.Part.One.2023.BONUS.COMPLETE.BLURAY-GROUP1"));
        assert!(!bonus("Lighthouse.Man.(1993.En.7.1.Atmos.DV.HDR.REMUX.WITH.EXTRAS.2160p).2in1"));
        assert!(!bonus("The.Extras.2011.1080p.WEB.H264-GRP"));
        assert!(!bonus("2012.Extras"), "a title may start with a year");
        assert!(!bonus("Extras.S01E01.2005.1080p.WEB.H264-GRP"));
    }

    #[test]
    fn titles_that_start_with_a_number_are_read_whole() {
        // "40.Day.Walk.For.Rain…" once passed another series' id search as unclear, because its
        // leading "40" counted as the marker ending the title.
        let mudlarks = names(&["Mudlarks"]);
        for other in [
            "40.Day.Walk.For.Rain.Between.The.Rivers.S02E01.720p.WEB.H264-GRP",
            "40.Day.The.Slower.Road.2021.S02E01.1080p.DSCP.WEB-DL.DDP2.0.H.265-GROUPS",
            "9-1-1.S02E01.1080p.WEB.H264-GRP",
            "24.S02E01.1080p.WEB.H264-GRP",
        ] {
            assert_eq!(judge(&mudlarks, other), Belongs::No, "{other}");
        }
        let canape = names(&["40 Day Canapé"]);
        assert_eq!(judge(&canape, "40.Day.Canape.S02E01.1080p.WEB.H264-GRP"), Belongs::Yes);
        assert_eq!(judge(&canape, "40.Day.Walk.For.Rain.S02E01.1080p.WEB.H264-GRP"), Belongs::No);
        assert_eq!(judge(&names(&["24"]), "24.S02E01.1080p.WEB.H264-GRP"), Belongs::Yes);
        assert_eq!(judge(&names(&["24"]), "9-1-1.S02E01.1080p.WEB.H264-GRP"), Belongs::No);
        // A title that is only digits has no end to find.
        assert_eq!(judge(&mudlarks, "1923"), Belongs::Unclear);
    }

    #[test]
    fn romaji_spellings_scene_names_and_abbreviations_belong() {
        // Sonarr's title and alternate (scene) titles of one series.
        let grove = names(&[
            "The Distant Mages' Grove",
            "Mahoutsukai no Niwa",
            "Mahou Tsukai no Niwa",
            "Mahoutsukai no Niwa S2",
        ]);
        for own in [
            "[Some-raws].Mahou.Tsukai.no.Niwa.Season.2-07.[1080p][HEVC][0FC309B3]",
            "[Some-raws].Mahou.Tsukai.no.Niwa.Season.2.Part.2-10.[1080p][HEVC][5040EE4F]",
            "[Some-raws].Mahou.Tsukai.no.Niwa-Umibe.no.Shounen.to.Kazami.no.Hashi-01.[720p][92D73641]",
            "[Grp01].Mahou.Tsukai.no.Niwa-09.[1080p][HEVC][FLAC][1C76AD5F]",
            "[Some-Raws].Mahou.Tsukai.no.Niwa.Season.2-09.MX.1280x720.x264.AAC",
            "[AB].Mahou.Tsukai.no.Niwa-09.Dual.Audio.[74697BCD]",
            "The Distant Mages' Grove - Warden's Leaf v08 (2024) (Digital) (GrOuP)",
            "The.Distant.Mages.Grove.S02E07.1080p.WEB.H264-GRP",
            "Distant.Mages.Grove.S02E07.1080p.WEB.H264-GRP",
            "[SubsPlease] Mahoutsukai no Niwa S2 - 08 (1080p) [ABCDEF12].mkv",
            "Mahoutsukai.no.Niwa.S02E08.1080p.WEB.H264-GRP",
            "[Group] Mahōtsukai no Niwa - 08 [1080p]",
        ] {
            assert_eq!(judge(&grove, own), Belongs::Yes, "{own}");
        }
        assert_eq!(judge(&grove, "[SubsPlease] Ame no Hi ni Hashiru Ken - 08 (1080p)"), Belongs::No);

        let titan = names(&["Attack on Titan", "Shingeki no Kyojin"]);
        for own in [
            "[Group] Shingeki no Kyoujin - The Final Season - 28 [1080p]",
            "Shingeki.no.Kyoujin.S04E28.1080p.WEB.H264-GRP",
            "[Group] Shingeki no Kyōjin - 05 [720p]",
        ] {
            assert_eq!(judge(&titan, own), Belongs::Yes, "{own}");
        }
        let jjk = names(&["Jujutsu Kaisen"]);
        assert_eq!(judge(&jjk, "[Group] Zyuzyutu Kaisen - 05 [1080p]"), Belongs::No, "not a real romanisation");
        assert_eq!(judge(&jjk, "Jujutsu.Kaisen.S02E05.1080p.WEB.H264-GRP"), Belongs::Yes);
    }

    #[test]
    fn a_name_behind_an_uploaders_word_belongs() {
        // Releases of the searched series were dropped as another title because an uploader's word
        // stood before a one-word name.
        let show = names(&["Sternwanderer", "Hoshi no Tabibito"]);
        for own in [
            "Uploader Sternwanderer - 23 [1080p]",
            "uploader-sternwanderer.e07.german.1080p.web.h264",
            "Sternwanderer - yEnc \"[Group]_Sternwanderer_-_24_[720p].mkv\"",
            "[Group] Uploader Hoshi no Tabibito - 07v2 [1080p]",
        ] {
            assert_eq!(judge(&show, own), Belongs::Yes, "{own}");
        }
        // A second version of an episode ends the title like the episode does.
        assert_eq!(judge(&show, "[Group] Mondfahrer - 07v2 [1080p]"), Belongs::No);
        assert_eq!(judge(&show, "[Group] Sternwanderer - 07v2 [1080p]"), Belongs::Yes);
        // Another title that only shares words or letters with the name is still told apart…
        assert_eq!(judge(&show, "Die.Sternwanderernacht.S01E07.1080p.WEB.H264-GRP"), Belongs::No);
        assert_eq!(judge(&show, "Hoshi.no.Koe.S01E07.1080p.WEB.H264-GRP"), Belongs::No);
        // …and a short name is a word of too many titles to be looked for inside one.
        let dark = names(&["Dark"]);
        assert_eq!(judge(&dark, "After.Dark.S01E01.1080p.WEB.H264-GRP"), Belongs::No);
        assert_eq!(judge(&names(&["Heroes"]), "Kitchen.Heroes.S01E01.1080p.WEB.H264-GRP"), Belongs::No);
    }

    #[test]
    fn a_name_of_many_words_counts_like_a_short_one() {
        // With a short name beside it, a title past twelve words was not among the item's names at
        // all, so its own releases read as another title.
        let baker =
            names(&["Panmusu", "The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning"]);
        for own in [
            "The.Bakers.Son.Says.He.Will.Not.Stay.Yet.Bakes.Me.Bread.Every.Single.Morning.S01E01.1080p.WEB.H264-GRP",
            "[Group] The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning - 03 [1080p]",
            // Cut short by the uploader.
            "The.Bakers.Son.Says.He.Will.Not.Stay.S01E01.1080p.WEB.H264-GRP",
            "[Group] Panmusu - 03 [1080p]",
        ] {
            assert_eq!(judge(&baker, own), Belongs::Yes, "{own}");
        }
        assert_eq!(judge(&baker, "The.Butchers.Daughter.S01E01.1080p.WEB.H264-GRP"), Belongs::No);
        // Alone, the long name tells other titles apart too: before, such an item had no names.
        let alone = names(&["The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning"]);
        assert!(!alone.is_empty());
        assert_eq!(judge(&alone, "DryDock.S02E07.Set.of.Shells.XviD-GRP"), Belongs::No);
    }

    #[test]
    fn german_names_count_only_as_aliases_and_unclear_names_belong() {
        // A German release of The Simpsons belongs once the alias is known…
        let simpsons = names(&["The Simpsons", "Die Simpsons"]);
        assert_eq!(judge(&simpsons, "Die.Simpsons.S35E01.German.DL.1080p.WEB.H264-GRP"), Belongs::Yes);
        assert_eq!(judge(&simpsons, "Simpsons.S35E01.1080p.WEB.H264-GRP"), Belongs::Yes);
        // …and umlauts in any spelling.
        let aerzte = names(&["Die Ärzte"]);
        assert_eq!(judge(&aerzte, "Die.Aerzte.S01E01.German.1080p.WEB.H264-GRP"), Belongs::Yes);
        // A one-word title does not swallow a longer one.
        let dark = names(&["Dark"]);
        assert_eq!(judge(&dark, "Dark.Matter.S01E01.1080p.WEB.H264-GRP"), Belongs::No);
        assert_eq!(judge(&dark, "Dark.S01E01.German.1080p.WEB.H264-GRP"), Belongs::Yes);
        // A title's year may be left out.
        let matter = names(&["Dark Matter (2024)"]);
        assert_eq!(judge(&matter, "Dark.Matter.S01E01.1080p"), Belongs::Yes);
        // Nothing marks where the title ends, or no title at all: not dropped.
        assert_eq!(judge(&simpsons, "some random upload name"), Belongs::Unclear);
        assert_eq!(judge(&simpsons, "S35E01.1080p.WEB"), Belongs::Unclear);
        assert_eq!(judge(&ItemNames::default(), "DryDock.S02E07.XviD-GRP"), Belongs::Unclear);
        // A title that starts with a number.
        let gardeners = names(&["3.5 Dimensional Gardeners", "3.5-jigen no Hanako"]);
        assert_eq!(judge(&gardeners, "3.5.Dimensional.Gardeners.S01E23.1080p.WEB.H264-GRP"), Belongs::Yes);
        assert_eq!(judge(&gardeners, "[Group] 3.5-jigen no Hanako - 23 [1080p]"), Belongs::Yes);
    }
}
