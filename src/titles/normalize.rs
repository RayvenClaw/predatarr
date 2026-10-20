//! One normaliser for aliases (at index build) and release names (per request), so both sides
//! agree (docs/specs/language-titles.md §6.3). No regex: one pass over the characters.
//!
//! A title becomes lower-case tokens joined by single spaces. `ä ö ü ß` survive (the variants of
//! [`variants`] decide how they are spelled); other accents are folded to the base letter.

/// Most tokens a key or a release prefix may have. Longer aliases are not indexed.
pub const MAX_TOKENS: usize = 12;
/// Tokens looked at in a release name; the title is always at the front.
const MAX_RELEASE_TOKENS: usize = 40;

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

/// Fold one character to its normalised form, appended to `out`. `None` means "separator".
fn fold(c: char, out: &mut String) -> bool {
    if c.is_ascii_alphanumeric() {
        out.push(c.to_ascii_lowercase());
        return true;
    }
    if c.is_ascii() {
        return false;
    }
    match c {
        'ä' | 'Ä' => out.push('ä'),
        'ö' | 'Ö' => out.push('ö'),
        'ü' | 'Ü' => out.push('ü'),
        'ß' | 'ẞ' => out.push('ß'),
        'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã' | 'Å' | 'Ā' => {
            out.push('a')
        }
        'æ' | 'Æ' => out.push_str("ae"),
        'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => out.push('c'),
        'ď' | 'đ' | 'Ď' | 'Đ' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ě' => {
            out.push('e')
        }
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'İ' => out.push('i'),
        'ł' | 'Ł' => out.push('l'),
        'ñ' | 'ń' | 'ň' | 'Ñ' | 'Ń' | 'Ň' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' | 'Ō' | 'Ő' => {
            out.push('o')
        }
        'œ' | 'Œ' => out.push_str("oe"),
        'ř' | 'Ř' => out.push('r'),
        'ś' | 'š' | 'ş' | 'Ś' | 'Š' | 'Ş' => out.push('s'),
        'ť' | 'ț' | 'Ť' | 'Ț' => out.push('t'),
        'ù' | 'ú' | 'û' | 'ū' | 'ů' | 'ű' | 'Ù' | 'Ú' | 'Û' | 'Ū' | 'Ů' | 'Ű' => out.push('u'),
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => out.push('y'),
        'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => out.push('z'),
        c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
        _ => return false,
    }
    true
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '’' | '‘' | '`' | '´')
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
        if is_apostrophe(c) {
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

/// `ä→ae ö→oe ü→ue ß→ss`.
pub fn transliterate(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            'ä' => o.push_str("ae"),
            'ö' => o.push_str("oe"),
            'ü' => o.push_str("ue"),
            'ß' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

/// `ä→a ö→o ü→u ß→ss`: the dots dropped.
pub fn drop_dots(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ä' => o.push('a'),
            'ö' => o.push('o'),
            'ü' => o.push('u'),
            'ß' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

pub fn has_umlaut(s: &str) -> bool {
    s.chars().any(|c| matches!(c, 'ä' | 'ö' | 'ü' | 'ß' | 'Ä' | 'Ö' | 'Ü' | 'ẞ'))
}

/// Like [`transliterate`], for text that keeps its case (`Ärzte` → `Aerzte`): a search term.
pub fn transliterate_cased(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            'ä' => o.push_str("ae"),
            'ö' => o.push_str("oe"),
            'ü' => o.push_str("ue"),
            'Ä' => o.push_str("Ae"),
            'Ö' => o.push_str("Oe"),
            'Ü' => o.push_str("Ue"),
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
            'ä' => o.push('a'),
            'ö' => o.push('o'),
            'ü' => o.push('u'),
            'Ä' => o.push('A'),
            'Ö' => o.push('O'),
            'Ü' => o.push('U'),
            'ß' | 'ẞ' => o.push_str("ss"),
            c => o.push(c),
        }
    }
    o
}

const ARTICLES: [&str; 6] = ["der ", "die ", "das ", "the ", "a ", "an "];
const COUNTRY_TAILS: [&str; 3] = [" de", " germany", " german"];

fn is_year(t: &str) -> bool {
    t.len() == 4 && (t.starts_with("19") || t.starts_with("20")) && t.bytes().all(|b| b.is_ascii_digit()) && t <= "2030"
}

/// Every key an alias is indexed under (spec §6.2), de-duplicated, each within [`MAX_TOKENS`].
/// `norm` is the output of [`normalize`]; `expected_year` is the year the *arr's own title ends
/// with, if it does ("Avatar (2024)"), which a German alias often lacks.
pub fn variants(norm: &str, expected_year: Option<&str>) -> Vec<String> {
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
    // "und" ⇄ "and".
    for b in bases.clone() {
        if b.split(' ').any(|t| t == "und") {
            bases.push(b.split(' ').map(|t| if t == "und" { "and" } else { t }).collect::<Vec<_>>().join(" "));
        }
        if b.split(' ').any(|t| t == "and") {
            bases.push(b.split(' ').map(|t| if t == "and" { "und" } else { t }).collect::<Vec<_>>().join(" "));
        }
    }
    // Leading article dropped, only when something meaningful is left.
    for b in bases.clone() {
        for art in ARTICLES {
            if let Some(rest) = b.strip_prefix(art).filter(|r| r.contains(' ') || r.len() >= 8) {
                bases.push(rest.to_owned());
            }
        }
    }
    let mut out = Vec::with_capacity(bases.len() * 3);
    for b in bases {
        out.push(b.clone());
        if has_umlaut(&b) {
            out.push(transliterate(&b));
            out.push(drop_dots(&b));
        }
    }
    out.retain(|k| !k.is_empty() && k.split(' ').count() <= MAX_TOKENS);
    out.sort();
    out.dedup();
    out
}

/// The year the *arr's title ends with, e.g. `avatar the last airbender 2024` → `2024`.
pub fn trailing_year(norm: &str) -> Option<&str> {
    let (head, tail) = norm.rsplit_once(' ')?;
    (is_year(tail) && !head.is_empty()).then_some(tail)
}

/// Single words that are never an alias on their own.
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
        if is_apostrophe(c) {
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
    fn dotless_and_transliterated_spellings() {
        assert_eq!(transliterate("schön größer"), "schoen groesser");
        assert_eq!(drop_dots("schön größer"), "schon grosser");
        assert!(has_umlaut("ß") && !has_umlaut("ae"));
    }
}
