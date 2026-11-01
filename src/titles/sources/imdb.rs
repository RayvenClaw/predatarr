//! The IMDb `title.akas` dataset (docs/specs/language-titles.md §5.2): one streaming pass that
//! keeps only the titles of items in the library, in the languages instances ask for. The file is never written to disk
//! and memory is bounded by the library, not by the dataset.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read};

use sha2::{Digest, Sha256};

use crate::db::titles::FoundAlias;
use crate::hex;
use crate::titles::lang::{self, Langs};
use crate::titles::library::clean_title;

/// The one host the dataset is fetched from.
pub const BASE: &str = "https://datasets.imdbws.com";
pub const AKAS_PATH: &str = "/title.akas.tsv.gz";
/// Largest download accepted (the file is ≈ 0.5 GB at the time of writing).
pub const MAX_COMPRESSED: u64 = 2 * 1024 * 1024 * 1024;
/// Most bytes the decompressed stream may yield (a decompression-bomb guard).
pub const MAX_DECOMPRESSED: u64 = 16 * 1024 * 1024 * 1024;
/// A longer line is skipped.
pub const MAX_LINE: usize = 4096;
/// Aliases kept per item and language, best first: a language with many titles leaves the others
/// their room.
const PER_ITEM: usize = 48;
/// Original-language titles kept per item.
const ORIGINALS_PER_ITEM: usize = 3;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("the dataset has no usable header")]
    Header,
    #[error("the dataset is larger than expected")]
    TooLarge,
    #[error("reading the dataset failed")]
    Read,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub found: Vec<FoundAlias>,
    pub lines: u64,
    pub skipped_lines: u64,
}

/// A stable digest of the wanted set and the languages kept, so a pass knows whether the library
/// or the languages changed since.
pub fn wanted_hash(wanted: &HashMap<u64, Vec<i64>>, keep: Langs) -> String {
    let mut ids: Vec<(u64, &Vec<i64>)> = wanted.iter().map(|(k, v)| (*k, v)).collect();
    ids.sort_by_key(|(k, _)| *k);
    let mut h = Sha256::new();
    h.update(keep.bits().to_be_bytes());
    for (imdb, media) in ids {
        h.update(imdb.to_be_bytes());
        let mut m = media.clone();
        m.sort_unstable();
        for id in m {
            h.update(id.to_be_bytes());
        }
    }
    hex::encode(h.finalize())
}

struct Cols {
    title: usize,
    region: usize,
    language: usize,
    types: usize,
    original: usize,
    width: usize,
}

fn header(line: &str) -> Option<Cols> {
    let names: Vec<&str> = line.trim_end().split('\t').collect();
    let at = |n: &str| names.iter().position(|c| *c == n);
    // The id is read before the line is split, so it must be the first column.
    if at("titleId")? != 0 {
        return None;
    }
    Some(Cols {
        title: at("title")?,
        region: at("region")?,
        language: at("language")?,
        types: at("types")?,
        original: at("isOriginalTitle")?,
        width: names.len(),
    })
}

/// `tt0068646` → 68646.
fn tconst(s: &str) -> Option<u64> {
    let d = s.strip_prefix("tt")?;
    (d.len() <= 10 && !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then(|| d.parse().ok()).flatten()
}

fn null(s: &str) -> Option<&str> {
    (s != "\\N" && !s.is_empty()).then_some(s)
}

/// One bounded line: `Some(true)` read, `Some(false)` read but too long (skip it), `None` at the end.
fn read_line(r: &mut impl BufRead, buf: &mut Vec<u8>, total: &mut u64) -> Result<Option<bool>, ParseError> {
    buf.clear();
    let mut too_long = false;
    let mut any = false;
    loop {
        let chunk = r.fill_buf().map_err(|_| ParseError::Read)?;
        if chunk.is_empty() {
            return Ok(any.then_some(!too_long));
        }
        any = true;
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        *total += take as u64;
        if *total > MAX_DECOMPRESSED {
            return Err(ParseError::TooLarge);
        }
        if !too_long {
            if buf.len() + take > MAX_LINE + 1 {
                too_long = true;
                buf.clear();
            } else {
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        r.consume(take);
        if done {
            return Ok(Some(!too_long));
        }
    }
}

struct Row {
    rank: (u16, u8, u16),
    alias: FoundAlias,
}

/// Read the (decompressed) TSV and keep the titles of `wanted` items in the languages of `keep`
/// (every instance's, together). Which of them an instance uses is decided when they are read.
pub fn parse(mut reader: impl BufRead, wanted: &HashMap<u64, Vec<i64>>, keep: Langs) -> Result<Parsed, ParseError> {
    let mut buf = Vec::with_capacity(512);
    let mut total = 0u64;
    let mut out = Parsed::default();
    // header
    let cols = match read_line(&mut reader, &mut buf, &mut total)? {
        Some(true) => header(std::str::from_utf8(&buf).map_err(|_| ParseError::Header)?).ok_or(ParseError::Header)?,
        _ => return Err(ParseError::Header),
    };
    let mut per_item: HashMap<u64, Vec<Row>> = HashMap::new();
    while let Some(ok) = read_line(&mut reader, &mut buf, &mut total)? {
        out.lines += 1;
        if !ok {
            out.skipped_lines += 1;
            continue;
        }
        // Only the first field is looked at before the line is known to be wanted.
        let Some(tab) = buf.iter().position(|b| *b == b'\t') else {
            out.skipped_lines += 1;
            continue;
        };
        let Some(id) = std::str::from_utf8(&buf[..tab]).ok().and_then(tconst).filter(|id| wanted.contains_key(id))
        else {
            continue;
        };
        let Ok(line) = std::str::from_utf8(&buf) else {
            out.skipped_lines += 1;
            continue;
        };
        let f: Vec<&str> = line.trim_end_matches(['\n', '\r']).split('\t').collect();
        if f.len() != cols.width {
            out.skipped_lines += 1;
            continue;
        }
        let Some(title) = null(f[cols.title]).and_then(clean_title) else { continue };
        let region = null(f[cols.region]);
        let language = null(f[cols.language]);
        let types: Vec<&str> = null(f[cols.types]).map(|t| t.split('\u{2}').collect()).unwrap_or_default();
        if types.iter().any(|t| matches!(*t, "working" | "festival")) {
            continue;
        }
        let original = f[cols.original] == "1";
        let found_lang = lang::imdb_lang(region, language).filter(|l| keep.allows(l));
        if found_lang.is_none() && !original {
            continue;
        }
        let (role, rank) = if original {
            ("original", 2)
        } else if types.contains(&"imdbDisplay") {
            ("official", 0)
        } else if types.iter().any(|t| matches!(*t, "dvd" | "tv")) {
            ("official", 1)
        } else {
            ("alternative", 1)
        };
        let region_rank = found_lang.map_or(u16::MAX, |l| lang::region_rank(l, region));
        let lang_rank = found_lang.map_or(u16::MAX, lang::position);
        // Only a kept language's region says something: an original title elsewhere goes without.
        let region = region
            .filter(|r| found_lang.is_some() && (2..=4).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_uppercase()))
            .map(str::to_owned);
        let rows = per_item.entry(id).or_default();
        for media_id in &wanted[&id] {
            rows.push(Row {
                rank: (lang_rank, rank, region_rank),
                alias: FoundAlias {
                    media_id: *media_id,
                    title: title.clone(),
                    role,
                    region: region.clone(),
                    lang: found_lang.unwrap_or("und"),
                },
            });
        }
    }
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    for (_, mut rows) in per_item {
        rows.sort_by_key(|r| r.rank);
        let mut kept = HashMap::<(i64, &str), usize>::new();
        let mut originals = HashMap::<i64, usize>::new();
        for r in rows {
            let media = r.alias.media_id;
            if !seen.insert((media, r.alias.title.to_lowercase())) {
                continue;
            }
            let n = kept.entry((media, r.alias.lang)).or_default();
            if r.alias.role == "original" {
                let o = originals.entry(media).or_default();
                if *o >= ORIGINALS_PER_ITEM {
                    continue;
                }
                *o += 1;
            }
            if *n >= PER_ITEM {
                continue;
            }
            *n += 1;
            out.found.push(r.alias);
        }
    }
    out.found.sort_by(|a, b| (a.media_id, &a.title).cmp(&(b.media_id, &b.title)));
    Ok(out)
}

/// A `Read` over chunks sent by the async download, for the blocking decoder.
pub struct ChannelReader {
    rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, ()>>,
    cur: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    pub fn new(rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, ()>>) -> Self {
        Self { rx, cur: Vec::new(), pos: 0 }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.pos < self.cur.len() {
                let n = out.len().min(self.cur.len() - self.pos);
                out[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            match self.rx.blocking_recv() {
                Some(Ok(chunk)) => {
                    self.cur = chunk;
                    self.pos = 0;
                }
                Some(Err(())) => return Err(std::io::Error::other("the download failed")),
                None => return Ok(0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    const HEADER: &str = "titleId\tordering\ttitle\tregion\tlanguage\ttypes\tattributes\tisOriginalTitle";

    fn wanted() -> HashMap<u64, Vec<i64>> {
        HashMap::from([(68646, vec![1]), (5753856, vec![2, 3])])
    }

    /// Three languages, for the tests that are not about which.
    fn keep() -> Langs {
        Langs::of(&["de", "en", "ja"])
    }

    fn run_with(lines: &[&str], keep: Langs) -> Parsed {
        let text = format!("{HEADER}\n{}\n", lines.join("\n"));
        parse(text.as_bytes(), &wanted(), keep).unwrap()
    }

    fn run(lines: &[&str]) -> Parsed {
        run_with(lines, keep())
    }

    fn titles(p: &Parsed, media: i64) -> Vec<(String, &'static str, Option<String>)> {
        p.found.iter().filter(|a| a.media_id == media).map(|a| (a.title.clone(), a.role, a.region.clone())).collect()
    }

    #[test]
    fn keeps_the_wanted_languages_of_wanted_items_only() {
        let p = run(&[
            "tt0068646\t1\tThe Godfather\tUS\ten\t\\N\t\\N\t0",
            "tt0068646\t2\tDer Pate\tDE\tde\timdbDisplay\t\\N\t0",
            "tt0068646\t3\tPate, Der\tAT\t\\N\t\\N\t\\N\t0",
            "tt0068646\t4\tEl Padrino\tES\tes\t\\N\t\\N\t0",
            "tt0068646\t5\tDer Pate (Arbeitstitel)\tDE\tde\tworking\t\\N\t0",
            "tt0068646\t6\tDer Pate Festival\tDE\tde\tfestival\t\\N\t0",
            "tt9999999\t1\tNicht gefragt\tDE\tde\t\\N\t\\N\t0",
            "tt5753856\t1\tDark\tDE\tde\timdbDisplay\t\\N\t1",
        ]);
        assert_eq!(
            titles(&p, 1),
            vec![
                ("Der Pate".to_owned(), "official", Some("DE".to_owned())),
                ("Pate, Der".to_owned(), "alternative", Some("AT".to_owned())),
                ("The Godfather".to_owned(), "alternative", Some("US".to_owned())),
            ]
        );
        assert_eq!(titles(&p, 2).len(), 1, "an item present in two instances gets the row twice");
        assert_eq!(titles(&p, 3), titles(&p, 2));
        assert_eq!(p.lines, 8);
    }

    #[test]
    fn english_and_japanese_rows_carry_their_language_and_others_are_dropped() {
        let p = run(&[
            "tt0068646\t1\tThe Godfather\tUS\ten\t\\N\t\\N\t0",
            "tt0068646\t2\tゴッドファーザー\tJP\tja\t\\N\t\\N\t0",
            "tt0068646\t3\tEl Padrino\tUS\tes\t\\N\t\\N\t0",
            "tt0068646\t4\tLe Parrain\tFR\tfr\t\\N\t\\N\t0",
        ]);
        let langs: Vec<_> = p.found.iter().map(|a| (a.title.as_str(), a.lang)).collect();
        assert_eq!(langs, vec![("The Godfather", "en"), ("ゴッドファーザー", "ja")]);
    }

    #[test]
    fn any_supported_language_is_kept_once_asked_for() {
        let lines = [
            "tt0068646\t1\tThe Godfather\tUS\ten\t\\N\t\\N\t0",
            "tt0068646\t2\tDer Pate\tDE\t\\N\t\\N\t\\N\t0",
            "tt0068646\t3\tEl Padrino\tMX\t\\N\t\\N\t\\N\t0",
            "tt0068646\t4\tLe Parrain\tFR\t\\N\t\\N\t\\N\t0",
            "tt0068646\t5\tO Poderoso Chefão\tBR\t\\N\t\\N\t\\N\t0",
            "tt0068646\t6\t教父\tTW\tcmn\t\\N\t\\N\t0",
        ];
        let p = run_with(&lines, Langs::of(&["fr", "zh", "es"]));
        let mut langs: Vec<_> = p.found.iter().map(|a| (a.title.as_str(), a.lang, a.region.as_deref())).collect();
        langs.sort();
        assert_eq!(
            langs,
            vec![("El Padrino", "es", Some("MX")), ("Le Parrain", "fr", Some("FR")), ("教父", "zh", Some("TW"))]
        );
    }

    #[test]
    fn the_original_title_is_kept_as_original_even_outside_germany() {
        let p = run(&["tt0068646\t9\tIl Padrino\tIT\tit\t\\N\t\\N\t1"]);
        assert_eq!(titles(&p, 1), vec![("Il Padrino".to_owned(), "original", None)]);
    }

    #[test]
    fn a_german_language_row_counts_without_a_region() {
        let p = run(&["tt0068646\t2\tDer Pate\t\\N\tde\t\\N\t\\N\t0"]);
        assert_eq!(titles(&p, 1), vec![("Der Pate".to_owned(), "alternative", None)]);
    }

    #[test]
    fn duplicates_are_merged_and_the_count_is_capped() {
        let mut lines = vec![
            "tt0068646\t1\tDer Pate\tDE\tde\t\\N\t\\N\t0".to_owned(),
            "tt0068646\t2\tder pate\tAT\tde\t\\N\t\\N\t0".into(),
        ];
        for i in 0..PER_ITEM + 10 {
            lines.push(format!("tt0068646\t{i}\tTitel {i}\tDE\tde\t\\N\t\\N\t0"));
        }
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let p = run(&refs);
        assert_eq!(titles(&p, 1).len(), PER_ITEM);
        assert_eq!(p.found.iter().filter(|a| a.media_id == 1 && a.title.eq_ignore_ascii_case("der pate")).count(), 1);
    }

    #[test]
    fn a_heavily_translated_title_keeps_room_for_every_language() {
        let mut lines = Vec::new();
        for i in 0..PER_ITEM + 10 {
            lines.push(format!("tt0068646\t{i}\tTitel {i}\tDE\tde\t\\N\t\\N\t0"));
            lines.push(format!("tt0068646\t{i}\tTitle {i}\tUS\ten\t\\N\t\\N\t0"));
        }
        lines.push("tt0068646\t1\tLe Parrain\tFR\tfr\t\\N\t\\N\t0".to_owned());
        lines.push("tt0068646\t2\tThe Godfather Italiano\tIT\tit\t\\N\t\\N\t0".to_owned());
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let p = run_with(&refs, Langs::of(&["de", "en", "fr", "it"]));
        let count = |l: &str| p.found.iter().filter(|a| a.lang == l).count();
        assert_eq!((count("de"), count("en")), (PER_ITEM, PER_ITEM), "German keeps all it had");
        assert_eq!((count("fr"), count("it")), (1, 1), "the big languages leave the others their rows");
    }

    #[test]
    fn a_title_of_a_swiss_row_is_french_when_the_row_says_so() {
        let p = run_with(&["tt0068646\t1\tLe Parrain\tCH\tfr\t\\N\t\\N\t0"], Langs::of(&["fr"]));
        assert_eq!(p.found.iter().map(|a| a.lang).collect::<Vec<_>>(), ["fr"]);
        let p = run_with(&["tt0068646\t1\tLe Parrain\tCH\tfr\t\\N\t\\N\t0"], Langs::of(&["de"]));
        assert!(p.found.is_empty(), "no longer a German title");
    }

    #[test]
    fn malformed_and_oversize_lines_are_skipped_not_fatal() {
        let long = format!("tt0068646\t1\t{}\tDE\tde\t\\N\t\\N\t0", "x".repeat(MAX_LINE * 2));
        let p = run(&[
            "tt0068646\tonly\tthree",
            &long,
            "garbage without tabs",
            "tt0068646\t2\tDer Pate\tDE\tde\t\\N\t\\N\t0",
        ]);
        assert_eq!(titles(&p, 1).len(), 1);
        assert_eq!(p.skipped_lines, 3);
    }

    #[test]
    fn a_bad_header_is_an_error() {
        assert_eq!(parse("a\tb\n".as_bytes(), &wanted(), keep()), Err(ParseError::Header));
        assert_eq!(parse("".as_bytes(), &wanted(), keep()), Err(ParseError::Header));
    }

    #[test]
    fn titles_with_control_characters_are_dropped() {
        let p = run(&["tt0068646\t1\tDer\u{7}Pate\tDE\tde\t\\N\t\\N\t0"]);
        assert!(p.found.is_empty());
    }

    #[test]
    fn it_reads_through_gzip_and_a_chunked_channel() {
        let text = format!("{HEADER}\ntt0068646\t2\tDer Pate\tDE\tde\timdbDisplay\t\\N\t0\n");
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(text.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let sender = std::thread::spawn(move || {
            for chunk in gz.chunks(7) {
                tx.blocking_send(Ok(chunk.to_vec())).unwrap();
            }
        });
        let reader = std::io::BufReader::new(flate2::read::GzDecoder::new(ChannelReader::new(rx)));
        let p = parse(reader, &wanted(), keep()).unwrap();
        sender.join().unwrap();
        assert_eq!(titles(&p, 1).len(), 1);
    }

    #[test]
    fn a_failed_download_is_a_read_error() {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.try_send(Ok(format!("{HEADER}\n").into_bytes())).unwrap();
        tx.try_send(Err(())).unwrap();
        drop(tx);
        let reader = std::io::BufReader::new(ChannelReader::new(rx));
        assert_eq!(parse(reader, &wanted(), keep()), Err(ParseError::Read));
    }

    #[test]
    fn the_hash_follows_the_wanted_set_and_languages() {
        let a = wanted_hash(&wanted(), keep());
        assert_eq!(a, wanted_hash(&HashMap::from([(5753856, vec![3, 2]), (68646, vec![1])]), keep()));
        assert_ne!(a, wanted_hash(&HashMap::from([(68646, vec![1])]), keep()));
        assert_ne!(a, wanted_hash(&wanted(), Langs::of(&["de", "en", "ja", "fr"])));
    }
}
