//! Newznab/Torznab XML: parse an indexer's answers into plain structs and write them out again
//! (spec §5.3, §5.4). The proxy never forwards bytes: what leaves is rebuilt from fields that
//! passed these checks.
//!
//! `quick-xml` does not resolve external entities or fetch DTDs; custom entities are dropped.
//! Depth, item count and attribute lengths are bounded here, the body size by the fetcher.

use quick_xml::Reader;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};

pub const MAX_ITEMS: usize = 500;
const MAX_DEPTH: usize = 16;
const MAX_TEXT: usize = 1024;
const MAX_URL: usize = 2048;

/// Attributes that are kept (everything else is dropped); the *arr read these.
const KEPT_ATTRS: &[&str] = &[
    "seeders",
    "peers",
    "infohash",
    "magneturl",
    "imdbid",
    "imdb",
    "tmdbid",
    "tvdbid",
    "tvmazeid",
    "rageid",
    "tvrageid",
    "season",
    "episode",
    "grabs",
    "downloadvolumefactor",
    "uploadvolumefactor",
    "minimumratio",
    "minimumseedtime",
    "tag",
    "size",
    "usenetdate",
    "files",
    "language",
    "subs",
    "year",
    "genre",
    "coverurl",
    // Torznab tags the *arr turn into indexer flags (internal, scene).
    "tag",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub title: String,
    pub guid: String,
    /// The upstream download URL. Never leaves predatarr as it is (it usually carries the
    /// indexer's key): the cache keeps it encrypted, the answer carries a proxy link.
    pub link: String,
    pub pub_date: Option<String>,
    pub size: u64,
    pub categories: Vec<u32>,
    pub comments: Option<String>,
    pub attrs: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub offset: u64,
    pub total: u64,
    pub releases: Vec<Release>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("the indexer answered with error {code}")]
    Api { code: u16 },
    #[error("the answer is not valid XML for this protocol")]
    Invalid,
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Release attributes the title rewrite leaves (language-titles spec §6). The original title goes to
/// the *arr too, which ignores it; the other two are only for the request detail (indexer-proxy
/// spec §8.6) and never leave predatarr.
pub const ORIGINAL_TITLE: &str = "predatarr_original_title";
pub const WOULD_TITLE: &str = "predatarr_would_title";
pub const AMBIGUOUS_TITLE: &str = "predatarr_title_ambiguous";
/// Which title source the extra search that brought a release searched for (language-titles spec
/// §7.3); only for the yield statistics, never sent on.
pub const VIA: &str = "predatarr_via";

/// Whether the proxy passes a release attribute of this (lowercase) name on to the *arr.
pub fn kept_attr(name: &str) -> bool {
    KEPT_ATTRS.contains(&name)
}

fn attr_map(e: &BytesStart<'_>) -> Vec<(String, String)> {
    e.attributes()
        .with_checks(false)
        .take(16)
        .filter_map(Result::ok)
        .filter_map(|a| {
            let k = local(a.key.as_ref()).to_owned();
            let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.into_owned();
            Some((k, v))
        })
        .collect()
}

fn get<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// An attribute by name, ignoring letter case (`apiMax`, `apimax`).
fn get_ci<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// A limit an indexer reports: a whole number from 1 to 10 million; anything else is not believed.
fn reported_limit(v: &str) -> Option<u32> {
    v.trim().parse::<u32>().ok().filter(|n| (1..=10_000_000).contains(n))
}

fn clean(v: &str, max: usize) -> Option<String> {
    let v = v.trim();
    (!v.is_empty() && v.chars().count() <= max && !v.chars().any(char::is_control)).then(|| v.to_owned())
}

/// http(s) only, bounded, no control characters.
fn url_ok(v: &str) -> Option<String> {
    let v = clean(v, MAX_URL)?;
    (v.starts_with("https://") || v.starts_with("http://")).then_some(v)
}

/// A magnet URI fit to hand on: bounded, no control characters, and ASCII, as it may go out in a
/// `Location` header.
pub fn magnet_ok(v: &str) -> Option<String> {
    let v = clean(v, MAX_URL)?;
    (is_magnet(&v) && v.is_ascii()).then_some(v)
}

/// Whether a release's link is a magnet rather than a file to fetch.
pub fn is_magnet(link: &str) -> bool {
    link.starts_with("magnet:?")
}

/// Query parameters that carry an indexer credential in a URL.
const CREDENTIAL_PARAMS: [&str; 6] = ["apikey=", "api_key=", "passkey=", "torrent_pass=", "authkey=", "token="];

/// A link path this long may hold a tracker's passkey (`/dl/123/<passkey>/f.torrent`).
const MIN_KEYED_PATH: usize = 16;

/// Whether a text that goes on to the *arr holds the release link's query, its path, or a credential.
fn carries_key(text: &str, link: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let query = link.split_once('?').map(|(_, q)| q).filter(|q| !q.is_empty());
    let parsed = url::Url::parse(link).ok();
    let path = parsed.as_ref().map(url::Url::path).filter(|p| p.len() >= MIN_KEYED_PATH);
    query.is_some_and(|q| text.contains(q))
        || path.is_some_and(|p| text.contains(p))
        || CREDENTIAL_PARAMS.iter().any(|p| lower.contains(&format!("?{p}")) || lower.contains(&format!("&{p}")))
}

/// The guid passed on to the *arr, which stores and shows it. A missing guid used to become the
/// upstream link, and some indexers send the link as their guid: either way the indexer's key went
/// to the *arr (spec §5.4: the upstream URL never leaves predatarr). Such a guid is replaced by a
/// digest of itself, which is just as stable.
fn safe_guid(guid: Option<String>, link: &str) -> String {
    let raw = guid.as_deref().unwrap_or(link);
    if guid.is_none() || carries_key(raw, link) {
        format!("predatarr-{}", crate::hex::encode(&crate::secrets::sha256(raw.as_bytes())[..16]))
    } else {
        raw.to_owned()
    }
}

#[derive(Default)]
struct Item {
    title: String,
    guid: String,
    link: String,
    enclosure: String,
    enclosure_len: u64,
    pub_date: String,
    size: u64,
    categories: Vec<u32>,
    comments: String,
    attrs: Vec<(String, String)>,
}

impl Item {
    fn finish(self) -> Option<Release> {
        // A file to fetch if there is one, else the magnet: some trackers only have that.
        let link = url_ok(&self.link)
            .or_else(|| url_ok(&self.enclosure))
            .or_else(|| magnet_ok(&self.link))
            .or_else(|| magnet_ok(&self.enclosure))
            .or_else(|| get(&self.attrs, "magneturl").and_then(magnet_ok))?;
        let title = clean(&self.title, MAX_TEXT)?;
        let size = if self.size > 0 { self.size } else { self.enclosure_len };
        if size == 0 {
            return None;
        }
        let guid = safe_guid(clean(&self.guid, MAX_URL), &link);
        let mut categories = self.categories;
        for (k, v) in &self.attrs {
            if k == "category"
                && let Ok(c) = v.parse::<u32>()
            {
                categories.push(c);
            }
        }
        categories.sort_unstable();
        categories.dedup();
        let mut attrs: Vec<(String, String)> = Vec::new();
        for (k, v) in self.attrs {
            if !KEPT_ATTRS.contains(&k.as_str()) || attrs.len() >= 32 {
                continue;
            }
            let Some(mut val) = clean(&v, 512) else { continue };
            if k == "magneturl" {
                if magnet_ok(&val).is_none() {
                    continue;
                }
            } else if k == "coverurl" {
                match url_ok(&val).filter(|u| !carries_key(u, &link)) {
                    Some(u) => val = u,
                    None => continue,
                }
            }
            attrs.push((k, val));
        }
        // The manual search page offers a release's magnet from this attribute.
        if is_magnet(&link) && !attrs.iter().any(|(k, _)| k == "magneturl") {
            attrs.push(("magneturl".to_owned(), link.clone()));
        }
        // Goes to the *arr and to the manual search page as the release's page, so it is held to the
        // same rule as the guid. Such a link is just left out.
        let comments = url_ok(&self.comments).filter(|c| !carries_key(c, &link));
        Some(Release { title, guid, link, pub_date: clean(&self.pub_date, 64), size, categories, comments, attrs })
    }
}

/// Parse a search answer. An `<error>` root is `ParseError::Api`.
pub fn parse_page(xml: &[u8]) -> Result<Page, ParseError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut page = Page::default();
    let mut item: Option<Item> = None;
    let mut item_depth = 0usize;
    let mut capture: Option<(&'static str, usize)> = None;
    let mut text = String::new();
    let mut saw_root = false;

    loop {
        let ev = reader.read_event_into(&mut buf).map_err(|_| ParseError::Invalid)?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                if is_start {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err(ParseError::Invalid);
                    }
                }
                let name = local(e.name().as_ref()).to_owned();
                if !saw_root {
                    saw_root = true;
                    if name == "error" {
                        let a = attr_map(e);
                        let code = get(&a, "code").and_then(|c| c.trim().parse().ok()).unwrap_or(0);
                        return Err(ParseError::Api { code });
                    }
                    if name != "rss" {
                        return Err(ParseError::Invalid);
                    }
                }
                if name == "error" && depth <= 2 {
                    let a = attr_map(e);
                    let code = get(&a, "code").and_then(|c| c.trim().parse().ok()).unwrap_or(0);
                    return Err(ParseError::Api { code });
                }
                match (&mut item, name.as_str()) {
                    (None, "item") if is_start => {
                        item = Some(Item::default());
                        item_depth = depth;
                    }
                    (None, "response") => {
                        let a = attr_map(e);
                        page.offset = get(&a, "offset").and_then(|v| v.parse().ok()).unwrap_or(0);
                        page.total = get(&a, "total").and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                    (Some(it), _) => {
                        let direct = depth == item_depth + usize::from(is_start);
                        match name.as_str() {
                            "enclosure" if direct => {
                                let a = attr_map(e);
                                it.enclosure = get(&a, "url").unwrap_or_default().to_owned();
                                it.enclosure_len = get(&a, "length").and_then(|v| v.parse().ok()).unwrap_or(0);
                            }
                            "attr" if direct => {
                                let a = attr_map(e);
                                if let (Some(k), Some(v)) = (get(&a, "name"), get(&a, "value")) {
                                    it.attrs.push((k.to_ascii_lowercase(), v.to_owned()));
                                }
                            }
                            "title" | "guid" | "link" | "pubDate" | "size" | "category" | "comments"
                                if is_start && direct =>
                            {
                                let target = match name.as_str() {
                                    "title" => "title",
                                    "guid" => "guid",
                                    "link" => "link",
                                    "pubDate" => "pubDate",
                                    "size" => "size",
                                    "category" => "category",
                                    _ => "comments",
                                };
                                capture = Some((target, depth));
                                text.clear();
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) if capture.is_some() && text.len() <= MAX_URL * 2 => text.push_str(&t),
            Event::CData(t) if capture.is_some() && text.len() <= MAX_URL * 2 => text.push_str(&t),
            // A custom entity (a DTD can declare them) resolves to nothing.
            Event::GeneralRef(r) if capture.is_some() => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    text.push(c);
                } else if let Some(s) = resolve_predefined_entity(&r) {
                    text.push_str(s);
                }
            }
            Event::End(ref e) => {
                let name = local(e.name().as_ref()).to_owned();
                if let Some((target, d)) = capture
                    && d == depth
                {
                    if let Some(it) = item.as_mut() {
                        let v = text.trim().to_owned();
                        match target {
                            "title" => it.title = v,
                            "guid" => it.guid = v,
                            "link" => it.link = v,
                            "pubDate" => it.pub_date = v,
                            "size" => it.size = v.parse().unwrap_or(0),
                            "category" => {
                                if let Ok(c) = v.parse::<u32>() {
                                    it.categories.push(c);
                                }
                            }
                            _ => it.comments = v,
                        }
                    }
                    capture = None;
                }
                if name == "item"
                    && depth == item_depth
                    && let Some(rel) = item.take().and_then(Item::finish)
                    && page.releases.len() < MAX_ITEMS
                {
                    page.releases.push(rel);
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !saw_root {
        return Err(ParseError::Invalid);
    }
    if page.total == 0 {
        page.total = page.releases.len() as u64;
    }
    Ok(page)
}

// ---- capabilities --------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sub {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: u32,
    pub name: String,
    pub subs: Vec<Sub>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    /// `search`, `tv-search`, `movie-search`, ...
    pub name: String,
    pub params: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    pub max: u32,
    pub default: u32,
    /// API hits and release downloads per day the indexer says its account may make (the `apimax`
    /// and `grabmax` attributes of `<limits>`, in any letter case), when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grab_max: Option<u32>,
    pub modes: Vec<Mode>,
    pub categories: Vec<Category>,
}

impl Caps {
    pub fn supports(&self, mode: &str) -> bool {
        self.modes.iter().any(|m| m.name == mode)
    }

    pub fn mode(&self, mode: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.name == mode)
    }
}

/// What a search function takes when its caps do not list it. Newznab knew the functions before it
/// knew the list, and its own documentation shows caps without one; Radarr and Sonarr then send these
/// (probed with Radarr 7.0.3 and Sonarr 4.0.20). Read as "takes nothing", such an indexer was never
/// asked for anything but its feed.
fn params_unless_listed(function: &str) -> &'static str {
    match function {
        "tv-search" => "q,rid,season,ep",
        "movie-search" => "q,imdbid",
        // As Lidarr's and Readarr's source has it.
        "audio-search" => "q,artist,album",
        "book-search" => "q,author,title",
        _ => "q",
    }
}

pub fn parse_caps(xml: &[u8]) -> Result<Caps, ParseError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut caps = Caps { max: 100, default: 100, ..Caps::default() };
    let mut saw_root = false;
    let mut in_searching = false;
    let mut cat: Option<Category> = None;
    loop {
        let ev = reader.read_event_into(&mut buf).map_err(|_| ParseError::Invalid)?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                if is_start {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err(ParseError::Invalid);
                    }
                }
                let name = local(e.name().as_ref()).to_owned();
                let a = attr_map(e);
                if !saw_root {
                    saw_root = true;
                    if name == "error" {
                        let code = get(&a, "code").and_then(|c| c.trim().parse().ok()).unwrap_or(0);
                        return Err(ParseError::Api { code });
                    }
                    if name != "caps" {
                        return Err(ParseError::Invalid);
                    }
                    continue;
                }
                match name.as_str() {
                    "limits" => {
                        caps.max = get(&a, "max").and_then(|v| v.parse().ok()).unwrap_or(100).clamp(1, 1000);
                        caps.default = get(&a, "default").and_then(|v| v.parse().ok()).unwrap_or(100).clamp(1, 1000);
                        caps.api_max = get_ci(&a, "apimax").and_then(reported_limit);
                        caps.grab_max = get_ci(&a, "grabmax").and_then(reported_limit);
                    }
                    "searching" if is_start => in_searching = true,
                    "category" => {
                        if let (Some(id), Some(n)) = (get(&a, "id").and_then(|v| v.parse().ok()), get(&a, "name")) {
                            if let Some(done) = cat.take() {
                                caps.categories.push(done);
                            }
                            if caps.categories.len() < 500 {
                                let c = Category { id, name: clean(n, 128).unwrap_or_default(), subs: Vec::new() };
                                if is_start {
                                    cat = Some(c);
                                } else {
                                    caps.categories.push(c);
                                }
                            }
                        }
                    }
                    "subcat" => {
                        if let (Some(c), Some(id), Some(n)) =
                            (cat.as_mut(), get(&a, "id").and_then(|v| v.parse().ok()), get(&a, "name"))
                            && c.subs.len() < 200
                        {
                            c.subs.push(Sub { id, name: clean(n, 128).unwrap_or_default() });
                        }
                    }
                    other
                        if in_searching
                            && other.ends_with("search")
                            && get(&a, "available") == Some("yes")
                            && caps.modes.len() < 16 =>
                    {
                        let params = get(&a, "supportedParams")
                            .unwrap_or_else(|| params_unless_listed(other))
                            .split(',')
                            .filter_map(|p| clean(p, 32))
                            .filter(|p| p.bytes().all(|b| b.is_ascii_alphanumeric()))
                            .take(32)
                            .collect();
                        // Jackett and Prowlarr list music search under both names; the apps read one.
                        let name = if other == "music-search" { "audio-search" } else { other };
                        if !caps.supports(name) {
                            caps.modes.push(Mode { name: name.to_owned(), params });
                        }
                    }
                    _ => {}
                }
            }
            Event::End(ref e) => {
                let name = local(e.name().as_ref()).to_owned();
                match name.as_str() {
                    "searching" => in_searching = false,
                    "category" => {
                        if let Some(done) = cat.take() {
                            caps.categories.push(done);
                        }
                    }
                    _ => {}
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if !saw_root || caps.modes.is_empty() {
        return Err(ParseError::Invalid);
    }
    Ok(caps)
}

// ---- writing -------------------------------------------------------------------------------

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

pub const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

/// A Newznab error document.
pub fn error_xml(code: u16, description: &str) -> String {
    format!("{DECL}<error code=\"{code}\" description=\"{}\"/>", esc(description))
}

/// `category_allowed`: the link's categories (empty = all).
pub fn caps_xml(caps: &Caps, allowed: &[u32]) -> String {
    let keep = |id: u32| allowed.is_empty() || allowed.contains(&id);
    let mut s = String::from(DECL);
    s.push_str("<caps><server title=\"predatarr\"/>");
    s.push_str(&format!("<limits max=\"{}\" default=\"{}\"/>", caps.max.min(100), caps.default.min(100)));
    s.push_str("<searching>");
    for m in &caps.modes {
        s.push_str(&format!(
            "<{n} available=\"yes\" supportedParams=\"{p}\"/>",
            n = esc(&m.name),
            p = esc(&m.params.join(","))
        ));
    }
    s.push_str("</searching><categories>");
    for c in &caps.categories {
        let whole = keep(c.id);
        let subs: Vec<&Sub> = c.subs.iter().filter(|x| whole || keep(x.id)).collect();
        if !whole && subs.is_empty() {
            continue;
        }
        s.push_str(&format!("<category id=\"{}\" name=\"{}\">", c.id, esc(&c.name)));
        for x in subs {
            s.push_str(&format!("<subcat id=\"{}\" name=\"{}\"/>", x.id, esc(&x.name)));
        }
        s.push_str("</category>");
    }
    s.push_str("</categories></caps>");
    s
}

/// Write a results page. `torrent` picks the attribute namespace and enclosure type the *arr expect;
/// `link_for` gives each release's download URL (a proxy link).
pub fn page_xml(page: &Page, torrent: bool, link_for: impl Fn(&Release) -> String) -> String {
    let (ns, enclosure_type) =
        if torrent { ("torznab", "application/x-bittorrent") } else { ("newznab", "application/x-nzb") };
    let mut s = String::from(DECL);
    s.push_str(
        "<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\" \
         xmlns:newznab=\"http://www.newznab.com/DTD/2010/feeds/attributes/\" \
         xmlns:torznab=\"http://torznab.com/schemas/2015/feed\"><channel><title>predatarr</title>",
    );
    s.push_str(&format!("<{ns}:response offset=\"{}\" total=\"{}\"/>", page.offset, page.total));
    for r in &page.releases {
        let link = esc(&link_for(r));
        s.push_str(&format!(
            "<item><title>{}</title><guid isPermaLink=\"false\">{}</guid><link>{link}</link>",
            esc(&r.title),
            esc(&r.guid)
        ));
        if let Some(d) = &r.pub_date {
            s.push_str(&format!("<pubDate>{}</pubDate>", esc(d)));
        }
        s.push_str(&format!("<size>{}</size>", r.size));
        for c in &r.categories {
            s.push_str(&format!("<category>{c}</category>"));
        }
        if let Some(c) = &r.comments {
            s.push_str(&format!("<comments>{}</comments>", esc(c)));
        }
        s.push_str(&format!("<enclosure url=\"{link}\" length=\"{}\" type=\"{enclosure_type}\"/>", r.size));
        for c in &r.categories {
            s.push_str(&format!("<{ns}:attr name=\"category\" value=\"{c}\"/>"));
        }
        for (k, v) in &r.attrs {
            // A magnet stays behind the download link: an *arr that saw one would hand it straight
            // to the download client, and the grab would pass predatarr by.
            if k == "size" || k == "magneturl" || k == WOULD_TITLE || k == AMBIGUOUS_TITLE || k == VIA {
                continue;
            }
            s.push_str(&format!("<{ns}:attr name=\"{}\" value=\"{}\"/>", esc(k), esc(v)));
        }
        s.push_str(&format!("<{ns}:attr name=\"size\" value=\"{}\"/>", r.size));
        s.push_str("</item>");
    }
    s.push_str("</channel></rss>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_page_or_cover_link_never_carries_the_upstream_key() {
        let release = |comments: &str, cover: &str| {
            let xml = format!(
                r#"<rss xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><item>
                <title>A.Release</title><guid>g1</guid><link>https://idx.example/dl/7?id=7&amp;apikey=K</link>
                <comments>{comments}</comments><size>10</size>
                <newznab:attr name="coverurl" value="{cover}"/></item></channel></rss>"#
            );
            parse_page(xml.as_bytes()).unwrap().releases.remove(0)
        };
        let clean = release("https://idx.example/details/7", "https://img.example/7.jpg");
        assert_eq!(clean.comments.as_deref(), Some("https://idx.example/details/7"));
        assert!(clean.attrs.iter().any(|(k, _)| k == "coverurl"));
        let leaky = release("https://idx.example/details/7?apikey=K", "https://idx.example/c/7?passkey=K");
        assert_eq!(leaky.comments, None);
        assert!(!leaky.attrs.iter().any(|(k, _)| k == "coverurl"));
    }

    #[test]
    fn a_guid_never_carries_the_upstream_key() {
        let link = "https://idx.example/dl/7?apikey=SECRET&id=7";
        let hidden = |guid: Option<&str>| {
            let g = safe_guid(guid.map(str::to_owned), link);
            assert!(g.starts_with("predatarr-") && !g.contains("SECRET"), "{g}");
            g
        };
        // Missing, the link itself, or any guid with the link's query or a credential in it.
        let missing = hidden(None);
        assert_eq!(missing, hidden(None), "stable across fetches");
        hidden(Some(link));
        hidden(Some("https://idx.example/details/7?apikey=SECRET&id=7"));
        hidden(Some("https://other.example/t?id=7&passkey=abc"));
        // Ordinary guids pass unchanged.
        for kept in ["mock-0", "https://idx.example/details/7", "https://idx.example/details?id=7", "a1b2c3"] {
            assert_eq!(safe_guid(Some(kept.to_owned()), link), kept);
        }
    }

    const TORZNAB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>x</title>
<torznab:response offset="0" total="2"/>
<item><title>Some.Movie.2020.1080p.BluRay.x264-GRP</title><guid>mock-0</guid>
<link>http://idx/dl/0?apikey=UPSTREAMSECRET</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate>
<size>1500000000</size><category>2040</category>
<enclosure url="http://idx/dl/0?apikey=UPSTREAMSECRET" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="2000"/><torznab:attr name="seeders" value="12"/>
<torznab:attr name="infohash" value="abc"/><torznab:attr name="magneturl" value="javascript:alert(1)"/>
<torznab:attr name="evil" value="x"/></item>
<item><title>No size and no link</title></item>
<item><title>A &amp; B &#38; C</title><guid>g2</guid><link>https://idx/dl/2</link>
<enclosure url="https://idx/dl/2" length="5" type="application/x-bittorrent"/></item>
</channel></rss>"#;

    #[test]
    fn a_guid_holding_the_links_path_does_not_reach_the_arr() {
        let link = "https://tracker.example/dl/123/0123456789abcdef0123/film.torrent";
        assert!(safe_guid(Some(link.to_owned()), link).starts_with("predatarr-"));
        let kept = "https://tracker.example/details/123";
        assert_eq!(safe_guid(Some(kept.to_owned()), link), kept);
        // A short path holds no key, and an id that happens to contain it stays.
        assert_eq!(safe_guid(Some("abc/1".to_owned()), "https://t.example/1"), "abc/1");
    }

    #[test]
    fn a_release_may_be_only_a_magnet_but_the_arr_never_sees_one() {
        const MAGNET: &str = "magnet:?xt=urn:btih:abc";
        let page = |link: &str, attr: &str| {
            let body = format!(
                r#"<rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><item><title>T</title><guid>g</guid>
<link>{link}</link><size>5</size><torznab:attr name="magneturl" value="{attr}"/></item></channel></rss>"#
            );
            parse_page(body.as_bytes()).unwrap()
        };
        let only = page(MAGNET, "");
        assert_eq!(only.releases[0].link, MAGNET);
        assert_eq!(only.releases[0].attrs, vec![("magneturl".to_owned(), MAGNET.to_owned())]);
        assert_eq!(page("", MAGNET).releases[0].link, MAGNET, "the attribute alone is a link");

        // A file comes first; a magnet beside it stays an attribute, and stays here.
        let both = page("https://idx/1", MAGNET);
        assert_eq!(both.releases[0].link, "https://idx/1");
        assert!(!page_xml(&both, true, |r| r.link.clone()).contains("magnet"));

        // Nothing else passes for one, and it must fit a header.
        for bad in ["javascript:alert(1)", "magnet:xt=urn:btih:abc", "magnet:?dn=ünï"] {
            assert!(page(bad, "").releases.is_empty(), "{bad}");
            assert!(page("", bad).releases.is_empty(), "{bad}");
        }
    }

    #[test]
    fn parses_releases_and_drops_what_is_unsafe_or_incomplete() {
        let p = parse_page(TORZNAB.as_bytes()).unwrap();
        assert_eq!((p.offset, p.total), (0, 2));
        assert_eq!(p.releases.len(), 2, "the item without a link and size is dropped");
        let r = &p.releases[0];
        assert_eq!(r.categories, vec![2000, 2040]);
        assert_eq!(r.size, 1_500_000_000);
        assert_eq!(r.attrs, vec![("seeders".into(), "12".into()), ("infohash".into(), "abc".into())]);
        assert_eq!(p.releases[1].title, "A & B & C");
        assert_eq!(p.releases[1].size, 5, "the enclosure length stands in for a missing size");
    }

    #[test]
    fn written_pages_carry_no_upstream_link() {
        let p = parse_page(TORZNAB.as_bytes()).unwrap();
        let out = page_xml(&p, true, |r| format!("https://proxy/dl/{}", r.guid));
        assert!(!out.contains("UPSTREAMSECRET") && !out.contains("idx/dl"));
        assert!(out.contains("<link>https://proxy/dl/mock-0</link>"));
        assert!(out.contains(
            "enclosure url=\"https://proxy/dl/mock-0\" length=\"1500000000\" type=\"application/x-bittorrent\""
        ));
        assert!(out.contains("torznab:attr name=\"seeders\" value=\"12\""));
        assert!(!out.contains("evil") && !out.contains("javascript"));
        // It parses again as what it is.
        let again = parse_page(out.as_bytes()).unwrap();
        assert_eq!(again.releases.len(), 2);
        assert_eq!(again.releases[0].categories, vec![2000, 2040]);
    }

    #[test]
    fn usenet_pages_use_the_newznab_namespace_and_type() {
        let p = parse_page(TORZNAB.as_bytes()).unwrap();
        let out = page_xml(&p, false, |_| "https://proxy/dl/x".into());
        assert!(out.contains("<newznab:attr name=\"category\"") && out.contains("application/x-nzb"));
        assert!(!out.contains("<torznab:attr"));
    }

    #[test]
    fn error_documents_and_garbage() {
        assert_eq!(
            parse_page(b"<error code=\"100\" description=\"Incorrect user credentials\"/>"),
            Err(ParseError::Api { code: 100 })
        );
        assert_eq!(
            parse_page(b"<?xml version=\"1.0\"?><error code=\"429\" description=\"x\"></error>"),
            Err(ParseError::Api { code: 429 })
        );
        assert_eq!(parse_page(b"<html><body>Login</body></html>"), Err(ParseError::Invalid));
        assert_eq!(parse_page(b""), Err(ParseError::Invalid));
        assert_eq!(parse_page(b"<rss><channel><item>"), Ok(Page::default()));
        assert_eq!(parse_page(b"\x00\x01garbage"), Err(ParseError::Invalid));
    }

    #[test]
    fn entity_and_depth_bombs_do_nothing() {
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE lolz [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]>
<rss><channel><item><title>&b;&b;</title><link>https://x/1</link><size>1</size></item></channel></rss>"#;
        let p = parse_page(bomb.as_bytes()).unwrap();
        assert!(p.releases.iter().all(|r| r.title.len() < 100), "custom entities are dropped, not expanded");
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]>
<rss><channel><item><title>&x;t</title><link>https://x/1</link><size>1</size></item></channel></rss>"#;
        let p = parse_page(xxe.as_bytes()).unwrap();
        assert_eq!(p.releases[0].title, "t");
        let deep = format!("<rss>{}{}</rss>", "<a>".repeat(40), "</a>".repeat(40));
        assert_eq!(parse_page(deep.as_bytes()), Err(ParseError::Invalid));
    }

    #[test]
    fn item_count_is_bounded() {
        let mut x = String::from("<rss><channel>");
        for i in 0..(MAX_ITEMS + 50) {
            x.push_str(&format!("<item><title>t{i}</title><link>https://x/{i}</link><size>1</size></item>"));
        }
        x.push_str("</channel></rss>");
        assert_eq!(parse_page(x.as_bytes()).unwrap().releases.len(), MAX_ITEMS);
    }

    const CAPS: &str = r#"<caps><server title="mock"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><tv-search available="yes" supportedParams="q,season,ep,tvdbid,imdbid"/>
<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/><audio-search available="no" supportedParams="q"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/><subcat id="2045" name="Movies/UHD"/></category>
<category id="5000" name="TV"><subcat id="5040" name="TV/HD"/><subcat id="5070" name="TV/Anime"/></category></categories></caps>"#;

    #[test]
    fn caps_parse_and_filter_by_link_categories() {
        let c = parse_caps(CAPS.as_bytes()).unwrap();
        assert_eq!(c.modes.len(), 3, "unavailable modes are left out");
        assert!(c.supports("movie-search") && !c.supports("audio-search"));
        assert_eq!(c.mode("tv-search").unwrap().params, vec!["q", "season", "ep", "tvdbid", "imdbid"]);
        assert_eq!(c.categories.len(), 2);
        let all = caps_xml(&c, &[]);
        assert!(all.contains("id=\"5070\"") && all.contains("id=\"2045\""));
        let movies = caps_xml(&c, &[2000]);
        assert!(movies.contains("id=\"2045\"") && !movies.contains("id=\"5000\""));
        let some = caps_xml(&c, &[5070]);
        assert!(
            some.contains("id=\"5000\"")
                && some.contains("id=\"5070\"")
                && !some.contains("id=\"5040\"")
                && !some.contains("id=\"2000\"")
        );
        assert!(!all.contains("mock"), "upstream server details are not passed on");
        assert_eq!(parse_caps(all.as_bytes()).unwrap().modes.len(), 3);
    }

    #[test]
    fn a_function_without_a_list_takes_what_the_arrs_assume() {
        let caps = parse_caps(
            br#"<caps><searching><search available="yes"/><tv-search available="yes"/>
                <movie-search available="yes"/><book-search available="no"/></searching></caps>"#,
        )
        .unwrap();
        let params = |mode: &str| caps.mode(mode).map(|m| m.params.join(","));
        assert_eq!(params("search").as_deref(), Some("q"));
        assert_eq!(params("tv-search").as_deref(), Some("q,rid,season,ep"));
        assert_eq!(params("movie-search").as_deref(), Some("q,imdbid"));
        assert_eq!(params("book-search"), None);
        let music = parse_caps(
            br#"<caps><searching><search available="yes"/><music-search available="yes" supportedParams="q,artist"/>
                <audio-search available="yes"/></searching></caps>"#,
        )
        .unwrap();
        assert_eq!(music.modes.len(), 2, "one function under two names");
        assert_eq!(music.mode("audio-search").unwrap().params, ["q", "artist"]);
        // An empty list is the indexer's own word: it takes nothing.
        let none = parse_caps(br#"<caps><searching><search available="yes" supportedParams=""/></searching></caps>"#);
        assert!(none.unwrap().mode("search").unwrap().params.is_empty());
    }

    #[test]
    fn caps_garbage_is_invalid() {
        assert_eq!(parse_caps(b"<caps></caps>"), Err(ParseError::Invalid));
        assert_eq!(parse_caps(b"<html/>"), Err(ParseError::Invalid));
        assert_eq!(parse_caps(b"<error code=\"101\" description=\"x\"/>"), Err(ParseError::Api { code: 101 }));
    }

    #[test]
    fn written_text_is_escaped() {
        let p = Page {
            offset: 0,
            total: 1,
            releases: vec![Release {
                title: "a <b> & \"c\"\u{1}".into(),
                guid: "g".into(),
                link: "https://x/1".into(),
                size: 1,
                ..Release::default()
            }],
        };
        let out = page_xml(&p, true, |_| "https://p/dl/1?a=1&b=2".into());
        assert!(out.contains("<title>a &lt;b&gt; &amp; &quot;c&quot;</title>"));
        assert!(out.contains("https://p/dl/1?a=1&amp;b=2"));
        parse_page(out.as_bytes()).unwrap();
    }
}
