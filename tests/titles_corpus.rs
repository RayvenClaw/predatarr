//! The release matcher on a corpus: German release names that must be renamed exactly, names that
//! must be left alone, and near-misses that must never be renamed (docs/specs/language-titles.md §6.5,
//! §11). A wrong rename is worse than a missed one, so the negative corpus has no tolerance.

use predatarr::titles::index::{AliasInput, Ctx, MediaInput, MediaKind, TitleIndex, Verdict, Why};
use predatarr::titles::normalize::{Scratch, release_form};

struct Item {
    kind: MediaKind,
    title: &'static str,
    year: i32,
    aliases: &'static [&'static str],
}

use MediaKind::{Movie, Series};

const LIBRARY: &[Item] = &[
    Item { kind: Movie, title: "The Godfather", year: 1972, aliases: &["Der Pate"] },
    Item { kind: Movie, title: "Beauty and the Beast", year: 1991, aliases: &["Die Schöne und das Biest"] },
    Item { kind: Movie, title: "The Lion King", year: 1994, aliases: &["Der König der Löwen"] },
    Item { kind: Movie, title: "Das Boot", year: 1981, aliases: &[] },
    Item { kind: Movie, title: "Fack ju Göhte", year: 2013, aliases: &[] },
    Item { kind: Movie, title: "Back to the Future", year: 1985, aliases: &["Zurück in die Zukunft"] },
    Item { kind: Movie, title: "The Matrix", year: 1999, aliases: &["Matrix"] },
    Item { kind: Movie, title: "Dune", year: 2021, aliases: &["Dune Teil Eins"] },
    Item { kind: Movie, title: "Dune", year: 1984, aliases: &["Der Wüstenplanet"] },
    Item { kind: Movie, title: "Das Leben der Anderen", year: 2006, aliases: &["The Lives of Others"] },
    Item { kind: Movie, title: "Wickie und die starken Männer", year: 2009, aliases: &[] },
    Item { kind: Movie, title: "Inglourious Basterds", year: 2009, aliases: &["Inglorious Bastards"] },
    Item { kind: Series, title: "Dark", year: 2017, aliases: &[] },
    Item { kind: Series, title: "Babylon Berlin", year: 2017, aliases: &[] },
    Item { kind: Series, title: "Money Heist", year: 2017, aliases: &["Haus des Geldes"] },
    Item { kind: Series, title: "Game of Thrones", year: 2011, aliases: &["Das Lied von Eis und Feuer"] },
    Item { kind: Series, title: "The Big Bang Theory", year: 2007, aliases: &["Big Bang Theory"] },
    Item { kind: Series, title: "Löwenzahn", year: 1979, aliases: &[] },
    Item { kind: Series, title: "Marvel's Agents of S.H.I.E.L.D.", year: 2013, aliases: &["Agents of SHIELD"] },
    Item { kind: Series, title: "Star Trek: Picard", year: 2020, aliases: &["Picard"] },
    Item { kind: Series, title: "Star Trek", year: 1966, aliases: &["Raumschiff Enterprise"] },
    Item {
        kind: Series,
        title: "Avatar: The Last Airbender (2024)",
        year: 2024,
        aliases: &["Avatar - Der Herr der Elemente"],
    },
    Item { kind: Series, title: "Frieren: Beyond Journey's End", year: 2023, aliases: &["Frieren"] },
    Item { kind: Series, title: "Tom & Jerry", year: 1940, aliases: &["Tom und Jerry"] },
];

fn index() -> TitleIndex {
    TitleIndex::build(
        LIBRARY
            .iter()
            .enumerate()
            .map(|(i, it)| MediaInput {
                media_id: i as i64 + 1,
                instance_id: 1,
                kind: it.kind,
                tvdb_id: Some(i as u64 + 1),
                tmdb_id: None,
                imdb_id: None,
                title: it.title.into(),
                year: Some(it.year),
                aliases: it
                    .aliases
                    .iter()
                    .map(|a| AliasInput {
                        title: (*a).into(),
                        source: "imdb".into(),
                        role: "official".into(),
                        rank: 0,
                        blocked: false,
                        season_bound: false,
                    })
                    .collect(),
                left_out: Vec::new(),
            })
            .collect(),
    )
    .finish()
}

/// How a release continues after its title, per kind.
fn suffixes(it: &Item) -> Vec<String> {
    match it.kind {
        Movie => vec![
            format!("{}.German.DL.1080p.BluRay.x264-GRP", it.year),
            format!("{}.GERMAN.AC3.BDRip.XviD-GRP", it.year),
            format!("{}.German.DTS.DL.2160p.UHD.BluRay.HEVC-GRP", it.year),
            format!("{}.German.720p.WEB.h264-GRP", it.year),
        ],
        Series => vec![
            "S01E01.German.DL.1080p.WEB.h264-GRP".to_owned(),
            "S02E10.GERMAN.720p.HDTV.x264-GRP".to_owned(),
            "S03.German.DL.1080p.BluRay.x264-GRP".to_owned(),
            "S01E05E06.German.AC3.DVDRip.XviD-GRP".to_owned(),
        ],
    }
}

/// The ways a release can spell a title: as written, umlauts transliterated, dots dropped.
fn spellings(title: &str) -> Vec<String> {
    let mut v = vec![title.to_owned()];
    let t = title
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('Ä', "Ae")
        .replace('Ö', "Oe")
        .replace('Ü', "Ue")
        .replace('ß', "ss");
    let d = title
        .replace('ä', "a")
        .replace('ö', "o")
        .replace('ü', "u")
        .replace('Ä', "A")
        .replace('Ö', "O")
        .replace('Ü', "U")
        .replace('ß', "ss");
    for s in [t, d] {
        if !v.contains(&s) {
            v.push(s);
        }
    }
    v
}

fn find(idx: &TitleIndex, release: &str) -> Verdict {
    idx.find(1, release, Ctx::default(), &mut Scratch::default())
}

fn renamed(idx: &TitleIndex, release: &str) -> Option<String> {
    match find(idx, release) {
        Verdict::Rename { item, orig_start, orig_end, .. } => Some(idx.renamed(release, item, orig_start, orig_end)),
        _ => None,
    }
}

/// Library items that share a title with another (the two Dunes): the year decides, not the name.
fn shares_title(it: &Item) -> bool {
    LIBRARY.iter().filter(|o| o.title == it.title).count() > 1
}

#[test]
fn every_german_spelling_of_every_alias_is_renamed_exactly() {
    let idx = index();
    let (mut checked, mut renames) = (0, 0);
    for it in LIBRARY {
        for alias in it.aliases {
            for spelling in spellings(alias) {
                for sep in ['.', '_', ' '] {
                    for suffix in suffixes(it) {
                        let release =
                            format!("{}{sep}{}", release_form(&spelling, sep), suffix.replace('.', &sep.to_string()));
                        let want =
                            format!("{}{sep}{}", release_form(it.title, sep), suffix.replace('.', &sep.to_string()));
                        let got = renamed(&idx, &release);
                        // An alias equal to the title itself needs no rename.
                        let own = release_form(it.title, ' ').eq_ignore_ascii_case(&release_form(&spelling, ' '));
                        // A series whose title carries a year ("… (2024)") has a namesake: a
                        // release without the year is renamed only in a search for it.
                        let namesake = it.kind == Series && it.title.ends_with(')');
                        if own || namesake {
                            assert!(got.is_none(), "{release}");
                        } else {
                            assert_eq!(got.as_deref(), Some(want.as_str()), "{release}");
                            renames += 1;
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked >= 200 && renames >= 150, "the corpus must stay large: {checked} cases, {renames} renames");
}

#[test]
fn a_title_with_umlauts_is_renamed_from_its_other_spellings_only() {
    let idx = index();
    for (release, want) in [
        ("Fack.ju.Goehte.2013.German.DL.1080p-GRP", Some("Fack.ju.Göhte.2013.German.DL.1080p-GRP")),
        ("Fack.ju.Gohte.2013.German.DL.1080p-GRP", Some("Fack.ju.Göhte.2013.German.DL.1080p-GRP")),
        ("Fack.ju.Göhte.2013.German.DL.1080p-GRP", None),
        ("Loewenzahn.S01E01.German.DL.720p-GRP", Some("Löwenzahn.S01E01.German.DL.720p-GRP")),
        ("Wickie.und.die.starken.Maenner.2009.German.DL-GRP", Some("Wickie.und.die.starken.Männer.2009.German.DL-GRP")),
    ] {
        assert_eq!(renamed(&idx, release).as_deref(), want, "{release}");
    }
}

#[test]
fn the_title_the_arr_expects_is_never_renamed() {
    let idx = index();
    let mut checked = 0;
    for it in LIBRARY {
        for sep in ['.', ' '] {
            for suffix in suffixes(it) {
                let release = format!("{}{sep}{}", release_form(it.title, sep), suffix.replace('.', &sep.to_string()));
                if shares_title(it) {
                    continue;
                }
                assert!(renamed(&idx, &release).is_none(), "{release}");
                checked += 1;
            }
        }
    }
    assert!(checked >= 80, "{checked}");
}

#[test]
fn two_items_with_one_title_are_told_apart_by_the_year_alone() {
    let idx = index();
    let ids = |r: &str| match find(&idx, r) {
        Verdict::Own { item } => Some(idx.item(item).media_id),
        _ => None,
    };
    assert_eq!(ids("Dune.2021.German.DL.1080p-GRP"), Some(8));
    assert_eq!(ids("Dune.1984.German.DL.1080p-GRP"), Some(9));
    assert!(matches!(find(&idx, "Dune.German.DL.1080p-GRP"), Verdict::Skip { .. }));
    // and the German aliases of each reach the right one
    assert_eq!(renamed(&idx, "Der.Wüstenplanet.1984.German.DL-GRP").as_deref(), Some("Dune.1984.German.DL-GRP"));
    assert_eq!(renamed(&idx, "Dune.Teil.Eins.2021.German.DL-GRP").as_deref(), Some("Dune.2021.German.DL-GRP"));
}

/// Anime-style names: `[group]` tags in front, ` - 05` for the episode.
#[test]
fn anime_style_names_are_renamed_behind_their_tags() {
    let idx = index();
    let (mut checked, mut renames) = (0, 0);
    for it in LIBRARY.iter().filter(|it| it.kind == Series) {
        for alias in it.aliases {
            for (lead, sep, tail) in [
                ("[Group] ", ' ', " - 05 [1080p][HEVC]"),
                ("[Group] ", ' ', " - 12v2 (1080p) [ABCD1234]"),
                ("[Group]_", '_', "_-_05_[720p]"),
                ("[Group] [Multi] ", ' ', " S01E05 [1080p]"),
                ("", ' ', " - 105 [1080p]"),
            ] {
                let release = format!("{lead}{}{tail}", release_form(alias, sep));
                let want = format!("{lead}{}{tail}", release_form(it.title, sep));
                let got = renamed(&idx, &release);
                if it.title.ends_with(')') {
                    assert!(got.is_none(), "{release}");
                } else {
                    assert_eq!(got.as_deref(), Some(want.as_str()), "{release}");
                    renames += 1;
                }
                // The title the *arr expects is left as it is.
                assert!(renamed(&idx, &want).is_none(), "{want}");
                // A film never takes an episode number, a longer title never passes for ours.
                assert!(renamed(&idx, &format!("{lead}{}{sep}Gaiden{tail}", release_form(alias, sep))).is_none());
                checked += 1;
            }
        }
    }
    assert!(checked >= 40 && renames >= 35, "{checked} cases, {renames} renames");
    for release in ["[Group] Der Pate - 05 [1080p]", "Matrix - 02", "[Group] Haus des Geldes 05", "Picard-05"] {
        assert!(renamed(&idx, release).is_none(), "{release}");
    }
}

/// Near-misses: none of these may be renamed.
#[test]
fn near_misses_are_never_renamed() {
    let idx = index();
    let mut cases: Vec<String> = Vec::new();
    for it in LIBRARY {
        let names: Vec<&str> = std::iter::once(it.title).chain(it.aliases.iter().copied()).collect();
        for name in names {
            let form = release_form(name, '.');
            let suffix = suffixes(it).remove(0);
            // another title that merely starts with ours
            cases.push(format!("{form}.Rache.{suffix}"));
            cases.push(format!("{form}.Reloaded.{suffix}"));
            // ours buried inside another title
            cases.push(format!("Mein.Freund.{form}.{suffix}"));
            // a letter missing or doubled
            if form.chars().count() > 6 {
                let cut: String = form.chars().take(form.chars().count() - 1).collect();
                cases.push(format!("{cut}.{suffix}"));
            }
            cases.push(format!("{form}x.{suffix}"));
        }
    }
    // a different year than the library's: another production, whatever the name says
    cases.extend([
        "Der.Pate.1990.German.DL.1080p-GRP".into(),
        "Der.Koenig.der.Loewen.2019.German.DL.1080p-GRP".into(),
        "Das.Boot.2018.German.DL.1080p-GRP".into(),
        "Zurueck.in.die.Zukunft.2015.German.DL-GRP".into(),
        "Matrix.2021.German.DL-GRP".into(),
    ]);
    // generic words and release noise
    cases.extend(
        [
            "Die.German.DL.1080p-GRP",
            "Das.2019.German-GRP",
            "Der.Film.2020.German.DL-GRP",
            "German.DL.1080p-GRP",
            "2019.German-GRP",
            "S01E01.German.DL-GRP",
            "",
            "...",
            "-",
            "ä",
        ]
        .map(String::from),
    );
    assert!(cases.len() >= 100, "{}", cases.len());
    let wrong: Vec<&String> = cases.iter().filter(|c| renamed(&idx, c).is_some()).collect();
    assert!(wrong.is_empty(), "renamed although they are different titles: {wrong:#?}");
}

/// Franchise members share a prefix: the longest title wins and the shorter one is not applied.
#[test]
fn a_franchise_prefix_does_not_capture_its_sequels() {
    let idx = index();
    // "Star Trek Picard" is its own item; the plain "Star Trek" must not take it.
    let Verdict::Own { item } = find(&idx, "Star.Trek.Picard.S01E01.German.DL-GRP") else { panic!() };
    assert_eq!(idx.item(item).expected, "Star Trek: Picard");
    // an unknown spin-off stays untouched instead of becoming "Star Trek"
    assert!(renamed(&idx, "Star.Trek.Lower.Decks.S01E01.German.DL-GRP").is_none());
    // the alias of the franchise only matches its own releases
    assert_eq!(
        renamed(&idx, "Raumschiff.Enterprise.S01E01.German.DL-GRP").as_deref(),
        Some("Star.Trek.S01E01.German.DL-GRP")
    );
    assert!(renamed(&idx, "Raumschiff.Enterprise.Das.Next.Generation.S01E01.German-GRP").is_none());
}

#[test]
fn tricky_titles_with_punctuation_and_a_year_in_the_title() {
    let idx = index();
    assert_eq!(
        renamed(&idx, "Agents.of.SHIELD.S01E01.German.DL-GRP").as_deref(),
        Some("Marvels.Agents.of.S.H.I.E.L.D.S01E01.German.DL-GRP")
    );
    assert_eq!(renamed(&idx, "Tom.und.Jerry.S01E01.German-GRP").as_deref(), Some("Tom.and.Jerry.S01E01.German-GRP"));
    assert!(matches!(find(&idx, "Tom.and.Jerry.S01E01.German-GRP"), Verdict::Own { .. }));
    assert_eq!(
        renamed(&idx, "Avatar.Der.Herr.der.Elemente.2024.S01E01.German.DL-GRP").as_deref(),
        Some("Avatar.The.Last.Airbender.2024.S01E01.German.DL-GRP")
    );
    // Without the year it may be the 2005 show of the same German name.
    assert!(matches!(
        find(&idx, "Avatar.Der.Herr.der.Elemente.S01E01.German.DL-GRP"),
        Verdict::Skip { why: Why::YearMissing, .. }
    ));
    assert_eq!(
        renamed(&idx, "Frieren.S01E01.German.DL-GRP").as_deref(),
        Some("Frieren.Beyond.Journeys.End.S01E01.German.DL-GRP")
    );
    assert!(renamed(&idx, "Frieren.Special.S01E01.German-GRP").is_none());
}
