//! One normaliser for aliases (at index build) and release names (per request), so both sides
//! agree (docs/specs/language-titles.md §6.3). No regex: one pass over the characters.
//!
//! A title becomes lower-case tokens joined by single spaces. `ä ö ü ß å ø` survive (the variants of
//! [`variants`] decide how they are spelled); other accents are folded to the base letter.

/// Most tokens a key or a release prefix may have. Longer aliases are not indexed.
pub const MAX_TOKENS: usize = 12;
/// Tokens looked at in a release name; the title is always at the front.
const MAX_RELEASE_TOKENS: usize = 40;
/// Words a long name is told by: a release that starts with this many of them names it, however
/// it goes on (see [`long_name_head`]).
pub const LONG_NAME_WORDS: usize = 8;

/// Reusable buffers for [`tokenize`]: one per request thread, so the hot path does not allocate.
#[derive(Default)]
pub struct Scratch {
    /// The normalised title, tokens separated by one space.
    pub norm: String,
    /// Per token: end offset in `norm`, end offset in the original string.
    pub ends: Vec<(u32, u32)>,
}

impl Scratch {
    /// The first `k` tokens of the last [`tokenize`] call, as the key they would be indexed under.
    pub fn prefix(&self, k: usize) -> &str {
        &self.norm[..self.ends[k - 1].0 as usize]
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Token `i` (0-based).
    pub fn token(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1].0 as usize + 1 };
        &self.norm[start..self.ends[i].0 as usize]
    }

    /// Where token `i` ends in the original string.
    pub fn orig_end(&self, i: usize) -> usize {
        self.ends[i].1 as usize
    }
}

/// The plain letters of an accented lower-case letter, if it has any. The letters of
/// [`has_two_spellings`] are not here: how they are spelled is up to [`variants`].
pub(crate) fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ'
        | 'ẵ' | 'ặ' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => {
            "e"
        }
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ỉ' | 'ị' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ớ' | 'ờ'
        | 'ở' | 'ỡ' | 'ợ' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'þ' => "th",
        'ù' | 'ú' | 'û' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => {
            "u"
        }
        'ý' | 'ÿ' | 'ŷ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ё' => "е",
        'ά' => "α",
        'έ' => "ε",
        'ή' => "η",
        'ί' | 'ϊ' | 'ΐ' => "ι",
        'ό' => "ο",
        'ύ' | 'ϋ' | 'ΰ' => "υ",
        'ώ' => "ω",
        _ => return None,
    })
}

/// Fold one character to its normalised form, appended to `out`. `false` means "separator".
fn fold(c: char, out: &mut String) -> bool {
    if c.is_ascii_alphanumeric() {
        out.push(c.to_ascii_lowercase());
        return true;
    }
    if c.is_ascii() {
        return false;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    match plain(lower) {
        Some(p) => out.push_str(p),
        None if lower.is_alphanumeric() => out.push(lower),
        None => return false,
    }
    true
}

pub(crate) fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’' | '‘' | '`' | '´' | 'ʼ')
}

/// A combining accent: a title in decomposed form must read like the same title composed.
pub(crate) fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

/// Tokenise `s` into `scratch`. Apostrophes vanish, `&` is the token `and`, every other
/// non-alphanumeric character separates tokens. At most `limit` tokens are produced.
fn tokenize_limited(s: &str, scratch: &mut Scratch, limit: usize) {
    scratch.norm.clear();
    scratch.ends.clear();
    let mut in_token = false;
    let mut last_alnum_end = 0usize;
    fn close(scratch: &mut Scratch, orig_end: usize) {
        scratch.ends.push((scratch.norm.len() as u32, orig_end as u32));
    }
    for (i, c) in s.char_indices() {
        if scratch.ends.len() >= limit {
            break;
        }
        if is_apostrophe(c) || is_mark(c) {
            continue;
        }
        if c == '&' {
            if in_token {
                close(scratch, last_alnum_end);
                in_token = false;
            }
            if !scratch.norm.is_empty() {
                scratch.norm.push(' ');
            }
            scratch.norm.push_str("and");
            close(scratch, i + 1);
            continue;
        }
        let before = scratch.norm.len();
        if !in_token && !scratch.norm.is_empty() {
            scratch.norm.push(' ');
        }
        if fold(c, &mut scratch.norm) {
            in_token = true;
            last_alnum_end = i + c.len_utf8();
        } else {
            scratch.norm.truncate(before);
            if in_token {
                close(scratch, last_alnum_end);
                in_token = false;
            }
        }
    }
    if in_token && scratch.ends.len() < limit {
        close(scratch, last_alnum_end);
    }
    // A token cut off by the limit leaves a dangling partial token in `norm`.
    scratch.norm.truncate(scratch.ends.last().map_or(0, |e| e.0 as usize));
}

/// Tokenise a release name (the first [`MAX_RELEASE_TOKENS`] tokens).
pub fn tokenize(s: &str, scratch: &mut Scratch) {
    tokenize_limited(s, scratch, MAX_RELEASE_TOKENS);
}

/// The normalised form of an alias: tokens joined by one space. `None` when it has no tokens or
/// more than [`MAX_TOKENS`].
pub fn normalize(s: &str) -> Option<String> {
    let mut sc = Scratch::default();
    tokenize_limited(s, &mut sc, MAX_TOKENS + 1);
    (!sc.is_empty() && sc.len() <= MAX_TOKENS).then_some(sc.norm)
}

/// The normalised form of a name a release is compared with, however long: an index key stops at
/// [`MAX_TOKENS`], but a title of thirteen words or more is still the title its releases carry
/// ("The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning"). Only the words a
/// release name is read for are kept. `None` when it has no tokens.
pub fn normalize_name(s: &str) -> Option<String> {
    let mut sc = Scratch::default();
    tokenize_limited(s, &mut sc, MAX_RELEASE_TOKENS);
    (!sc.is_empty()).then_some(sc.norm)
}

/// The normalised name as Sonarr and Radarr write it into a text search, when its words differ
/// from [`normalize`]'s: they delete a full stop, where a release name has a break. One between two
/// letters or digits joins them: `Orbit2.0 Garden` is searched as `orbit20 garden`, `S.H.I.E.L.D.`
/// as `shield`. `None` for a name without such a stop, or with nothing left.
pub fn searched_form(s: &str) -> Option<String> {
    let chars: Vec<char> = s.chars().collect();
    let joins = |i: usize| {
        chars[i] == '.'
            && i > 0
            && chars[i - 1].is_alphanumeric()
            && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric())
    };
    if !(0..chars.len()).any(joins) {
        return None;
    }
    let joined: String = (0..chars.len()).filter(|i| !joins(*i)).map(|i| chars[i]).collect();
    normalize(&joined)
}

/// The first [`LONG_NAME_WORDS`] words of a name that has more of them. Releases cut a long name
/// short, or lose a letter of it on the way (`…for.My.Clever.Fianc.2026.S01E01` for "… for My
/// Clever Fiancé"), and that many words in a row are no other title's.
pub fn long_name_head(norm: &str) -> Option<&str> {
    norm.match_indices(' ').nth(LONG_NAME_WORDS - 1).map(|(end, _)| &norm[..end])
}

/// `ä→ae ö→oe ü→ue ß→ss å→aa ø→oe`.
pub fn transliterate(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            'ä' => o.push_str("ae"),
            'ö' | 'ø' => o.push_str("oe"),
            'ü' => o.push_str("ue"),
            'ß' => o.push_str("ss"),
            'å' => o.push_str("aa"),
            c => o.push(c),
        }
    }
    o
}

/// `ä→a ö→o ü→u ß→ss å→a ø→o`: the marks dropped.
pub fn drop_dots(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ä' | 'å' => o.push('a'),
            'ö' | 'ø' => o.push('o'),
            'ü' => o.push('u'),
            'ß' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

/// The letters of [`has_two_spellings`] deleted: some indexers strip everything outside ASCII from
/// a name, and `Märchen Mädchen` arrives as `Mrchen Mdchen`. `None` where that leaves too little to
/// tell a title by: a word gone whole (`Öl`), or under six letters in all (`Über` → `ber`).
pub fn drop_letters(s: &str) -> Option<String> {
    let o: String = s.chars().filter(|c| !matches!(c, 'ä' | 'ö' | 'ü' | 'ß' | 'å' | 'ø')).collect();
    let whole = !o.is_empty() && o.split(' ').all(|t| !t.is_empty());
    (whole && o.chars().filter(|c| *c != ' ').count() >= 6).then_some(o)
}

/// Whether `s` has a letter releases spell in two ways: `Ärzte` is `Aerzte` or `Arzte`, `Søren` is
/// `Soeren` or `Soren`. An `é` or `ñ` only ever loses its accent.
pub fn has_two_spellings(s: &str) -> bool {
    s.chars().any(|c| matches!(c, 'ä' | 'ö' | 'ü' | 'ß' | 'å' | 'ø' | 'Ä' | 'Ö' | 'Ü' | 'ẞ' | 'Å' | 'Ø'))
}

/// Like [`transliterate`], for text that keeps its case (`Ärzte` → `Aerzte`): a search term.
pub fn transliterate_cased(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            'ä' => o.push_str("ae"),
            'ö' | 'ø' => o.push_str("oe"),
            'ü' => o.push_str("ue"),
            'å' => o.push_str("aa"),
            'Ä' => o.push_str("Ae"),
            'Ö' | 'Ø' => o.push_str("Oe"),
            'Ü' => o.push_str("Ue"),
            'Å' => o.push_str("Aa"),
            'ß' | 'ẞ' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

/// Like [`drop_dots`], for text that keeps its case (`Ärzte` → `Arzte`).
pub fn drop_dots_cased(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ä' | 'å' => o.push('a'),
            'ö' | 'ø' => o.push('o'),
            'ü' => o.push('u'),
            'Ä' | 'Å' => o.push('A'),
            'Ö' | 'Ø' => o.push('O'),
            'Ü' => o.push('U'),
            'ß' | 'ẞ' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

/// `Amélie` → `Amelie`, `Niño` → `Nino`: the accents gone, the case kept. A search term, because
/// an indexer's text search does not fold accents the way [`normalize`] does.
pub fn plain_cased(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        match plain(lower) {
            Some(p) if lower != c => {
                let mut letters = p.chars();
                o.extend(letters.next().into_iter().flat_map(char::to_uppercase));
                o.push_str(letters.as_str());
            }
            Some(p) => o.push_str(p),
            None => o.push(c),
        }
    }
    o
}

/// Leading articles of the languages titles are kept in: a release may drop or add one.
pub const ARTICLES: &[&str] = &[
    "the", "a", "an", "der", "die", "das", "ein", "eine", "le", "la", "les", "un", "une", "el", "los", "las", "una",
    "il", "lo", "gli", "uno", "o", "os", "as", "um", "uma", "de", "het", "een", "en", "ett", "et", "den", "det",
];
/// "and" in other languages. `&` is always the token `and`, whatever language the title is in.
const AND_WORDS: &[&str] = &["und", "et", "y", "e", "en", "i", "och", "og", "ja", "ve"];
const COUNTRY_TAILS: [&str; 3] = [" de", " germany", " german"];

fn is_year(t: &str) -> bool {
    t.len() == 4 && (t.starts_with("19") || t.starts_with("20")) && t.bytes().all(|b| b.is_ascii_digit()) && t <= "2030"
}

/// Every key an alias is indexed under (spec §6.2), de-duplicated, each within [`MAX_TOKENS`].
/// `norm` is the output of [`normalize`]; `expected_year` is the year the *arr's own title ends
/// with, if it does ("Avatar (2024)"), which an alias often lacks.
pub fn variants(norm: &str, expected_year: Option<&str>) -> Vec<String> {
    let mut out = spellings(norm, expected_year);
    out.retain(|k| k.split(' ').count() <= MAX_TOKENS);
    out
}

/// Every way a name is spelled in a release: [`variants`] without the length an index key is held
/// to. `norm` is the output of [`normalize`] or [`normalize_name`].
pub fn spellings(norm: &str, expected_year: Option<&str>) -> Vec<String> {
    let mut bases = vec![norm.to_owned()];
    // "good luck guys de" / "... germany" is also released without the country.
    for tail in COUNTRY_TAILS {
        if let Some(head) = norm.strip_suffix(tail).filter(|h| h.contains(' ')) {
            bases.push(head.to_owned());
        }
    }
    // The title with the year the *arr appends.
    if let Some(y) = expected_year.filter(|y| !norm.split(' ').any(|t| t == *y)) {
        let with_year = format!("{norm} {y}");
        bases.push(with_year);
    }
    // "und", "et", "y" … → "and", and "and" → "und": German releases translate it.
    for b in bases.clone() {
        let tokens: Vec<&str> = b.split(' ').collect();
        if tokens.iter().any(|t| AND_WORDS.contains(t)) {
            let joined: Vec<&str> = tokens.iter().map(|t| if AND_WORDS.contains(t) { "and" } else { t }).collect();
            bases.push(joined.join(" "));
        }
        if tokens.contains(&"and") {
            bases.push(tokens.iter().map(|t| if *t == "and" { "und" } else { t }).collect::<Vec<_>>().join(" "));
        }
    }
    // Leading article dropped, only when something meaningful is left.
    for b in bases.clone() {
        for art in ARTICLES {
            let rest = b.strip_prefix(art).and_then(|r| r.strip_prefix(' '));
            if let Some(rest) = rest.filter(|r| r.contains(' ') || r.len() >= 8) {
                bases.push(rest.to_owned());
            }
        }
    }
    let mut out = Vec::with_capacity(bases.len() * 3);
    for b in bases {
        out.push(b.clone());
        if has_two_spellings(&b) {
            out.push(transliterate(&b));
            out.push(drop_dots(&b));
            out.extend(drop_letters(&b));
        }
    }
    out.retain(|k| !k.is_empty());
    out.sort();
    out.dedup();
    out
}

/// The year the *arr's title ends with, e.g. `avatar the last airbender 2024` → `2024`.
pub fn trailing_year(norm: &str) -> Option<&str> {
    let (head, tail) = norm.rsplit_once(' ')?;
    (is_year(tail) && !head.is_empty()).then_some(tail)
}

/// Single words that are never an alias on their own, and titles that say nothing. Anything under
/// four letters needs no entry: [`usable`] refuses it anyway.
const STOPWORDS: &[&str] = &[
    "der",
    "die",
    "das",
    "und",
    "the",
    "and",
    "film",
    "filme",
    "movie",
    "show",
    "serie",
    "series",
    "staffel",
    "season",
    "german",
    "deutsch",
    "der film",
    "the movie",
    "ein",
    "eine",
    "mit",
    "von",
    "ohne",
    "teil",
    "with",
    "from",
    "dans",
    "avec",
    "pour",
    "sans",
    "para",
    "como",
    "pelicula",
    "peliculas",
    "filmi",
    "serien",
    "episode",
    "episodio",
    "saison",
    "partie",
    "temporada",
    "parte",
    "stagione",
    "sezon",
    "seizoen",
    "english",
    "french",
    "francais",
    "spanish",
    "espanol",
    "castellano",
    "italian",
    "italiano",
    "portuguese",
    "portugues",
    "polish",
    "polski",
    "russian",
    "le film",
    "la pelicula",
    "el film",
    "il film",
    "o filme",
    "the series",
];

/// Whether `norm` is specific enough to be an alias: ≥ 4 characters (spaces excluded) or ≥ 2
/// tokens, and not a stop word (spec §5.5, §6.5).
pub fn usable(norm: &str) -> bool {
    let tokens = norm.split(' ').count();
    let letters = norm.chars().filter(|c| *c != ' ').count();
    (tokens >= 2 || letters >= 4) && !STOPWORDS.contains(&norm)
}

/// The name to give a renamed release: the *arr's title as a release would spell it, with `sep`
/// between words. Punctuation the *arr ignores when it parses (`:`, `?`, quotes) is dropped.
pub fn release_form(expected: &str, sep: char) -> String {
    let mut out = String::with_capacity(expected.len());
    let mut pending_sep = false;
    for c in expected.chars() {
        if is_apostrophe(c) || is_mark(c) {
            continue;
        }
        if c.is_alphanumeric() || c == '-' {
            if pending_sep && !out.is_empty() {
                out.push(sep);
            }
            pending_sep = false;
            out.push(c);
        } else if c == '&' {
            if !out.is_empty() {
                out.push(sep);
            }
            out.push_str("and");
            pending_sep = true;
        } else {
            pending_sep = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(s: &str) -> String {
        normalize(s).unwrap()
    }

    #[test]
    fn tokens_ignore_case_separators_and_apostrophes() {
        assert_eq!(norm("Der.Pate_1972"), "der pate 1972");
        assert_eq!(norm("  Mario Puzo's   Der-Pate "), "mario puzos der pate");
        assert_eq!(norm("Marvel’s Agents of S.H.I.E.L.D."), "marvels agents of s h i e l d");
        assert_eq!(norm("Tom & Jerry"), "tom and jerry");
        assert_eq!(norm("Pokémon: Der Film"), "pokemon der film");
        assert_eq!(norm("FÜR IMMER KIOSK"), "für immer kiosk");
        assert_eq!(norm("Straße"), "straße");
        assert!(normalize("...").is_none());
        assert!(normalize(&"a ".repeat(MAX_TOKENS + 1)).is_none());
    }

    #[test]
    fn a_long_name_is_kept_for_comparing_but_not_as_a_key() {
        let long = "The Baker's Son Says He Will Not Stay, Yet Bakes Me Bread Every Single Morning";
        assert!(normalize(long).is_none(), "fifteen words: no index key");
        let name = normalize_name(long).unwrap();
        assert_eq!(name, "the bakers son says he will not stay yet bakes me bread every single morning");
        assert!(variants(&name, None).is_empty());
        let all = spellings(&name, None);
        assert!(all.contains(&name) && all.iter().any(|s| s.starts_with("bakers son says")), "{all:?}");
        // A short name spells the same either way.
        assert_eq!(spellings("die ärzte", None), variants("die ärzte", None));
        assert_eq!(long_name_head(&name), Some("the bakers son says he will not stay"));
        assert_eq!(long_name_head("one two three four five six seven eight"), None, "nothing is left out");
        assert!(normalize_name("...").is_none());
        // Only the words a release name is read for.
        assert_eq!(normalize_name(&"a ".repeat(60)).unwrap().split(' ').count(), MAX_RELEASE_TOKENS);
    }

    #[test]
    fn a_release_name_keeps_its_offsets() {
        let mut sc = Scratch::default();
        let name = "Der.Pate.1972.German.DL.1080p";
        tokenize(name, &mut sc);
        assert_eq!(sc.prefix(2), "der pate");
        assert_eq!(sc.token(2), "1972");
        assert_eq!(&name[..sc.orig_end(1)], "Der.Pate");
        tokenize("Mario Puzo's Der Pate", &mut sc);
        assert_eq!(&"Mario Puzo's Der Pate"[..sc.orig_end(0)], "Mario");
        assert_eq!(sc.prefix(3), "mario puzos der");
        tokenize("Tom & Jerry S01", &mut sc);
        assert_eq!(sc.prefix(3), "tom and jerry");
    }

    #[test]
    fn tokenize_is_bounded() {
        let long = "a ".repeat(500);
        let mut sc = Scratch::default();
        tokenize(&long, &mut sc);
        assert_eq!(sc.len(), MAX_RELEASE_TOKENS);
        assert!(sc.norm.ends_with('a'));
    }

    #[test]
    fn umlaut_variants() {
        let v = variants("für immer kiosk", None);
        assert!(v.contains(&"für immer kiosk".to_owned()));
        assert!(v.contains(&"fuer immer kiosk".to_owned()));
        assert!(v.contains(&"fur immer kiosk".to_owned()));
        let v = variants("die schöne straße", None);
        assert!(v.contains(&"die schoene strasse".to_owned()), "{v:?}");
        assert!(v.contains(&"schöne straße".to_owned()), "article dropped: {v:?}");
    }

    #[test]
    fn article_and_conjunction_and_country_variants() {
        let v = variants("der herr der ringe", None);
        assert!(v.contains(&"herr der ringe".to_owned()));
        let v = variants("tom und jerry", None);
        assert!(v.contains(&"tom and jerry".to_owned()));
        let v = variants("good luck guys germany", None);
        assert!(v.contains(&"good luck guys".to_owned()));
        let v = variants("das boot", None);
        assert!(!v.contains(&"boot".to_owned()), "a lone short word is not left over");
    }

    #[test]
    fn the_year_the_arr_appends_is_added() {
        let v = variants("avatar der herr der elemente", Some("2024"));
        assert!(v.contains(&"avatar der herr der elemente 2024".to_owned()));
        let v = variants("avatar 2024", Some("2024"));
        assert_eq!(v.iter().filter(|k| k.as_str() == "avatar 2024").count(), 1);
        assert_eq!(trailing_year("avatar the last airbender 2024"), Some("2024"));
        assert_eq!(trailing_year("2024"), None);
        assert_eq!(trailing_year("blade runner 2049"), None, "2049 is not a plausible year here");
    }

    #[test]
    fn usable_aliases() {
        assert!(usable("dark"));
        assert!(usable("up and away"));
        assert!(!usable("up"));
    }

    #[test]
    fn short_and_generic_aliases_are_rejected() {
        assert!(!usable("die"));
        assert!(!usable("der film"));
        assert!(!usable("ab"));
        assert!(usable("ab c"));
    }

    #[test]
    fn release_form_follows_the_separator() {
        assert_eq!(release_form("Star Trek: Picard", '.'), "Star.Trek.Picard");
        assert_eq!(release_form("The Godfather", ' '), "The Godfather");
        assert_eq!(release_form("Marvel's Agents of S.H.I.E.L.D.", '.'), "Marvels.Agents.of.S.H.I.E.L.D");
        assert_eq!(release_form("Tom & Jerry", '_'), "Tom_and_Jerry");
        assert_eq!(release_form("Spider-Man", '.'), "Spider-Man");
        assert_eq!(release_form("Düsseldorf?", '.'), "Düsseldorf");
    }

    #[test]
    fn letters_of_every_latin_alphabet_lose_their_accents() {
        for (accented, plain) in [
            ("Amélie", "amelie"),
            ("Niño", "nino"),
            ("ÉTÉ ÀÇÑ", "ete acn"),
            ("Ağustos", "agustos"),
            ("Șoferul", "soferul"),
            ("Phở Việt", "pho viet"),
            ("Ąę", "ae"),
            ("Þór", "thor"),
            ("Ёлки", "елки"),
            ("Ο Νονός", "ο νονος"),
            ("Ame\u{301}lie", "amelie"),
        ] {
            assert_eq!(norm(accented), plain, "{accented}");
        }
    }

    #[test]
    fn a_name_an_indexer_stripped_of_its_umlauts_is_a_variant() {
        let v = variants("märchen mädchen", None);
        assert!(v.contains(&"mrchen mdchen".to_owned()), "{v:?}");
        assert!(variants("die schöne straße", None).contains(&"die schne strae".to_owned()));
        // Too little is left to tell a title by.
        assert_eq!(drop_letters("über"), None);
        assert_eq!(drop_letters("öl ä"), None);
        assert_eq!(drop_letters("für ü"), None);
        assert!(!variants("über", None).contains(&"ber".to_owned()));
        // Nothing to drop: no variant is added.
        assert_eq!(variants("dark", None), vec!["dark".to_owned()]);
    }

    #[test]
    fn nordic_letters_have_both_spellings() {
        let v = variants("søren og åse", None);
        for k in ["søren og åse", "soeren og aase", "soren og ase", "soeren and aase", "soren and ase"] {
            assert!(v.contains(&k.to_owned()), "{k}: {v:?}");
        }
    }

    #[test]
    fn an_umlaut_survives_as_it_always_did() {
        assert_eq!(norm("Mädchen Für Größe"), "mädchen für größe");
        assert_eq!(norm("STRASSE ẞ"), "strasse ß");
    }

    #[test]
    fn leading_articles_of_other_languages_are_dropped() {
        for (title, key) in [
            ("la casa de papel", "casa de papel"),
            ("le fabuleux destin", "fabuleux destin"),
            ("el laberinto del fauno", "laberinto del fauno"),
            ("il buono il brutto il cattivo", "buono il brutto il cattivo"),
            ("o poderoso chefao", "poderoso chefao"),
            ("de kleine zeemeermin", "kleine zeemeermin"),
            ("les miserables", "miserables"),
        ] {
            assert!(variants(title, None).contains(&key.to_owned()), "{title}");
        }
        assert!(!variants("la haine", None).contains(&"haine".to_owned()), "a lone short word is not left over");
    }

    #[test]
    fn and_in_any_language_matches_the_ampersand() {
        for title in ["tom et jerry", "tom y jerry", "tom e jerry", "tom en jerry", "tom och jerry", "tom og jerry"] {
            assert!(variants(title, None).contains(&"tom and jerry".to_owned()), "{title}");
        }
        assert!(variants("tom and jerry", None).contains(&"tom und jerry".to_owned()));
    }

    #[test]
    fn generic_words_of_other_languages_are_no_alias() {
        for w in ["saison", "temporada", "stagione", "pelicula", "french", "espanol", "le film", "la pelicula"] {
            assert!(!usable(w), "{w}");
        }
        assert!(usable("amelie"));
    }

    #[test]
    fn search_terms_lose_their_accents_and_keep_their_case() {
        assert_eq!(plain_cased("Amélie"), "Amelie");
        assert_eq!(plain_cased("Niño"), "Nino");
        assert_eq!(plain_cased("ÉTÉ"), "ETE");
        assert_eq!(plain_cased("Œuvre"), "Oeuvre");
        assert_eq!(plain_cased("Der Pate"), "Der Pate");
        assert_eq!(plain_cased("千と千尋"), "千と千尋");
    }

    #[test]
    fn dotless_and_transliterated_spellings() {
        assert_eq!(transliterate("schön größer"), "schoen groesser");
        assert_eq!(drop_dots("schön größer"), "schon grosser");
        assert!(has_two_spellings("ß") && !has_two_spellings("ae"));
    }
}
