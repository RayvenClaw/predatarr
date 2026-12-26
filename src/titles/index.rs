//! The in-memory title index and the release matcher (docs/specs/language-titles.md §6).
//!
//! The index is immutable: [`TitleIndex::build`] makes a new one from the stored titles and the
//! service swaps it in. Matching a release name is a handful of hash probes, one per token
//! boundary, longest first; there is no work per alias.

use std::collections::{HashMap, HashSet};

use super::normalize::{self, LONG_NAME_WORDS, MAX_TOKENS, Scratch};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Movie,
    Series,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "movie" => Some(Self::Movie),
            "series" => Some(Self::Series),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdKind {
    Tvdb,
    Tmdb,
    Imdb,
}

/// A stored alias, as the index builder needs it.
#[derive(Debug, Clone)]
pub struct AliasInput {
    pub title: String,
    pub source: String,
    /// `official`, `alternative` or `original`.
    pub role: String,
    /// [`super::lang::alias_rank`]: lower is better.
    pub rank: u32,
    pub blocked: bool,
    /// Sonarr ties the title to one season of the series ("Title III"): it is searched for, and
    /// no release is renamed from it.
    pub season_bound: bool,
}

/// A library item with its aliases.
#[derive(Debug, Clone)]
pub struct MediaInput {
    pub media_id: i64,
    pub instance_id: i64,
    pub kind: MediaKind,
    pub tvdb_id: Option<u64>,
    pub tmdb_id: Option<u64>,
    pub imdb_id: Option<u64>,
    /// The title as the *arr has it: the one a renamed release must carry.
    pub title: String,
    pub year: Option<i32>,
    pub aliases: Vec<AliasInput>,
    /// The *arr's other titles of the item that are in no language the instance asked for: never
    /// searched or renamed from, but the *arr takes a release under one for the item.
    pub left_out: Vec<String>,
}

/// What the index keeps per item.
#[derive(Debug, Clone)]
pub struct ItemData {
    pub media_id: i64,
    pub instance_id: i64,
    pub kind: MediaKind,
    pub expected: String,
    pub year: Option<i32>,
    /// Titles worth sending to an indexer as text, best first: not the expected title,
    /// not original-language titles, not blocked.
    pub search_titles: Vec<String>,
    /// Where each of `search_titles` came from (`arr`, `imdb`, `wikidata`, `manual`), in the same order.
    pub search_sources: Vec<String>,
    /// The title as the *arr has it, normalised.
    pub expected_norm: String,
}

impl ItemData {
    pub fn has_alternative(&self) -> bool {
        !self.search_titles.is_empty()
    }
}

type KeyMap = HashMap<Box<str>, Vec<(u32, bool)>>;

#[derive(Debug, Default)]
pub struct TitleIndex {
    items: Vec<ItemData>,
    by_id: HashMap<(i64, IdKind, u64), u32>,
    by_key: HashMap<i64, KeyMap>,
    /// Keys that name a later season of an item (`Title II`), with that season: see [`sequel_of`].
    season_keys: HashMap<(u32, Box<str>), u32>,
    /// Titles that are no match key but still name an item, by instance: see [`Self::sure`].
    held: HashMap<i64, HashMap<Box<str>, Vec<Held>>>,
    max_tokens: usize,
}

/// A title kept out of the match keys: one of a single season, one a person blocked, one in a
/// language the instance did not ask for, one too short or too common, or the start of one too long.
/// No release is renamed from it, but the *arr may still know the item by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    media_id: i64,
    /// Only the first [`MAX_TOKENS`] words of the title: it goes on behind them.
    cut: bool,
}

/// What a lookup of a release name found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing in the library starts like this release.
    NoMatch,
    /// The release already carries the title the *arr expects.
    Own { item: u32 },
    /// Rename the bytes `orig_start..orig_end` of the release to the item's expected title.
    /// `orig_start` is 0 unless the release leads with `[group]` tags.
    Rename { item: u32, orig_start: usize, orig_end: usize, key: String },
    /// A match was found and refused.
    Skip { item: Option<u32>, why: Why },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Two library items share the title and the year does not decide.
    Ambiguous,
    /// The release names another library item than the one being searched.
    OtherItem,
    /// The year in the release is not the item's year.
    YearMismatch,
    /// The *arr's title ends in a year that sets the item apart from a namesake, the release has
    /// none, and no search for the item asked for it.
    YearMissing,
    /// The title is a later season's (`Title II`) and the release does not give that season: under
    /// the series' own title its episode 4 would read as the first season's.
    SeasonTitle,
}

impl Why {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ambiguous => "ambiguous",
            Self::OtherItem => "other_item",
            Self::YearMismatch => "year_mismatch",
            Self::YearMissing => "year_missing",
            Self::SeasonTitle => "season_title",
        }
    }
}

/// Context of a lookup.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ctx {
    /// The item an id search is for. The release may only be renamed to this item.
    pub searched: Option<u32>,
}

fn source_rank(s: &str) -> u8 {
    match s {
        "manual" => 0,
        "imdb" => 1,
        "wikidata" => 2,
        _ => 3,
    }
}

fn role_rank(r: &str) -> u8 {
    match r {
        "official" => 0,
        "alternative" => 1,
        _ => 2,
    }
}

impl TitleIndex {
    pub fn build(media: Vec<MediaInput>) -> Self {
        let mut idx = Self::default();
        for m in media {
            idx.add(m);
        }
        idx
    }

    /// Note the titles of `m` that [`Self::add`] makes no key of.
    fn hold(&mut self, m: &MediaInput) {
        let held = self.held.entry(m.instance_id).or_default();
        let titles = std::iter::once((&m.title, false))
            .chain(m.aliases.iter().map(|a| (&a.title, a.blocked || a.season_bound)))
            .chain(m.left_out.iter().map(|t| (t, true)));
        for (title, no_key) in titles {
            let Some(name) = normalize::normalize_name(title) else { continue };
            for spelling in normalize::spellings(&name, None) {
                let words: Vec<&str> = spelling.split(' ').collect();
                let cut = words.len() > MAX_TOKENS;
                if !cut && !no_key && normalize::usable(&spelling) {
                    continue;
                }
                let key = words[..words.len().min(MAX_TOKENS)].join(" ");
                let slot = held.entry(key.into_boxed_str()).or_default();
                let entry = Held { media_id: m.media_id, cut };
                if !slot.contains(&entry) {
                    slot.push(entry);
                }
            }
        }
    }

    fn add(&mut self, m: MediaInput) {
        self.hold(&m);
        let Some(expected_norm) = normalize::normalize(&m.title) else {
            return;
        };
        let year_suffix = normalize::trailing_year(&expected_norm).map(str::to_owned);
        let item = self.items.len() as u32;
        let mut aliases: Vec<&AliasInput> = m.aliases.iter().filter(|a| !a.blocked).collect();
        aliases.sort_by_key(|a| (u8::from(a.source != "manual"), role_rank(&a.role), a.rank, source_rank(&a.source)));
        let mut search_titles: Vec<String> = Vec::new();
        let mut search_sources: Vec<String> = Vec::new();
        let mut seen = vec![expected_norm.clone()];
        let keys = self.by_key.entry(m.instance_id).or_default();
        let mut put = |key: String, own: bool| {
            let slot = keys.entry(key.into_boxed_str()).or_default();
            match slot.iter_mut().find(|(i, _)| *i == item) {
                Some(e) => e.1 |= own,
                None => slot.push((item, own)),
            }
        };
        // Only the title as the *arr spells it (and without its trailing year) is "own": a
        // release carrying it needs no rename. `Die Aerzte` for `Die Ärzte` does, so it is not.
        let mut own = vec![expected_norm.clone()];
        if year_suffix.is_some() {
            own.extend(expected_norm.rsplit_once(' ').map(|(head, _)| head.to_owned()));
        }
        for k in normalize::variants(&expected_norm, None) {
            if normalize::usable(&k) {
                let is_own = own.contains(&k);
                put(k, is_own);
            }
        }
        // The title as the *arr writes it into a text search, where that reads differently.
        for k in normalize::searched_form(&m.title).iter().flat_map(|n| normalize::variants(n, None)) {
            if normalize::usable(&k) {
                put(k, false);
            }
        }
        // A title of one season ("Title III", "Title Go") is no key, whichever source lists it: the
        // series' own title in its place would lose the season, and `Title.III.E12` would read as
        // episode 12 of the series. Sonarr knows these titles itself and maps the season.
        let of_a_season: Vec<String> =
            aliases.iter().filter(|a| a.season_bound).filter_map(|a| normalize::normalize(&a.title)).collect();
        // IMDb and Wikidata list such titles without saying so ("Star Voyage II" for "Star Voyage").
        // A title the *arr gives for the whole series, or a person typed, is taken at its word.
        let mut bases: Vec<String> = aliases.iter().filter_map(|a| normalize::normalize(&a.title)).collect();
        bases.extend(own);
        let own_number =
            expected_norm.rsplit_once(' ').and_then(|(head, _)| sequel_of(&expected_norm, &[head.to_owned()]));
        let later_season = |a: &AliasInput, n: &str| {
            (m.kind == MediaKind::Series && !matches!(a.source.as_str(), "arr" | "manual"))
                .then(|| sequel_of(n, &bases))
                .flatten()
                .filter(|s| own_number != Some(*s))
        };
        let mut season_keys: Vec<(Box<str>, u32)> = Vec::new();
        for a in aliases {
            let Some(n) = normalize::normalize(&a.title).filter(|n| normalize::usable(n)) else {
                continue;
            };
            if !of_a_season.contains(&n) {
                let searched = normalize::searched_form(&a.title);
                let season = later_season(a, &n);
                for k in
                    std::iter::once(&n).chain(&searched).flat_map(|n| normalize::variants(n, year_suffix.as_deref()))
                {
                    if normalize::usable(&k) {
                        season_keys.extend(season.map(|s| (k.as_str().into(), s)));
                        put(k, false);
                    }
                }
            }
            if a.role != "original" && !seen.contains(&n) {
                seen.push(n);
                if search_titles.len() < 8 {
                    search_titles.push(a.title.trim().to_owned());
                    search_sources.push(a.source.clone());
                }
            }
        }
        self.season_keys.extend(season_keys.into_iter().map(|(k, s)| ((item, k), s)));
        for (id_kind, id) in [(IdKind::Tvdb, m.tvdb_id), (IdKind::Tmdb, m.tmdb_id), (IdKind::Imdb, m.imdb_id)] {
            if let Some(id) = id.filter(|i| *i > 0) {
                self.by_id.insert((m.instance_id, id_kind, id), item);
            }
        }
        self.items.push(ItemData {
            media_id: m.media_id,
            instance_id: m.instance_id,
            kind: m.kind,
            expected: m.title,
            year: m.year,
            search_titles,
            search_sources,
            expected_norm,
        });
    }

    /// Call once after the last item: the longest key bounds the probe loop.
    pub fn finish(mut self) -> Self {
        self.max_tokens = self
            .by_key
            .values()
            .flat_map(|m| m.keys())
            .map(|k| k.split(' ').count())
            .max()
            .unwrap_or(0)
            .min(MAX_TOKENS);
        self
    }

    pub fn item(&self, i: u32) -> &ItemData {
        &self.items[i as usize]
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Number of distinct match keys, for sizing checks.
    pub fn key_count(&self) -> usize {
        self.by_key.values().map(HashMap::len).sum()
    }

    pub fn by_media_id(&self, media_id: i64) -> Option<u32> {
        self.items.iter().position(|i| i.media_id == media_id).map(|i| i as u32)
    }

    pub fn by_external_id(&self, instance: i64, kind: IdKind, id: u64) -> Option<u32> {
        self.by_id.get(&(instance, kind, id)).copied()
    }

    /// Items sharing a match key with another item of their instance: a release under that title
    /// is skipped as [`Why::Ambiguous`] unless a year or a search for the item decides.
    pub fn sharing_a_title(&self) -> HashSet<i64> {
        self.by_key
            .values()
            .flat_map(HashMap::values)
            .filter(|slot| slot.len() > 1)
            .flat_map(|slot| slot.iter().map(|(i, _)| self.items[*i as usize].media_id))
            .collect()
    }

    /// Match the start of a release name against the library of `instance`. A release no title
    /// starts is tried again without its leading `[group]` tags (`[Group] Title - 05 [1080p]`).
    pub fn find(&self, instance: i64, release: &str, ctx: Ctx, sc: &mut Scratch) -> Verdict {
        let Some(keys) = self.by_key.get(&instance) else {
            return Verdict::NoMatch;
        };
        let whole = self.probe(keys, release, 0, ctx, sc);
        let start = after_group_tags(release);
        if whole != Verdict::NoMatch || start == 0 {
            return whole;
        }
        self.probe(keys, release, start, ctx, sc)
    }

    /// The one library item a release surely names by itself, outside any search: the release
    /// filter judges it by that item's profile alone. It carries the *arr's own title, and no other
    /// way to read the name leads to another item: neither a shorter title in front of a number
    /// (`Area 88` is a title, or episode 88 of `Area`), nor a title that is no match key
    /// ([`Held`]). A film's release must also give the film's year, one more or less.
    pub fn sure(&self, instance: i64, release: &str, sc: &mut Scratch) -> Option<u32> {
        let Verdict::Own { item } = self.find(instance, release, Ctx::default(), sc) else {
            return None;
        };
        let keys = self.by_key.get(&instance)?;
        let held = self.held.get(&instance);
        let this = &self.items[item as usize];
        // `find` leaves the tokens of the reading that matched. The title is the longest key.
        let n = sc.len();
        let mut title_seen = false;
        for k in (1..=n.min(MAX_TOKENS)).rev() {
            let cands = keys.get(sc.prefix(k)).map_or(&[][..], Vec::as_slice);
            let others = held.and_then(|h| h.get(sc.prefix(k))).map_or(&[][..], Vec::as_slice);
            if others.iter().any(|h| h.cut && h.media_id != this.media_id) {
                return None;
            }
            let ends = k == n
                || ends_title(sc.token(k), (k + 1 < n).then(|| sc.token(k + 1)))
                || (this.kind == MediaKind::Series && episode_number(sc.token(k)));
            if !ends {
                continue;
            }
            if others.iter().any(|h| h.media_id != this.media_id) {
                return None;
            }
            let year = if k < n { release_year(sc.token(k)) } else { None };
            let year = year.or_else(|| (this.kind == MediaKind::Movie).then(|| year_after_tags(sc, k)).flatten());
            if cands.iter().any(|c| c.0 == item) && !title_seen {
                title_seen = true;
                if this.kind == MediaKind::Movie && year.zip(this.year).is_none_or(|(y, iy)| (y - iy).abs() > 1) {
                    return None;
                }
            }
            // Another item is ruled out only by a year that is not its own.
            let fits = |i: u32| year.zip(self.items[i as usize].year).is_none_or(|(y, iy)| (y - iy).abs() <= 1);
            if cands.iter().any(|c| c.0 != item && fits(c.0)) {
                return None;
            }
        }
        title_seen.then_some(item)
    }

    /// [`Self::find`] for the release from byte `start` on.
    fn probe(&self, keys: &KeyMap, release: &str, start: usize, ctx: Ctx, sc: &mut Scratch) -> Verdict {
        let text = &release[start..];
        normalize::tokenize(text, sc);
        let n = sc.len();
        let mut only_series = Vec::new();
        for k in (1..=self.max_tokens.min(n)).rev() {
            let Some(cands) = keys.get(sc.prefix(k)) else {
                continue;
            };
            // "Season", "Episode", "Staffel"…: a film's title goes on there (`Dragon.Ball.Episode.of.
            // Bardock.2011` is not the film `Dragon Ball`), so only a series can end at such a word.
            let cands = if k < n && SERIES_WORDS.contains(&sc.token(k)) {
                only_series.clear();
                only_series
                    .extend(cands.iter().copied().filter(|c| self.items[c.0 as usize].kind == MediaKind::Series));
                if only_series.is_empty() {
                    continue;
                }
                only_series.as_slice()
            } else {
                cands
            };
            if k < n
                && !ends_title(sc.token(k), (k + 1 < n).then(|| sc.token(k + 1)))
                && !self.episode_follows(cands, ctx, &text[sc.orig_end(k - 1)..], sc.token(k))
            {
                continue;
            }
            let year = if k < n { release_year(sc.token(k)) } else { None };
            let late_year = if year.is_none() { year_after_tags(sc, k) } else { None };
            // The name begins at its first word: what stands before it (a quote around a Usenet
            // subject's file name, `"Title.mkv"`) stays in a renamed release, or its closing mate
            // would be left alone. A leading `&` is the word "and", so it counts as the start.
            let lead = text.find(char::is_alphanumeric).filter(|at| !text[..*at].contains('&')).unwrap_or(0);
            let found =
                self.decide(cands, year, late_year, ctx, (start + lead, start + sc.orig_end(k - 1)), sc.prefix(k));
            if let Verdict::Rename { item, key, .. } = &found
                && let Some(season) = self.season_keys.get(&(*item, key.as_str().into()))
                && season_at(sc, k) != Some(*season)
            {
                return Verdict::Skip { item: Some(*item), why: Why::SeasonTitle };
            }
            return found;
        }
        Verdict::NoMatch
    }

    /// Whether the token `t` after a title is an anime episode number: `Title - 05`, `Title - 12v2`.
    /// `rest` is the release from the end of the title on. Only a series has episodes; the dash
    /// must be there (`Title - 05`, not `Catch-22` or `Title 99`), except in an id search for one
    /// of `cands`, where the indexer already says whose release it is (`[Group]_Title_05_[720p]`).
    fn episode_follows(&self, cands: &[(u32, bool)], ctx: Ctx, rest: &str, t: &str) -> bool {
        let (number, version) = match t.split_once('v') {
            Some((n, v)) => (n, Some(v)),
            None => (t, None),
        };
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if !(2..=4).contains(&number.len()) || !digits(number) || version.is_some_and(|v| v.len() != 1 || !digits(v)) {
            return false;
        }
        let series = |i: u32| self.items[i as usize].kind == MediaKind::Series;
        if ctx.searched.is_some_and(|s| series(s) && cands.iter().any(|c| c.0 == s)) {
            return true;
        }
        let between = &rest[..rest.find(char::is_alphanumeric).unwrap_or(rest.len())];
        cands.iter().any(|c| series(c.0)) && between.find(['-', '–']).is_some_and(|dash| dash > 0)
    }

    /// `year` is the year right after the title; `late_year` one that only follows tags
    /// (`Title.German.AC3.1995.DVDRip`). That one counts for a film alone: a series' release may
    /// carry the year of a season there.
    fn decide(
        &self,
        cands: &[(u32, bool)],
        year: Option<i32>,
        late_year: Option<i32>,
        ctx: Ctx,
        (orig_start, orig_end): (usize, usize),
        key: &str,
    ) -> Verdict {
        let year_for = |i: u32| year.or_else(|| late_year.filter(|_| self.items[i as usize].kind == MediaKind::Movie));
        let chosen = if let Some(s) = ctx.searched {
            match cands.iter().find(|(i, _)| *i == s) {
                Some(c) => *c,
                None => return Verdict::Skip { item: cands.first().map(|c| c.0), why: Why::OtherItem },
            }
        } else if let [one] = cands {
            *one
        } else {
            let fits: Vec<(u32, bool)> = cands
                .iter()
                .copied()
                .filter(|(i, _)| {
                    year_for(*i).zip(self.items[*i as usize].year).is_some_and(|(y, iy)| (y - iy).abs() <= 1)
                })
                .collect();
            match fits.as_slice() {
                [one] => *one,
                _ => return Verdict::Skip { item: None, why: Why::Ambiguous },
            }
        };
        let (item, own) = chosen;
        let year = year_for(item);
        if let Some((y, iy)) = year.zip(self.items[item as usize].year)
            && (y - iy).abs() > 1
        {
            return Verdict::Skip { item: Some(item), why: Why::YearMismatch };
        }
        // The *arr's title carries a year to tell the item from a namesake: "Dark Matter (2024)"
        // beside the 2015 show. A release without that year may be the namesake's, and outside a
        // search for this item nothing says otherwise; renaming it would hand it to the item,
        // which the *arr itself would not. (`Dark.Matter.S01E01` from RSS was renamed this way.)
        if !own
            && ctx.searched.is_none()
            && year.is_none()
            && normalize::trailing_year(&self.items[item as usize].expected_norm)
                .is_some_and(|y| key.rsplit(' ').next() != Some(y))
        {
            return Verdict::Skip { item: Some(item), why: Why::YearMissing };
        }
        if own { Verdict::Own { item } } else { Verdict::Rename { item, orig_start, orig_end, key: key.to_owned() } }
    }

    /// The renamed release for a [`Verdict::Rename`]: the *arr's title, the release's separator,
    /// the rest of the name untouched, leading `[group]` tags included.
    pub fn renamed(&self, release: &str, item: u32, orig_start: usize, orig_end: usize) -> String {
        let sep = release[orig_start..].chars().find(|c| matches!(c, '.' | '_' | ' ')).unwrap_or('.');
        let mut out = release[..orig_start].to_owned();
        out.push_str(&normalize::release_form(&self.items[item as usize].expected, sep));
        out.push_str(&release[orig_end..]);
        out
    }

    /// The single library item a text query names (`q=Dune 2021`), for a search with no ids.
    pub fn resolve_text(&self, instance: i64, q: &str, sc: &mut Scratch) -> Option<u32> {
        let keys = self.by_key.get(&instance)?;
        normalize::tokenize(q, sc);
        let n = sc.len();
        for k in (1..=self.max_tokens.min(n)).rev() {
            let Some(cands) = keys.get(sc.prefix(k)) else {
                continue;
            };
            // The query must be the title, optionally followed by a year.
            let rest_ok = k == n || (k + 1 == n && release_year(sc.token(k)).is_some());
            if !rest_ok {
                continue;
            }
            let year = if k < n { release_year(sc.token(k)) } else { None };
            return match cands.as_slice() {
                [(i, _)] => Some(*i),
                many => {
                    let fits: Vec<u32> = many
                        .iter()
                        .map(|c| c.0)
                        .filter(|i| year.zip(self.items[*i as usize].year).is_some_and(|(y, iy)| (y - iy).abs() <= 1))
                        .collect();
                    (fits.len() == 1).then(|| fits[0])
                }
            };
        }
        None
    }

    /// The single library item a text search is for, when every way to read the text names the
    /// same one: a title, optionally followed by its year, by an episode number (Sonarr's anime
    /// search sends `Title 05`), or by both. Stricter than [`Self::resolve_text`], since the release
    /// filter drops releases on it: `Area 88` is a title, or episode 88 of `Area`, and with both in
    /// the library neither is sure; a title several items share is sure only by its year.
    pub fn resolve_text_sure(&self, instance: i64, q: &str, sc: &mut Scratch) -> Option<u32> {
        let keys = self.by_key.get(&instance)?;
        normalize::tokenize(q, sc);
        let n = sc.len();
        let number = |t: &str| (1..=4).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
        let mut found: Option<u32> = None;
        for k in (1..=self.max_tokens.min(n)).rev() {
            let Some(cands) = keys.get(sc.prefix(k)) else {
                continue;
            };
            let (year, numbered) = match n - k {
                0 => (None, false),
                1 if release_year(sc.token(k)).is_some() => (release_year(sc.token(k)), false),
                1 if number(sc.token(k)) => (None, true),
                2 if release_year(sc.token(k)).is_some() && number(sc.token(k + 1)) => {
                    (release_year(sc.token(k)), true)
                }
                _ => continue,
            };
            // A year must be the item's own, and only a series has episodes: `Rocky 2` is not the
            // second episode of the film Rocky.
            let mut fits = cands.iter().map(|c| c.0).filter(|i| {
                let item = &self.items[*i as usize];
                year.is_none_or(|y| item.year.is_some_and(|iy| (y - iy).abs() <= 1))
                    && (!numbered || item.kind == MediaKind::Series)
            });
            let item = match (fits.next(), fits.next()) {
                (Some(one), None) => one,
                (None, _) => continue,
                _ => return None,
            };
            if found.is_some_and(|f| f != item) {
                return None;
            }
            found = Some(item);
        }
        found
    }
}

/// Whether `t` may be an episode's absolute number: `5`, `05`, `1105`, `12v2`.
fn episode_number(t: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (number, version) = t.split_once('v').unwrap_or((t, "1"));
    number.len() <= 4 && digits(number) && version.len() == 1 && digits(version)
}

/// The season (2 to 20) a title names behind one of `bases`: `Title II`, `Title 2`, `Title Season 2`,
/// `Title 2nd Season`, `Title S2`, `Title Part 2`. All normalised.
fn sequel_of(title: &str, bases: &[String]) -> Option<u32> {
    const ROMAN: [&str; 8] = ["ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"];
    let number = |t: &str| {
        let roman = ROMAN.iter().position(|r| *r == t).map(|i| i as u32 + 2);
        roman.or_else(|| t.parse().ok().filter(|n| (2..=20).contains(n)))
    };
    let word = |t: &str| SERIES_WORDS.contains(&t) || matches!(t, "part" | "teil" | "cour");
    bases.iter().find_map(|base| {
        let rest: Vec<&str> = title.strip_prefix(base.as_str())?.strip_prefix(' ')?.split(' ').collect();
        match rest.as_slice() {
            [n] => number(n).or_else(|| number(n.strip_prefix('s')?)),
            [w, n] if word(w) => number(n),
            [n, w] if word(w) => ["nd", "rd", "th"].iter().find_map(|e| number(n.strip_suffix(e)?)),
            _ => None,
        }
    })
}

/// The season token `k` of a release gives: `s02`, `s02e04`, or `season 2` in any language.
fn season_at(sc: &Scratch, k: usize) -> Option<u32> {
    if k >= sc.len() {
        return None;
    }
    let t = sc.token(k);
    if SERIES_WORDS.contains(&t) {
        return (k + 1 < sc.len()).then(|| sc.token(k + 1).parse().ok()).flatten();
    }
    if !is_boundary(t) {
        return None;
    }
    t.strip_prefix('s')?.split('e').next()?.parse().ok()
}

/// How many tags [`year_after_tags`] reads past.
const MAX_TAGS_BEFORE_YEAR: usize = 4;

/// The year a release gives only after tags: `Title.German.AC3.1995.DVDRip`. `k` is the first
/// token after the title; nothing but quality and language tags may stand before the year.
fn year_after_tags(sc: &Scratch, k: usize) -> Option<i32> {
    for i in k..sc.len().min(k + MAX_TAGS_BEFORE_YEAR + 1) {
        let t = sc.token(i);
        if let Some(y) = release_year(t) {
            return Some(y);
        }
        if !TAGS.contains(&t) && !LANGUAGE_WORDS.contains(&t) {
            break;
        }
    }
    None
}

pub(crate) fn release_year(t: &str) -> Option<i32> {
    (t.len() == 4 && (t.starts_with("19") || t.starts_with("20"))).then(|| t.parse().ok()).flatten()
}

/// Words that mark a season or an episode in many languages; only a series ends its title there.
const SERIES_WORDS: &[&str] = &[
    "staffel",
    "season",
    "saison",
    "temporada",
    "stagione",
    "sezon",
    "sezona",
    "seizoen",
    "sasong",
    "säsong",
    "sesong",
    "saeson",
    "kausi",
    "folge",
    "episode",
    "episodio",
    "capitulo",
    "odcinek",
];

const TAGS: &[&str] = &[
    "german",
    "deutsch",
    "dubbed",
    "multi",
    "dual",
    "dl",
    "ml",
    "ac3",
    "ac3d",
    "dts",
    "dtshd",
    "truehd",
    "atmos",
    "aac",
    "bluray",
    "bdrip",
    "brrip",
    "bd",
    "webrip",
    "web",
    "webdl",
    "webhd",
    "hdtv",
    "dvdrip",
    "dvd",
    "dvdr",
    "remux",
    "complete",
    "repack",
    "proper",
    "internal",
    "extended",
    "uncut",
    "unrated",
    "directors",
    "theatrical",
    "remastered",
    "hdr",
    "hdr10",
    "dv",
    "x264",
    "x265",
    "h264",
    "h265",
    "hevc",
    "avc",
    "xvid",
    "pal",
    "ntsc",
    "sd",
    "hd",
    "uhd",
    "4k",
    "staffel",
    "season",
    "saison",
    "temporada",
    "stagione",
    "sezon",
    "sezona",
    "seizoen",
    "sasong",
    "säsong",
    "sesong",
    "saeson",
    "kausi",
    "folge",
    "episode",
    "episodio",
    "capitulo",
    "odcinek",
    "limited",
    "retail",
    "sub",
    "subbed",
    "nf",
    "amzn",
    "bdremux",
    "hdrip",
    "hdlight",
];

/// What a release says about its language. Unlike [`TAGS`] these are ordinary words of many titles
/// (`The.Great.French.Food.Fight`, `The.Italian.Job`), so one ends a title only where more tags
/// follow it, or nothing does: see [`ends_title`].
const LANGUAGE_WORDS: &[&str] = &[
    "english",
    "eng",
    "french",
    "francais",
    "fre",
    "fra",
    "truefrench",
    "subfrench",
    "vff",
    "vfq",
    "vfi",
    "vf",
    "vf2",
    "vo",
    "vost",
    "vostfr",
    "spanish",
    "espanol",
    "castellano",
    "latino",
    "spa",
    "esp",
    "italian",
    "italiano",
    "ita",
    "portuguese",
    "portugues",
    "brazilian",
    "dublado",
    "por",
    "dutch",
    "flemish",
    "nederlands",
    "nld",
    "swedish",
    "svenska",
    "swe",
    "danish",
    "dansk",
    "norwegian",
    "norsk",
    "finnish",
    "suomi",
    "nordic",
    "polish",
    "polski",
    "lektor",
    "pol",
    "russian",
    "rus",
    "ukrainian",
    "czech",
    "cesky",
    "slovak",
    "hungarian",
    "magyar",
    "greek",
    "turkish",
    "tur",
    "romanian",
    "bulgarian",
    "croatian",
    "serbian",
    "hebrew",
    "arabic",
    "persian",
    "hindi",
    "hin",
    "tamil",
    "telugu",
    "malayalam",
    "japanese",
    "jpn",
    "korean",
    "kor",
    "chinese",
    "mandarin",
    "cantonese",
    "thai",
    "vietnamese",
    "indonesian",
];

/// Whether the token `t`, with `next` after it, ends a title in a release name: a marker of
/// [`is_boundary`], or a word naming a language that more tags follow.
pub(crate) fn ends_title(t: &str, next: Option<&str>) -> bool {
    is_boundary(t)
        || (LANGUAGE_WORDS.contains(&t) && next.is_none_or(|n| is_boundary(n) || LANGUAGE_WORDS.contains(&n)))
}

/// Whether `t` (a normalised token) can follow a title in a release name: a year, a season or
/// episode marker, a resolution or a quality or language tag.
pub(crate) fn is_boundary(t: &str) -> bool {
    if release_year(t).is_some() || TAGS.contains(&t) {
        return true;
    }
    let b = t.as_bytes();
    // 1080p, 2160p, 720i
    if (3..=4).contains(&(b.len().saturating_sub(1))) && b[..b.len() - 1].iter().all(u8::is_ascii_digit) {
        return matches!(b[b.len() - 1], b'p' | b'i');
    }
    // s01, s01e02, s01e02e03
    if let Some(rest) = t.strip_prefix('s').filter(|r| r.as_bytes().first().is_some_and(u8::is_ascii_digit)) {
        let mut parts = rest.split('e');
        let season = parts.next().unwrap_or("");
        return (1..=4).contains(&season.len())
            && season.bytes().all(|c| c.is_ascii_digit())
            && parts.all(|p| (1..=4).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit()));
    }
    // 1x02
    if let Some((s, e)) = t.split_once('x') {
        return (1..=2).contains(&s.len())
            && (2..=3).contains(&e.len())
            && s.bytes().chain(e.bytes()).all(|c| c.is_ascii_digit());
    }
    // e01 (anime style)
    if let Some(e) = t.strip_prefix('e') {
        return (2..=4).contains(&e.len()) && e.bytes().all(|c| c.is_ascii_digit());
    }
    false
}

/// Where a release's name starts: behind its leading `[group]`, `(…)`, `{…}` and `【…】` tags and the
/// separators around them. 0 for a release without any.
fn after_group_tags(release: &str) -> usize {
    let mut rest = release;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'));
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
    release.len() - rest.len()
}

/// Whether a release or file name is about the item called `names` (its titles and aliases): it
/// starts with one of them, after any leading `[group]` tags. The check for a download the *arr
/// matched by id only, from its grab history. A one-word title must be followed by what
/// [`is_boundary`] accepts, a bare number (`Show - 05`) or nothing, so "Dark" does not pass
/// `Dark.Matter.S01E01`; longer titles may run on (`Die Alte Stadt Second - 06`). A title ending in
/// a year also passes without it, and a long one by its first words ([`normalize::long_name_head`]).
/// One stray letter may stand before a title of two words or more (`z. Often.Together.S03E14`).
pub fn release_names(release: &str, names: &[String]) -> bool {
    let rest = &release[after_group_tags(release)..];
    let mut sc = Scratch::default();
    normalize::tokenize(rest, &mut sc);
    let n = sc.len();
    let starts_with = |norm: &str| {
        let k = norm.split(' ').count();
        k <= n
            && sc.prefix(k) == norm
            && (k >= 2
                || k == n
                || ends_title(sc.token(k), (k + 1 < n).then(|| sc.token(k + 1)))
                || sc.token(k).bytes().all(|b| b.is_ascii_digit()))
    };
    let behind_a_letter = |norm: &str| {
        let words: Vec<&str> = norm.split(' ').collect();
        let k = words.len();
        k >= 2
            && k + 1 < n
            && sc.token(0).len() == 1
            && sc.token(0).bytes().all(|b| b.is_ascii_alphabetic())
            && (0..k).all(|j| sc.token(j + 1) == words[j])
            && ends_title(sc.token(k + 1), (k + 2 < n).then(|| sc.token(k + 2)))
    };
    // Every spelling of a title: `Søren` is released as `Soeren` too.
    let starts_long = |norm: &str| {
        normalize::long_name_head(norm).is_some_and(|head| n >= LONG_NAME_WORDS && sc.prefix(LONG_NAME_WORDS) == head)
    };
    names.iter().filter_map(|t| normalize::normalize_name(t)).flat_map(|norm| normalize::spellings(&norm, None)).any(
        |norm| {
            starts_with(&norm)
                || normalize::trailing_year(&norm).is_some_and(|y| starts_with(norm[..norm.len() - y.len()].trim_end()))
                || starts_long(&norm)
                || behind_a_letter(&norm)
        },
    )
}

/// Whether a movie's release or file name carries one of `names` right before the movie's `year`,
/// wherever it stands: a collection's name or another language's title often comes first
/// (`Collection.50.The.Title.2006.PROPER…`, `El titulo-The Title-2026-Bluray`). Only names of two
/// words or more: "Runner 2026" also stands in `Blade.Runner.2026`. A name of four words or more
/// is told by them alone, so there the year may be one off (`…Die.Herren.der.Haselnuss.1974` of the
/// 1975 film) and a part's number may stand between the words of one side only
/// (`Drachis.14.Der.Film.Schwarz…` for "Drachis der Film: Schwarz …").
pub fn release_names_dated(release: &str, names: &[String], year: i32) -> bool {
    let mut sc = Scratch::default();
    normalize::tokenize(release, &mut sc);
    let years: Vec<(usize, bool)> = (2..sc.len())
        .filter_map(|i| release_year(sc.token(i)).map(|y| (i, (y - year).abs())))
        .filter(|(_, off)| *off <= 1)
        .map(|(i, off)| (i, off == 0))
        .collect();
    if years.is_empty() {
        return false;
    }
    names.iter().filter_map(|t| normalize::normalize_name(t)).flat_map(|norm| normalize::spellings(&norm, None)).any(
        |norm| {
            // A title that ends in its year is followed by it all the same.
            let name =
                normalize::trailing_year(&norm).map_or(norm.as_str(), |y| norm[..norm.len() - y.len()].trim_end());
            let words: Vec<&str> = name.split(' ').filter(|w| !w.is_empty()).collect();
            let k = words.len();
            let telling = words.iter().filter(|w| !part_number(w)).count() >= 4;
            years.iter().any(|&(at, exact)| {
                (exact && k >= 2 && at >= k && (0..k).all(|j| sc.token(at - k + j) == words[j]))
                    || (telling && ends_with_name(&sc, at, &words))
            })
        },
    )
}

/// The number of a part inside a name: `14` of `Drachis.14.Der.Film`.
fn part_number(t: &str) -> bool {
    (1..=2).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit())
}

/// Whether the tokens before `at` end with `words`, a part's number between two words of either
/// side left out. Right before the year it counts: `Title 2 2001` is not `Title` of 2001.
fn ends_with_name(sc: &Scratch, at: usize, words: &[&str]) -> bool {
    let (mut i, mut j) = (at, words.len());
    while j > 0 {
        if i > 0 && sc.token(i - 1) == words[j - 1] {
            (i, j) = (i - 1, j - 1);
        } else if j < words.len() && i > 0 && part_number(sc.token(i - 1)) {
            i -= 1;
        } else if j < words.len() && j > 1 && part_number(words[j - 1]) {
            j -= 1;
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::titles::lang;

    #[test]
    fn a_release_names_its_item_by_any_title_after_its_group_tags() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Release names Sonarr matches by id only.
        let river = names(&["Ballad of the Thirteen Rivers: Die Alte Stadt", "Natsu Kûki Densetsu: Die Alte Stadt"]);
        assert!(release_names(
            "[Someone] Ballad of the Thirteen Rivers - Die Alte Stadt Second - 06 (Natsu Kuuki Densetsu - Die Alte Stadt Kazami) [English Dub] [FuniDub 1080p x264 AAC] [MKV] [787D1FB1]",
            &river
        ));
        let folded = names(&["Folded Wing -Kite Girls' Story-"]);
        assert!(release_names("[Any-raws].Folded.Wing-Kite.Girls.Story.Season.2-16.[1080p].[ENG]", &folded));
        // Amazon's name for a show the library knows only as "Kingdom Street: Moonverse Returned".
        let kingdom = names(&["Kingdom Street: Moonverse Returned"]);
        assert!(!release_names(
            "Street.World.Moonverse.Returned.the.Anime.S01.REPACK.1080p.AMZN.WEB-DL.JPN.DDP2.0.H.264.MSubs-SomeTeam",
            &kingdom
        ));
        assert!(release_names("Kingdom.Street.Moonverse.Returned.S01E01.1080p.WEB.H264-GRP.mkv", &kingdom));

        // A one-word title must end where the release's title ends.
        let dark = names(&["Dark"]);
        assert!(!release_names("Dark.Matter.S01E01.1080p.WEB.H264-GRP", &dark));
        assert!(release_names("Dark.S01E01.German.1080p.WEB.H264-GRP", &dark));
        assert!(release_names("[SubsPlease] Dark - 05 (1080p)", &dark));
        assert!(release_names("Dark", &dark));
        // A title's year may be left out, or given.
        let matter = names(&["Dark Matter (2024)"]);
        assert!(release_names("Dark.Matter.S01E01.1080p", &matter));
        assert!(release_names("Dark.Matter.2024.S01E01.1080p", &matter));
        // Nothing to go by.
        assert!(!release_names("[Someone]", &river));
        assert!(!release_names("Ballad.of.the.Thirteen.Rivers.S01E01", &[]));
    }

    #[test]
    fn a_release_names_its_item_by_a_title_of_any_length() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Such a download waited for a person as `name_mismatch` although it carried the series' whole
        // title, which has more words than an index key holds.
        let baker = names(&[
            "The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning",
            "Pan-ya no Musuko wa Kaeranai to Iu no ni Maiasa Pan o Yaite Kuremasu",
        ]);
        assert!(release_names(
            "The.Bakers.Son.Says.He.Will.Not.Stay.Yet.Bakes.Me.Bread.Every.Single.Morning.S01E01.1080p.WEB-DL.JPN.AAC2.0.H.264-GRP",
            &baker
        ));
        assert!(release_names(
            "[Group] Pan-ya no Musuko wa Kaeranai to Iu no ni Maiasa Pan o Yaite Kuremasu - 03 [1080p]",
            &baker
        ));
        // Cut short, or a letter lost on the way: its first words tell it.
        assert!(release_names("The.Bakers.Son.Says.He.Will.Not.Stay.Yet.Bakes.Me.S01E02.1080p.WEB.H264-GRP", &baker));
        let fiance = names(&["Even Though I Am a Shy Clerk, I Took the Dare from My Clever Fiancé"]);
        assert!(release_names(
            "Even.Though.I.Am.a.Shy.Clerk.I.Took.the.Dare.from.My.Clever.Fianc.2026.S01E04.1080p.WEB.H264-GRP",
            &fiance
        ));
        // Another title that starts alike, and a release shorter than those first words.
        assert!(!release_names("The.Bakers.Son.Says.Goodbye.S01E01.1080p.WEB.H264-GRP", &baker));
        assert!(!release_names("The.Bakers.Son.S01E01.1080p.WEB.H264-GRP", &baker));
        assert!(!release_names("Even.Though.I.Am.a.Shy.Clerk.2026", &fiance));
        // A movie's long name before its year, behind a collection's.
        let film = names(&["The Night the Lighthouse Keeper Rowed Out to Meet the Last Ferry Home Alone"]);
        assert!(release_names_dated(
            "Sammlung.The.Night.the.Lighthouse.Keeper.Rowed.Out.to.Meet.the.Last.Ferry.Home.Alone.2011.1080p.BluRay.x264-GRP",
            &film,
            2011
        ));
    }

    #[test]
    fn a_movie_release_names_its_item_by_title_and_year_wherever_they_stand() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let heist = names(&["Midnight Heist", "Der Mitternachtsraub"]);
        // The shapes of downloads Radarr matched by id only: a collection or another title first.
        assert!(!release_names("Vault.50.Midnight.Heist.2006.PROPER.BluRay.1080p.DTS-HD.MA.5.1.AVC.REMUX-GRP", &heist));
        assert!(release_names_dated(
            "Vault.50.Midnight.Heist.2006.PROPER.BluRay.1080p.DTS-HD.MA.5.1.AVC.REMUX-GRP",
            &heist,
            2006
        ));
        assert!(release_names_dated("El golpe de medianoche-Midnight Heist-2006-Bluray 1080p-Esp", &heist, 2006));
        assert!(release_names_dated(
            "Sammlung.Der.Mitternachtsraub.2006.German.DL.1080p.BluRay.x264-GRP",
            &heist,
            2006
        ));
        // Another year, the year elsewhere, or words between: not this film for sure.
        assert!(!release_names_dated("Vault.50.Midnight.Heist.2016.1080p.BluRay.x264-GRP", &heist, 2006));
        assert!(!release_names_dated("Vault.2006.Midnight.Heist.1080p.BluRay.x264-GRP", &heist, 2006));
        assert!(!release_names_dated("Midnight.Heist.Of.The.World.2006.1080p.BluRay.x264-GRP", &heist, 2006));
        // A one-word title stands in too many others.
        let runner = names(&["Runner", "Runner (2026)"]);
        assert!(!release_names_dated("Blade.Runner.2026.1080p.BluRay.x264-GRP", &runner, 2026));
        // A title given with its year counts by its words.
        assert!(release_names_dated("Vault.Midnight.Heist.2006.1080p", &names(&["Midnight Heist (2006)"]), 2006));
        assert!(!release_names_dated("Midnight.Heist.2006", &[], 2006));
    }

    #[test]
    fn a_long_name_is_told_with_its_year_one_off_or_a_part_number_between() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // German releases of the right film: a year off, or a part's number in one name only.
        let grass = names(&["Henry Bolton and the Tall Grass", "Die Herren der Haselnuß"]);
        let grass_release = "Henry.Bolton.Die.Herren.der.Haselnuss.1974.German.DL.1080p.BluRay.AVC.REMUX-SomeHD";
        assert!(release_names_dated(grass_release, &grass, 1975));
        assert!(!release_names_dated(grass_release, &grass, 1977));
        let black = names(&["Drachis der Film: Schwarz - Funkeli und Nachtrot"]);
        assert!(release_names_dated(
            "Drachis.14.Der.Film.Schwarz.Funkeli.und.Nachtrot.2011.GERMAN.ANiME.DL.1080p.BluRay.x264-GROUPNAME",
            &black,
            2011
        ));
        let zwiebel = names(&["Hotel Zwiebelturmhof 4 - Eine Muntere Heimsuchung"]);
        assert!(release_names_dated(
            "Hotel.Zwiebelturmhof.Eine.Muntere.Heimsuchung.2022.German.Dubbed.EAC3.DL.1080p.BluRay.AVC.Remux-TEAM",
            &zwiebel,
            2022
        ));
        // Its twin of the same year, a sequel's number, and a short name one year off stay out.
        assert!(!release_names_dated("Drachis.14.Der.Film.Weiss.Funkeli.und.Goldie.2011.GERMAN.DL", &black, 2011));
        assert!(!release_names_dated("Die.Herren.der.Haselnuss.2.1975.German.DL", &grass, 1975));
        assert!(!release_names_dated("Vault.Midnight.Heist.2007.1080p", &names(&["Midnight Heist"]), 2006));
    }

    #[test]
    fn a_stray_letter_before_a_title_does_not_hide_it() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let often = names(&["Often Together"]);
        let release = "z. Often.Together.S03E14.The.Celebration.Special.Part.2.GERMAN.FS.DVDRip.xviD-aTeam";
        assert!(release_names(release, &often));
        assert!(!release_names("z.Often.Together.Forever.S03E14.GERMAN", &often));
        assert!(!release_names("Not.Often.Together.S03E14.GERMAN", &often));
        assert!(!release_names("X.Dark.S01E01", &names(&["Dark"])), "one word says too little");
    }

    fn alias(title: &str, source: &str, role: &str, region: Option<&str>) -> AliasInput {
        AliasInput {
            title: title.into(),
            source: source.into(),
            role: role.into(),
            rank: lang::alias_rank(&["de"], "de", region),
            blocked: false,
            season_bound: false,
        }
    }

    fn media(id: i64, kind: MediaKind, title: &str, year: Option<i32>, aliases: Vec<AliasInput>) -> MediaInput {
        MediaInput {
            media_id: id,
            instance_id: 1,
            kind,
            tvdb_id: Some(id as u64 * 10),
            tmdb_id: Some(id as u64 * 100),
            imdb_id: Some(id as u64 * 1000),
            title: title.into(),
            year,
            aliases,
            left_out: Vec::new(),
        }
    }

    fn lib() -> TitleIndex {
        TitleIndex::build(vec![
            media(
                1,
                MediaKind::Movie,
                "The Godfather",
                Some(1972),
                vec![alias("Der Pate", "imdb", "official", Some("DE"))],
            ),
            media(
                2,
                MediaKind::Series,
                "Star Trek",
                Some(1966),
                vec![alias("Raumschiff Enterprise", "imdb", "official", Some("DE"))],
            ),
            media(
                3,
                MediaKind::Series,
                "Star Trek: Picard",
                Some(2020),
                vec![alias("Star Trek Picard", "arr", "alternative", None)],
            ),
            media(4, MediaKind::Movie, "Dune", Some(2021), vec![alias("Dune", "imdb", "official", Some("DE"))]),
            media(5, MediaKind::Movie, "Dune", Some(1984), vec![]),
            media(6, MediaKind::Series, "Die Ärzte", None, vec![alias("Die Aerzte", "manual", "official", None)]),
            media(
                7,
                MediaKind::Movie,
                "Beauty and the Beast",
                Some(1991),
                vec![alias("Die Schöne und das Biest", "imdb", "official", Some("DE"))],
            ),
            media(
                8,
                MediaKind::Series,
                "Frieren: Beyond Journey's End",
                Some(2023),
                vec![alias("Frieren", "arr", "alternative", None)],
            ),
        ])
        .finish()
    }

    fn find(idx: &TitleIndex, release: &str) -> Verdict {
        idx.find(1, release, Ctx::default(), &mut Scratch::default())
    }

    fn renamed(idx: &TitleIndex, release: &str) -> Option<String> {
        match find(idx, release) {
            Verdict::Rename { item, orig_start, orig_end, .. } => {
                Some(idx.renamed(release, item, orig_start, orig_end))
            }
            _ => None,
        }
    }

    #[test]
    fn a_german_release_gets_the_title_the_arr_expects() {
        let idx = lib();
        assert_eq!(
            renamed(&idx, "Der.Pate.1972.German.DL.1080p.BluRay.x264-GROUP").as_deref(),
            Some("The.Godfather.1972.German.DL.1080p.BluRay.x264-GROUP")
        );
        assert_eq!(
            renamed(&idx, "Der Pate 1972 German DL 1080p").as_deref(),
            Some("The Godfather 1972 German DL 1080p"),
            "the release's own separator is kept"
        );
        assert_eq!(
            renamed(&idx, "Raumschiff.Enterprise.S01E01.German.DL.720p").as_deref(),
            Some("Star.Trek.S01E01.German.DL.720p")
        );
    }

    #[test]
    fn what_stands_before_the_name_stays_in_a_renamed_release() {
        let idx = lib();
        assert_eq!(
            renamed(&idx, "\"Der.Pate.1972.German.DL.1080p.mkv\"").as_deref(),
            Some("\"The.Godfather.1972.German.DL.1080p.mkv\""),
            "a Usenet subject keeps both quotes"
        );
        assert_eq!(
            renamed(&idx, "(????) [02/30] - \"Der Pate 1972 German.nfo\"").as_deref(),
            Some("(????) [02/30] - \"The Godfather 1972 German.nfo\"")
        );
    }

    fn parrain() -> TitleIndex {
        TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "The Godfather",
            Some(1972),
            vec![alias("Le Parrain", "imdb", "official", Some("FR"))],
        )])
        .finish()
    }

    #[test]
    fn a_language_word_ends_a_title_where_more_tags_follow() {
        let idx = parrain();
        for (release, want) in [
            ("Le.Parrain.FRENCH.1080p.BluRay.x264-GROUP", "The.Godfather.FRENCH.1080p.BluRay.x264-GROUP"),
            ("Le.Parrain.TRUEFRENCH.DVDRip", "The.Godfather.TRUEFRENCH.DVDRip"),
            ("Le.Parrain.VOSTFR.BDRip", "The.Godfather.VOSTFR.BDRip"),
            ("Le.Parrain.FRENCH", "The.Godfather.FRENCH"),
            ("Parrain.Le.1972.FRENCH", ""),
        ] {
            let got = renamed(&idx, release).unwrap_or_default();
            assert_eq!(got, want, "{release}");
        }
        // A title word is not a language tag: nothing says the title ended there.
        assert_eq!(find(&idx, "Le.Parrain.French.Connection.S01E01"), Verdict::NoMatch);
    }

    #[test]
    fn season_words_of_other_languages_end_a_title() {
        // Only a series ends its title at such a word.
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Series,
            "The Godfather",
            Some(1972),
            vec![alias("Le Parrain", "imdb", "official", Some("FR"))],
        )])
        .finish();
        for (word, release) in [
            ("saison", "Le.Parrain.Saison.1.FRENCH"),
            ("temporada", "Le.Parrain.Temporada.1"),
            ("stagione", "Le.Parrain.Stagione.1"),
            ("sezon", "Le.Parrain.Sezon.1"),
            ("seizoen", "Le.Parrain.Seizoen.1"),
            ("säsong", "Le.Parrain.Säsong.1"),
            ("sasong", "Le.Parrain.Sasong.1"),
        ] {
            assert!(is_boundary(word), "{word}");
            assert!(matches!(find(&idx, release), Verdict::Rename { .. }), "{release}");
        }
    }

    #[test]
    fn german_tags_still_end_a_title_whatever_follows() {
        let idx = lib();
        assert!(matches!(find(&idx, "Der.Pate.German.Rache"), Verdict::Rename { .. }));
    }

    #[test]
    fn a_release_names_its_item_by_any_spelling() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(release_names("Die.Aerzte.S01E01.1080p", &names(&["Die Ärzte"])));
        assert!(release_names("Soeren.S01E01.1080p", &names(&["Søren"])));
        assert!(release_names("Soren.S01E01.1080p", &names(&["Søren"])));
        assert!(release_names("Amelie.2001.FRENCH.1080p", &names(&["Amélie"])));
    }

    #[test]
    fn the_first_language_of_the_instance_is_searched_first() {
        let with = |code, title: &str, region| AliasInput {
            rank: lang::alias_rank(&["fr", "de"], code, region),
            ..alias(title, "imdb", "official", region)
        };
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "The Godfather",
            Some(1972),
            vec![
                with("de", "Der Pate", Some("DE")),
                with("fr", "Le Parrain", Some("FR")),
                with("fr", "Le Parrain Quebec", Some("CA")),
            ],
        )])
        .finish();
        assert_eq!(idx.item(0).search_titles, ["Le Parrain", "Le Parrain Quebec", "Der Pate"]);
    }

    #[test]
    fn a_title_keeps_its_home_region_first_in_every_language() {
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "The Godfather",
            Some(1972),
            vec![
                alias("Der Pate Schweiz", "imdb", "official", Some("CH")),
                alias("Der Pate Oesterreich", "imdb", "official", Some("AT")),
                alias("Der Pate", "imdb", "official", Some("DE")),
            ],
        )])
        .finish();
        assert_eq!(idx.item(0).search_titles, ["Der Pate", "Der Pate Oesterreich", "Der Pate Schweiz"]);
    }

    #[test]
    fn spelling_variants_of_umlauts_all_match() {
        let idx = lib();
        for r in [
            "Die.Schöne.und.das.Biest.1991.German",
            "Die.Schoene.und.das.Biest.1991.German",
            "Die.Schone.und.das.Biest.1991.German",
            "Schöne.und.das.Biest.1991.German",
        ] {
            assert_eq!(renamed(&idx, r).as_deref().map(|s| &s[..20]), Some("Beauty.and.the.Beast"), "{r}");
        }
        // and the alias "Die Aerzte" reaches the *arr's "Die Ärzte"
        assert_eq!(renamed(&idx, "Die.Ärzte.S01E01.German").as_deref(), None, "already the expected title");
        assert!(matches!(find(&idx, "Die.Ärzte.S01E01.German"), Verdict::Own { .. }));
        assert_eq!(renamed(&idx, "Die.Aerzte.S01E01.German").as_deref(), Some("Die.Ärzte.S01E01.German"));
        assert_eq!(renamed(&idx, "Die.Arzte.S01E01.German").as_deref(), Some("Die.Ärzte.S01E01.German"));
    }

    #[test]
    fn a_release_with_the_expected_title_is_left_alone() {
        let idx = lib();
        assert!(matches!(find(&idx, "The.Godfather.1972.German.DL.1080p"), Verdict::Own { .. }));
        assert_eq!(find(&idx, "The.Matrix.1999.German.DL"), Verdict::NoMatch);
    }

    #[test]
    fn the_longest_title_wins() {
        let idx = lib();
        // "Star Trek Picard" is item 3; the shorter "Star Trek" (item 2) must not capture it.
        let r = "Star.Trek.Picard.S01E01.German.DL.1080p";
        let Verdict::Own { item } = find(&idx, r) else { panic!("{:?}", find(&idx, r)) };
        assert_eq!(idx.item(item).media_id, 3, "the colon of the *arr's title is not part of a release name");
    }

    #[test]
    fn a_prefix_of_a_longer_title_needs_a_boundary() {
        let idx = lib();
        // "Frieren" is an alias of item 8, but "Frieren Remake" is not a boundary.
        assert_eq!(find(&idx, "Frieren.Remake.S01E01.German"), Verdict::NoMatch);
        assert!(matches!(find(&idx, "Frieren.S01E01.German.DL"), Verdict::Rename { .. }));
        // A title word that happens to follow is not a boundary either.
        assert_eq!(find(&idx, "Der.Pate.Rache.1990.German"), Verdict::NoMatch);
    }

    #[test]
    fn items_of_one_instance_that_share_a_title_are_named() {
        let idx = lib();
        let shared = idx.sharing_a_title();
        let godfather = idx.by_media_id(1).map(|i| idx.item(i).media_id).unwrap();
        assert!(!shared.contains(&godfather), "{shared:?}");
        assert!(shared.iter().any(|id| idx.by_media_id(*id).is_some_and(|i| idx.item(i).expected == "Dune")));
        // The same title in two instances is no clash: a release is judged per instance.
        let mut other = media(1, MediaKind::Movie, "Solaris", Some(1972), vec![]);
        let mut second = media(2, MediaKind::Movie, "Solaris", Some(1972), vec![]);
        other.instance_id = 1;
        second.instance_id = 2;
        assert!(TitleIndex::build(vec![other, second]).finish().sharing_a_title().is_empty());
    }

    #[test]
    fn two_items_with_one_title_need_the_year() {
        let idx = lib();
        // Both Dunes are "Dune": the year decides, and a year that fits neither skips.
        assert!(
            matches!(find(&idx, "Dune.2021.German.DL.1080p"), Verdict::Own { item } if idx.item(item).media_id == 4)
        );
        assert!(
            matches!(find(&idx, "Dune.1984.German.DL.1080p"), Verdict::Own { item } if idx.item(item).media_id == 5)
        );
        assert_eq!(find(&idx, "Dune.German.DL.1080p"), Verdict::Skip { item: None, why: Why::Ambiguous });
        assert_eq!(find(&idx, "Dune.2000.German.DL"), Verdict::Skip { item: None, why: Why::Ambiguous });
    }

    #[test]
    fn a_wrong_year_is_never_renamed() {
        let idx = lib();
        // "Der Pate" (1972) released as a 1990 title: that is another film.
        assert!(matches!(find(&idx, "Der.Pate.1990.German.DL"), Verdict::Skip { why: Why::YearMismatch, .. }));
        assert!(matches!(find(&idx, "Der.Pate.1973.German.DL"), Verdict::Rename { .. }), "one year off is tolerated");
    }

    #[test]
    fn an_id_search_only_renames_to_the_searched_item() {
        let idx = lib();
        let picard = idx.by_external_id(1, IdKind::Tvdb, 30).unwrap();
        let trek = idx.by_external_id(1, IdKind::Tvdb, 20).unwrap();
        let mut sc = Scratch::default();
        let r = "Star.Trek.Picard.S01E01.German.DL";
        assert!(matches!(idx.find(1, r, Ctx { searched: Some(picard) }, &mut sc), Verdict::Own { .. }));
        // searching "Star Trek", the Picard release belongs to the other item: left alone
        assert!(matches!(
            idx.find(1, r, Ctx { searched: Some(trek) }, &mut sc),
            Verdict::Skip { why: Why::OtherItem, .. }
        ));
    }

    #[test]
    fn a_films_year_is_read_after_tags_too() {
        let idx = lib();
        // Another film of the same name, from another year: the year only follows the tags.
        for release in [
            "Der.Pate.German.AC3.1995.DVDRip.x264-GROUP",
            "Der.Pate.German.1995.DVDRip",
            "Der.Pate.UNCUT.German.DL.2001",
        ] {
            assert_eq!(find(&idx, release), Verdict::Skip { item: Some(0), why: Why::YearMismatch }, "{release}");
        }
        assert_eq!(
            renamed(&idx, "Der.Pate.German.AC3.1972.DVDRip.x264-GROUP").as_deref(),
            Some("The.Godfather.German.AC3.1972.DVDRip.x264-GROUP")
        );
        // The year decides between two films of one title there as well.
        assert_eq!(find(&idx, "Dune.German.DL.1984.BluRay"), Verdict::Own { item: 4 });
        // Past a word that is no tag, a year is not the film's.
        assert!(renamed(&idx, "Der.Pate.German.1080p.Restored.2019.BluRay").is_some());
        // A series' release carries the year of a season there: not held against it.
        assert_eq!(
            renamed(&idx, "Raumschiff.Enterprise.COMPLETE.German.1969.DVDRip").as_deref(),
            Some("Star.Trek.COMPLETE.German.1969.DVDRip")
        );
    }

    #[test]
    fn only_a_series_ends_its_title_at_a_season_or_episode_word() {
        let idx = lib();
        // A film's name goes on after "Episode": another film, nothing to rename.
        for release in ["Der.Pate.Episode.of.Michael.2011.1080p.BluRay", "Der Pate Season of Violence 2011 German"] {
            assert_eq!(find(&idx, release), Verdict::NoMatch, "{release}");
        }
        // A series still ends there, and the film's own year after its name is not touched.
        assert_eq!(
            renamed(&idx, "Raumschiff.Enterprise.Staffel.1.German.DL.1080p").as_deref(),
            Some("Star.Trek.Staffel.1.German.DL.1080p")
        );
        assert_eq!(
            renamed(&idx, "Raumschiff.Enterprise.Episode.5.German").as_deref(),
            Some("Star.Trek.Episode.5.German")
        );
        assert!(renamed(&idx, "Der.Pate.1972.German.DL.1080p.BluRay.x264-GROUP").is_some());
    }

    #[test]
    fn a_release_is_matched_behind_its_group_tags() {
        let idx = lib();
        for (release, want) in [
            ("[Group] Raumschiff Enterprise S01E05 [1080p]", "[Group] Star Trek S01E05 [1080p]"),
            ("[Group]_Raumschiff_Enterprise_S01E05_[720p]", "[Group]_Star_Trek_S01E05_[720p]"),
            ("[Group] [Dual] Raumschiff.Enterprise.S01E05.1080p", "[Group] [Dual] Star.Trek.S01E05.1080p"),
            ("【Group】(BD) Frieren - 05 [1080p]", "【Group】(BD) Frieren Beyond Journeys End - 05 [1080p]"),
            ("[Group] Der Pate (1972) [BD 1080p]", "[Group] The Godfather (1972) [BD 1080p]"),
        ] {
            assert_eq!(renamed(&idx, release).as_deref(), Some(want), "{release}");
        }
        // The title the *arr expects needs no rename there either, and the rules stay the same.
        assert_eq!(find(&idx, "[Group] Star Trek - 05 [1080p]"), Verdict::Own { item: 1 });
        assert_eq!(
            find(&idx, "[Group] Der Pate (1995) [BD 1080p]"),
            Verdict::Skip { item: Some(0), why: Why::YearMismatch }
        );
        assert_eq!(find(&idx, "[Group] Raumschiff Enterprise Returns S01E05"), Verdict::NoMatch);
        assert_eq!(find(&idx, "[Group]"), Verdict::NoMatch);
    }

    #[test]
    fn an_anime_episode_number_ends_a_series_title() {
        let idx = lib();
        for (release, want) in [
            ("Frieren - 05 [1080p][HEVC]", "Frieren Beyond Journeys End - 05 [1080p][HEVC]"),
            (
                "[Group] Frieren - 12v2 (1080p) [ABCD1234]",
                "[Group] Frieren Beyond Journeys End - 12v2 (1080p) [ABCD1234]",
            ),
            ("[Group]_Frieren_-_05_[720p]", "[Group]_Frieren_Beyond_Journeys_End_-_05_[720p]"),
            ("Frieren!! - 105", "Frieren Beyond Journeys End!! - 105"),
            ("Frieren – 05", "Frieren Beyond Journeys End – 05"),
        ] {
            assert_eq!(renamed(&idx, release).as_deref(), Some(want), "{release}");
        }
        // No dash, a dash that joins the number to the name, one digit, more than a number.
        for release in
            ["Frieren 05 [1080p]", "Frieren-05", "Frieren - 5", "Frieren - 05th Anniversary", "Frieren - 12345"]
        {
            assert_eq!(find(&idx, release), Verdict::NoMatch, "{release}");
        }
        // A film has no episodes.
        assert_eq!(find(&idx, "Der Pate - 02 [1080p]"), Verdict::NoMatch);
        // In a search for the series the indexer says whose release it is: the number alone does.
        let frieren = idx.by_media_id(8).unwrap();
        let searched =
            |release: &str, item| idx.find(1, release, Ctx { searched: Some(item) }, &mut Scratch::default());
        assert!(matches!(searched("[Group]_Frieren_05_[720p]", frieren), Verdict::Rename { .. }));
        assert!(matches!(searched("Frieren 05v2 [1080p]", frieren), Verdict::Rename { .. }));
        assert_eq!(searched("Frieren 2 - 05 [1080p]", frieren), Verdict::NoMatch, "a sequel's number is no episode");
        let trek = idx.by_media_id(2).unwrap();
        assert_eq!(searched("Frieren 05 [1080p]", trek), Verdict::NoMatch);
        assert_eq!(searched("Frieren - 05 [1080p]", trek), Verdict::Skip { item: Some(frieren), why: Why::OtherItem });
    }

    #[test]
    fn a_title_of_one_season_is_searched_but_never_renamed_from() {
        let mut third = alias("Sternenfahrt III", "arr", "alternative", None);
        third.season_bound = true;
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Series,
            "Star Voyage",
            Some(2015),
            vec![
                alias("Sternenfahrt", "imdb", "official", Some("DE")),
                third,
                // Another source lists the season's title too: still the season's.
                alias("Sternenfahrt III", "wikidata", "alternative", None),
            ],
        )])
        .finish();
        assert_eq!(
            renamed(&idx, "Sternenfahrt.S03E12.German.1080p").as_deref(),
            Some("Star.Voyage.S03E12.German.1080p")
        );
        for release in [
            "Sternenfahrt.III.E12.German.1080p",
            "Sternenfahrt.III.S01E12.German.1080p",
            "[Group] Sternenfahrt III - 12",
        ] {
            assert_eq!(find(&idx, release), Verdict::NoMatch, "{release}");
            assert_eq!(idx.find(1, release, Ctx { searched: Some(0) }, &mut Scratch::default()), Verdict::NoMatch);
        }
        // Still a title to search an indexer for.
        assert_eq!(idx.item(0).search_titles, ["Sternenfahrt", "Sternenfahrt III"]);
    }

    #[test]
    fn a_later_seasons_title_is_renamed_only_beside_that_season() {
        // IMDb lists "Star Voyage II" for the series, and every
        // "[Group] Star Voyage II - 04" went out as "[Group] Star Voyage - 04", season one's episode.
        let series = |title: &str, aliases: Vec<AliasInput>| {
            TitleIndex::build(vec![media(1, MediaKind::Series, title, Some(2013), aliases)]).finish()
        };
        let idx = series(
            "Star Voyage",
            vec![
                alias("Star Voyage II", "imdb", "alternative", None),
                alias("Sternenfahrt", "imdb", "official", Some("DE")),
                alias("Sternenfahrt 3. Staffel", "wikidata", "alternative", None),
                alias("Sternenfahrt Staffel 2", "wikidata", "alternative", None),
                alias("Star Voyage 4th Season", "imdb", "alternative", None),
                alias("Hoshi no Tabi", "imdb", "alternative", None),
            ],
        );
        let skipped = Verdict::Skip { item: Some(0), why: Why::SeasonTitle };
        for release in [
            "[Group] Star Voyage II - 04 [1080p]",
            "Star.Voyage.II.E05.German.2014.DL.BDRiP.x264-GRP",
            "Star.Voyage.II.S01E04.1080p.BluRay.x264-GRP",
            "Star Voyage II [Dual Audio 10bit BD720p]",
            "Star Voyage 4th Season - 04 [1080p]",
        ] {
            assert_eq!(find(&idx, release), skipped, "{release}");
            assert_eq!(idx.find(1, release, Ctx { searched: Some(0) }, &mut Scratch::default()), skipped);
        }
        assert_eq!(
            renamed(&idx, "Star.Voyage.II.S02E04.1080p.BluRay.x264-GRP").as_deref(),
            Some("Star.Voyage.S02E04.1080p.BluRay.x264-GRP")
        );
        assert_eq!(
            renamed(&idx, "Star.Voyage.II.Season.2.1080p.BluRay.x264-GRP").as_deref(),
            Some("Star.Voyage.Season.2.1080p.BluRay.x264-GRP")
        );
        assert_eq!(renamed(&idx, "[Group] Hoshi no Tabi - 04").as_deref(), Some("[Group] Star Voyage - 04"));
        assert!(idx.item(0).search_titles.iter().any(|t| t == "Star Voyage II"), "still searched for");

        // The number is the series' own, a person typed it, or the *arr gives it for the whole series.
        let own = series(
            "Star Voyage 2",
            vec![alias("Voyage", "imdb", "alternative", None), alias("Voyage 2", "imdb", "alternative", None)],
        );
        assert!(matches!(find(&own, "[Group] Voyage 2 - 04"), Verdict::Rename { .. }));
        for source in ["manual", "arr"] {
            let idx = series("Star Voyage", vec![alias("Star Voyage II", source, "alternative", None)]);
            assert!(matches!(find(&idx, "[Group] Star Voyage II - 04"), Verdict::Rename { .. }), "{source}");
        }
        // A film's number is part of its name.
        let film = TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "Star Voyage: Wrath",
            Some(1994),
            vec![
                alias("Star Voyage", "imdb", "alternative", None),
                alias("Star Voyage II", "imdb", "alternative", None),
            ],
        )])
        .finish();
        assert!(matches!(find(&film, "Star.Voyage.II.1994.1080p"), Verdict::Rename { .. }));
    }

    #[test]
    fn blocked_aliases_and_generic_words_are_not_indexed() {
        let mut a = alias("Der Pate", "imdb", "official", Some("DE"));
        a.blocked = true;
        let generic = alias("Die", "imdb", "alternative", None);
        let idx =
            TitleIndex::build(vec![media(1, MediaKind::Movie, "The Godfather", Some(1972), vec![a, generic])]).finish();
        assert_eq!(find(&idx, "Der.Pate.1972.German"), Verdict::NoMatch);
        assert_eq!(find(&idx, "Die.1972.German"), Verdict::NoMatch);
        assert!(idx.item(0).search_titles.is_empty());
    }

    #[test]
    fn the_year_the_arr_appends_does_not_stop_a_match() {
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Series,
            "Avatar: The Last Airbender (2024)",
            Some(2024),
            vec![alias("Avatar - Der Herr der Elemente", "imdb", "official", Some("DE"))],
        )])
        .finish();
        let r = "Avatar.Der.Herr.der.Elemente.2024.S01E01.German.DL";
        assert!(matches!(find(&idx, r), Verdict::Rename { .. }), "{:?}", find(&idx, r));
        // Without the year it may be the 2005 show of the same German name: renamed only in a
        // search for the 2024 one.
        let r = "Avatar.Der.Herr.der.Elemente.S01E01.German.DL";
        assert!(matches!(find(&idx, r), Verdict::Skip { why: Why::YearMissing, .. }), "{:?}", find(&idx, r));
        let searched = Ctx { searched: Some(0) };
        let v = idx.find(1, r, searched, &mut Scratch::default());
        assert!(matches!(v, Verdict::Rename { .. }), "{v:?}");
    }

    #[test]
    fn a_namesake_without_the_year_is_not_handed_to_the_item() {
        // This once renamed `Dark.Matter.S01E01` (the 2015 show's name too) from RSS to
        // `Dark.Matter.2024.S01E01`, which Sonarr then matches to the 2024 series.
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Series,
            "Dark Matter (2024)",
            Some(2024),
            vec![alias("Dark Matter", "arr", "alternative", None)],
        )])
        .finish();
        let r = "Dark.Matter.S01E01.1080p.WEB.h264-GRP";
        assert!(matches!(find(&idx, r), Verdict::Skip { item: Some(0), why: Why::YearMissing }), "{:?}", find(&idx, r));
        // With the year the release says which show it is.
        assert!(matches!(find(&idx, "Dark.Matter.2024.S01E01.1080p.WEB.h264-GRP"), Verdict::Own { .. }));
        // A search for the item asked for it: the rename lets Sonarr take it.
        let v = idx.find(1, r, Ctx { searched: Some(0) }, &mut Scratch::default());
        assert_eq!(
            match v {
                Verdict::Rename { item, orig_start, orig_end, .. } => Some(idx.renamed(r, item, orig_start, orig_end)),
                _ => None,
            },
            Some("Dark.Matter.2024.S01E01.1080p.WEB.h264-GRP".into())
        );
        // A movie title has no such year: nothing changes for Radarr.
        let movies = TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "The Godfather",
            Some(1972),
            vec![alias("Der Pate", "imdb", "official", None)],
        )])
        .finish();
        assert!(matches!(find(&movies, "Der.Pate.German.DL.1080p"), Verdict::Rename { .. }));
    }

    #[test]
    fn instances_do_not_see_each_others_libraries() {
        let mut m =
            media(1, MediaKind::Movie, "The Godfather", Some(1972), vec![alias("Der Pate", "imdb", "official", None)]);
        m.instance_id = 2;
        let idx = TitleIndex::build(vec![m]).finish();
        assert_eq!(find(&idx, "Der.Pate.1972.German"), Verdict::NoMatch);
        assert!(matches!(
            idx.find(2, "Der.Pate.1972.German", Ctx::default(), &mut Scratch::default()),
            Verdict::Rename { .. }
        ));
    }

    #[test]
    fn search_titles_are_ranked_and_exclude_the_expected_and_original_titles() {
        let idx = TitleIndex::build(vec![media(
            1,
            MediaKind::Movie,
            "The Godfather",
            Some(1972),
            vec![
                alias("The Godfather", "imdb", "original", None),
                alias("Pate, Der", "arr", "alternative", None),
                alias("Der Pate", "imdb", "official", Some("DE")),
                alias("Der Pate", "wikidata", "official", None),
            ],
        )])
        .finish();
        assert_eq!(idx.item(0).search_titles, vec!["Der Pate".to_owned(), "Pate, Der".to_owned()]);
    }

    #[test]
    fn text_queries_resolve_to_one_item() {
        let idx = lib();
        let mut sc = Scratch::default();
        assert_eq!(idx.resolve_text(1, "Der Pate", &mut sc), idx.by_external_id(1, IdKind::Tvdb, 10));
        assert_eq!(idx.resolve_text(1, "Dune 2021", &mut sc), idx.by_external_id(1, IdKind::Tvdb, 40));
        assert_eq!(idx.resolve_text(1, "Dune", &mut sc), None, "two Dunes");
        assert_eq!(idx.resolve_text(1, "Der Pate Teil II", &mut sc), None, "more than the title");
    }

    #[test]
    fn a_text_search_names_its_item_for_sure_only_when_every_reading_agrees() {
        let idx = lib();
        let mut sc = Scratch::default();
        let mut sure = |q: &str| idx.resolve_text_sure(1, q, &mut sc).map(|i| idx.item(i).media_id);
        // A series: the title or an alias, its year, an episode number, or both.
        for q in ["Frieren", "frieren 05", "Frieren 2023", "Frieren 2023 12", "Frieren 1105", "Star Trek Picard 03"] {
            let want = if q.starts_with("Star") { 3 } else { 8 };
            assert_eq!(sure(q), Some(want), "{q}");
        }
        // A movie has no episodes, and a year must be the item's own.
        assert_eq!((sure("Der Pate"), sure("Der Pate 1972"), sure("Dune 2021")), (Some(1), Some(1), Some(4)));
        for q in ["Der Pate 05", "Der Pate 1990", "Frieren 1999", "Frieren 1999 05", "Dune 2021 03"] {
            assert_eq!(sure(q), None, "{q}");
        }
        // Two Dunes without a year, more than a number behind the title, an unknown title.
        for q in ["Dune", "Der Pate Teil II", "Frieren 05 06", "Frieren The Journey", "Unknown 05"] {
            assert_eq!(sure(q), None, "{q}");
        }
        assert_eq!(idx.resolve_text_sure(2, "Frieren", &mut Scratch::default()), None, "another instance");

        // A title that ends in a number, beside one that is its beginning: either could be meant.
        let two = TitleIndex::build(vec![
            media(1, MediaKind::Series, "Area", Some(2001), vec![]),
            media(2, MediaKind::Series, "Area 88", Some(2004), vec![]),
        ])
        .finish();
        assert_eq!(two.resolve_text_sure(1, "Area 88", &mut sc), None);
        assert_eq!(two.resolve_text_sure(1, "Area 88 03", &mut sc), Some(1), "only the longer title fits");
        assert_eq!(two.resolve_text_sure(1, "Area 05", &mut sc), Some(0));
    }

    #[test]
    fn a_release_names_its_item_for_sure_only_when_nothing_else_could_be_meant() {
        let sure = |idx: &TitleIndex, release: &str| {
            idx.sure(1, release, &mut Scratch::default()).map(|i| idx.item(i).media_id)
        };
        let idx = lib();
        for (release, id) in [
            ("The.Godfather.1972.1080p.BluRay.x264-GRP", 1),
            ("The.Godfather.1973.1080p.BluRay.x264-GRP", 1),
            ("The.Godfather.German.AC3.1972.DVDRip.x264-GRP", 1),
            ("Dune.2021.1080p.BluRay.x264-GRP", 4),
            ("Dune.1984.1080p.BluRay.x264-GRP", 5),
            ("Star.Trek.S01E01.1080p.WEB.h264-GRP", 2),
            ("Star.Trek.Picard.S01E01.1080p.WEB.h264-GRP", 3),
            ("[Group] Star Trek Picard - 05 [1080p]", 3),
        ] {
            assert_eq!(sure(&idx, release), Some(id), "{release}");
        }
        for release in [
            // A film without its year, or with another one's.
            "The.Godfather.1080p.BluRay.x264-GRP",
            "The.Godfather.1990.1080p.BluRay.x264-GRP",
            "Dune.1080p.BluRay.x264-GRP",
            // Not the *arr's own title, more than the title, no title of the library.
            "Der.Pate.1972.German.1080p.BluRay.x264-GRP",
            "The.Godfather.Part.II.1974.1080p.BluRay.x264-GRP",
            "Star.Trek.Discovery.S01E01.1080p.WEB.h264-GRP",
            "Star.Trek.2009.S01E01.1080p.WEB.h264-GRP",
            "Unknown.Film.2020.1080p.BluRay.x264-GRP",
            "",
        ] {
            assert_eq!(sure(&idx, release), None, "{release}");
        }
        assert_eq!(idx.sure(2, "Dune.2021.1080p", &mut Scratch::default()), None, "another instance");
    }

    #[test]
    fn a_release_two_items_could_mean_names_none_for_sure() {
        let sure = |idx: &TitleIndex, release: &str| {
            idx.sure(1, release, &mut Scratch::default()).map(|i| idx.item(i).media_id)
        };
        // Episode 88 of one series, or the title of the other.
        let area = TitleIndex::build(vec![
            media(1, MediaKind::Series, "Area", Some(2001), vec![]),
            media(2, MediaKind::Series, "Area 88", Some(2004), vec![]),
        ])
        .finish();
        for release in ["[Group] Area - 88 [1080p]", "Area.88.1080p.WEB.h264-GRP", "Area.88.S01E01.1080p.WEB.h264-GRP"]
        {
            assert_eq!(sure(&area, release), None, "{release}");
        }
        assert_eq!(sure(&area, "Area.S01E01.1080p.WEB.h264-GRP"), Some(1));

        // Another item's title for one season, or one a person blocked: no release is renamed from
        // them, but the *arr knows its item by them.
        let titled = |change: fn(&mut AliasInput)| {
            let mut other = alias("Voyage Go", "arr", "alternative", None);
            change(&mut other);
            TitleIndex::build(vec![
                media(1, MediaKind::Series, "Voyage Go", Some(2010), vec![]),
                media(2, MediaKind::Series, "Voyage", Some(2015), vec![other]),
            ])
            .finish()
        };
        let release = "Voyage.Go.S01E01.1080p.WEB.h264-GRP";
        for idx in [titled(|a| a.season_bound = true), titled(|a| a.blocked = true)] {
            assert!(matches!(find(&idx, release), Verdict::Own { item: 0 }));
            assert_eq!(sure(&idx, release), None);
            assert_eq!(sure(&idx, "Voyage.S01E01.1080p.WEB.h264-GRP"), Some(2));
        }

        // Another film's title in a language nobody asked for, of the same year.
        let mut other = media(2, MediaKind::Movie, "Das Andere", Some(2020), vec![]);
        other.left_out = vec!["The Same".into()];
        let idx = TitleIndex::build(vec![media(1, MediaKind::Movie, "The Same", Some(2020), vec![]), other]).finish();
        assert!(matches!(find(&idx, "The.Same.2020.1080p.WEB.h264-GRP"), Verdict::Own { item: 0 }));
        assert_eq!(sure(&idx, "The.Same.2020.1080p.WEB.h264-GRP"), None);

        // A title too long to be a key starts like the short one.
        let long = "Dark Season of the Very Long Name That Never Seems to End at All";
        let idx = TitleIndex::build(vec![
            media(1, MediaKind::Series, "Dark", Some(2017), vec![]),
            media(2, MediaKind::Series, long, Some(2020), vec![]),
        ])
        .finish();
        let release = format!("{}.S01E01.1080p.WEB.h264-GRP", long.replace(' ', "."));
        assert!(matches!(find(&idx, &release), Verdict::Own { item: 0 }));
        assert_eq!(sure(&idx, &release), None);
        assert_eq!(sure(&idx, "Dark.S01E01.1080p.WEB.h264-GRP"), Some(1));
    }

    /// The *arr deletes a full stop from the title it searches by: `2.0` arrives as `20`, while a
    /// release keeps the break. Such a title never resolved, so its text searches were judged
    /// without their item.
    #[test]
    fn a_text_search_reads_a_dotted_title_the_way_the_arr_writes_it() {
        let idx = TitleIndex::build(vec![
            media(
                1,
                MediaKind::Series,
                "#ORBIT2.0 GARDEN PROJECT",
                Some(2025),
                vec![alias("Orbit 2.0: Niwa no Keikaku", "arr", "alternative", None)],
            ),
            media(2, MediaKind::Series, "Agents of T.E.S.T.", Some(2013), vec![]),
        ])
        .finish();
        let mut sc = Scratch::default();
        let mut sure = |q: &str| idx.resolve_text_sure(1, q, &mut sc);
        for q in ["orbit20 garden project 12", "orbit 20 niwa no keikaku 03", "Orbit2.0 Garden Project 12"] {
            assert_eq!(sure(q), Some(0), "{q}");
        }
        assert_eq!((sure("agents of test"), sure("Agents of T.E.S.T. 2013")), (Some(1), Some(1)));
        // A release spelled either way is that item's.
        for release in
            ["Orbit20.Garden.Project.S01E03.1080p.WEB.h264-GRP", "Orbit2.0.Garden.Project.S01E03.1080p.WEB-GRP"]
        {
            let found = idx.find(1, release, Ctx::default(), &mut sc);
            assert!(
                matches!(found, Verdict::Own { item: 0 } | Verdict::Rename { item: 0, .. }),
                "{release}: {found:?}"
            );
        }
    }

    #[test]
    fn boundaries() {
        for t in [
            "2021",
            "s01",
            "s01e02",
            "s01e02e03",
            "1x02",
            "e105",
            "1080p",
            "720p",
            "2160p",
            "480i",
            "german",
            "dl",
            "4k",
            "bluray",
        ] {
            assert!(is_boundary(t), "{t}");
        }
        for t in ["rache", "remake", "s", "sx", "x", "1080", "12345p", "s12345", "the"] {
            assert!(!is_boundary(t), "{t}");
        }
    }

    #[test]
    fn empty_library_and_odd_names_are_safe() {
        let idx = TitleIndex::default().finish();
        assert_eq!(find(&idx, "Der.Pate.1972"), Verdict::NoMatch);
        let idx = lib();
        for r in ["", "...", "-", "ä", &"x ".repeat(5000), "\0\u{202e}Der Pate"] {
            let _ = find(&idx, r);
        }
    }
}
