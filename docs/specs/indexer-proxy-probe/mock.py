"""Mock Newznab/Torznab indexer + request recorder for the indexer-proxy probe.

Not part of predatarr. Serves http on :8080 and https (self-signed) on :8443.
Paths: /ok/api, /rl429/api, /rl503/api, /err100/api, /redirect/api, /textonly/api (behaviour per prefix),
/flip*/api (behaviour set at run time with /_mode?p=flipX&m=),
/german/api (names a release by its German title and ignores ids; language-titles e2e),
/paged/api (full pages; release-filter paging probe),
/attrs/api, /attrsmulti/api and /attrsnzb/api (the items set with /_mode?p=attrs&m=<JSON>, as Torznab or Newznab, each with its own guids; release-filter
attribute probe),
/magnets/api (one release per way a torrent indexer hands out magnets; magnet e2e),
/dl/<n> (a fake .torrent), /file/<n> (a .torrent an *arr can read), /tomagnet/<n> (a redirect to a magnet),
/broken/<n> (a failing download), /_log (JSON of every request seen), /_reset.
"""
import hashlib, json, ssl, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit, parse_qs

LOG = []
MODE = {}  # behaviour of /flip*/, set with /_mode?p=flipA&m=ok|rl429|rl503|err100
CAPS = """<?xml version="1.0" encoding="UTF-8"?>
<caps><server title="mock"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/>
<tv-search available="yes" supportedParams="q,season,ep,tvdbid,imdbid"/>
<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/></searching>
<categories><category id="2000" name="Movies"><subcat id="2040" name="Movies/HD"/></category>
<category id="5000" name="TV"><subcat id="5040" name="TV/HD"/><subcat id="5070" name="TV/Anime"/></category></categories></caps>"""


def asks_for_the_matrix(q):
    return q.get("tmdbid") == "603" or q.get("imdbid", "").endswith("0133093") or "matrix" in q.get("q", "").lower()


def results(host, q):
    # A search for the E2E's film finds it: predatarr drops other titles from an id search's answer, and
    # an empty answer sends Radarr on to a second search by text.
    movie = "The.Matrix.1999.1080p.BluRay.x264-GRP" if asks_for_the_matrix(q) else "Some.Movie.2020.1080p.BluRay.x264-GRP"
    # Radarr keeps one release per guid, and the E2E has Prowlarr ask this mock too.
    prefix = "prowlarr-" if q.get("apikey", "").startswith("PROWLARR") else ""
    items = ""
    for i, (t, cat) in enumerate([(movie, 2040), ("Some.Show.S01E01.1080p.WEB.h264-GRP", 5040)]):
        items += f"""<item><title>{t}</title><guid>{prefix}mock-{i}</guid><link>http://{host}/dl/{i}?apikey=UPSTREAMSECRET</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{1500000000+i}</size><category>{cat}</category>
<enclosure url="http://{host}/dl/{i}?apikey=UPSTREAMSECRET" length="{1500000000+i}" type="application/x-bittorrent"/>
<torznab:attr name="category" value="{cat}"/><torznab:attr name="seeders" value="12"/><torznab:attr name="peers" value="14"/>
<torznab:attr name="infohash" value="{i:040x}"/></item>"""
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>mock</title>{items}</channel></rss>"""


def t_is_search(q):
    return q.get("t", "") in ("search", "tvsearch", "movie")


def item(host, guid, title, cat=2040, tmdbid=None):
    id_attr = f'<torznab:attr name="tmdbid" value="{tmdbid}"/>' if tmdbid else ""
    return f"""<item><title>{title}</title><guid>{guid}</guid><link>http://{host}/dl/0?apikey=UPSTREAMSECRET</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>{cat}</category>
<enclosure url="http://{host}/dl/0?apikey=UPSTREAMSECRET" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="{cat}"/><torznab:attr name="seeders" value="12"/><torznab:attr name="peers" value="14"/>
<torznab:attr name="infohash" value="{hashlib.sha1(guid.encode()).hexdigest()}"/>{id_attr}</item>"""


def magnet(name):
    return f"magnet:?xt=urn:btih:{hashlib.sha1(name.encode()).hexdigest()}&amp;dn={name}&amp;tr=http%3A%2F%2Ftracker%3A1%2Fannounce"


def magnets(host, q):
    """One release per way of handing out a magnet, for the film or the episode searched (magnet e2e)."""
    tv = q.get("t") == "tvsearch"
    cat, ids = (5040, '<torznab:attr name="tvdbid" value="81189"/>') if tv else (2040, '<torznab:attr name="tmdbid" value="603"/>')
    base = "Breaking.Bad.S01E01" if tv else "The.Matrix.1999"
    out = []
    for way, source, link, attr in [
        ("both", "BluRay", f"http://{host}/file/1?apikey=UPSTREAMSECRET", magnet("both")),  # a file, and a magnet beside it
        ("only", "WEBRip", magnet("only"), None),  # no file at all
        ("redirect", "HDTV", f"http://{host}/tomagnet/1?apikey=UPSTREAMSECRET", None),  # the file link leads to a magnet
        ("broken", "WEB-DL", f"http://{host}/broken/1?apikey=UPSTREAMSECRET", magnet("broken")),  # the file fails
    ]:
        a = f'<torznab:attr name="magneturl" value="{attr}"/>' if attr else ""
        out.append(f"""<item><title>{base}.1080p.{source}.x264-{way.upper()}</title><guid>{way}-{cat}</guid><link>{link}</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>1500000000</size><category>{cat}</category>
<enclosure url="{link}" length="1500000000" type="application/x-bittorrent"/>
<torznab:attr name="category" value="{cat}"/><torznab:attr name="seeders" value="12"/><torznab:attr name="peers" value="14"/>{ids}{a}</item>""")
    return feed(out)


def torrent_file():
    info = b"d6:lengthi1e4:name1:a12:piece lengthi16384e6:pieces20:" + bytes(20) + b"e"
    return b"d8:announce20:http://tracker:1/ann4:info" + info + b"e"


def feed(items):
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>mock</title>{"".join(items)}</channel></rss>"""


def german(h, q, host):
    """An indexer that names German releases by their German title (language-titles e2e).

    An id search yields a full page of releases under other names (the *arr asks for page 2 when a page is
    full), tagged with the searched id and of the film's year: predatarr keeps those, where it drops other
    titles without an id or from another year, and the E2E needs a page larger than `limit` to reach
    Radarr. Then the text search "Die Matrix" yields the German release, a bare RSS poll one unrelated release (the *arr
    refuses an indexer whose test search is empty), page 2 is empty.
    """
    if int(q.get("offset", "0") or 0) >= 100:
        return h.reply(200, feed([]))
    text = q.get("q", "").strip().lower()
    if text == "die matrix":
        return h.reply(200, feed([item(host, "de-matrix", "Die.Matrix.1999.German.DL.1080p.BluRay.x264-GRP")]))
    if text:
        return h.reply(200, feed([]))
    if "tmdbid" in q or "imdbid" in q:
        tmdbid = q.get("tmdbid")
        return h.reply(200, feed([item(host, f"junk-{i}", f"Junk.Movie.{i}.1999.1080p.BluRay.x264-GRP", tmdbid=tmdbid) for i in range(100)]))
    return h.reply(200, feed([item(host, "junk-rss", "Junk.Movie.RSS.2020.1080p.BluRay.x264-GRP")]))


def paged(h, q, host):
    """Full pages for the release-filter paging probe (docs/specs/release-filter.md P2, P3).

    A search with an id or q has 1 500 results, served `limit` at a time. RSS is a feed of releases,
    newest first, one minute apart; `/_mode?p=pagednew&m=N` puts N newer releases on top of it.
    """
    off, lim = int(q.get("offset", "0") or 0), min(int(q.get("limit", "100") or 100), 100)
    cat = 5040 if q.get("t") == "tvsearch" else 2040
    if any(k in q for k in ("q", "imdbid", "tmdbid", "tvdbid")):
        return h.reply(200, feed([item(host, f"pg-{n}", f"Paged.Movie.{n}.2020.1080p.BluRay.x264-GRP", cat)
                                  for n in range(off, min(off + lim, 1500))]))
    top = 10_000 + int(MODE.get("pagednew", "0"))
    items = []
    for k in range(off, off + lim):
        n = top - k
        date = time.strftime("%a, %d %b %Y %H:%M:%S +0000", time.gmtime(1_790_000_000 + n * 60))
        items.append(item(host, f"rss-{n}", f"Rss.Movie.{n}.2020.1080p.BluRay.x264-GRP", cat).replace(
            "Mon, 19 Oct 2026 10:00:00 +0000", date))
    return h.reply(200, feed(items))


def attrs(h, host, ns, prefix):
    """The items of `/_mode?p=attrs&m=<JSON list>` for every request but caps (release-filter attribute probe).

    Each item: {"guid", "title", "cat", "attrs": [[name, value], ...], "elements": [[tag, text], ...]}. `ns` is
    torznab or newznab; a Newznab item has an nzb enclosure.
    """
    out = []
    for it in json.loads(MODE.get("attrs", "[]")):
        enc = "application/x-bittorrent" if ns == "torznab" else "application/x-nzb"
        a = "".join(f'<{ns}:attr name="{esc(k)}" value="{esc(v)}"/>' for k, v in it.get("attrs", []))
        e = "".join(f"<{k}>{esc(v)}</{k}>" for k, v in it.get("elements", []))
        out.append(f"""<item><title>{esc(it["title"])}</title><guid>{prefix}-{esc(it["guid"])}</guid>
<link>http://{host}/dl/0?apikey=UPSTREAMSECRET</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate>
<size>1500000000</size><category>{it.get("cat", 2040)}</category>
<enclosure url="http://{host}/dl/0?apikey=UPSTREAMSECRET" length="1500000000" type="{enc}"/>
<{ns}:attr name="category" value="{it.get("cat", 2040)}"/><{ns}:attr name="size" value="1500000000"/>
<{ns}:attr name="seeders" value="12"/><{ns}:attr name="peers" value="14"/>
<{ns}:attr name="infohash" value="{hashlib.sha1((prefix + it["guid"]).encode()).hexdigest()}"/>{a}{e}</item>""")
    url = "http://torznab.com/schemas/2015/feed" if ns == "torznab" else "http://www.newznab.com/DTD/2010/feeds/attributes/"
    return h.reply(200, f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:{ns}="{url}"><channel><title>mock</title>{"".join(out)}</channel></rss>""")


def esc(v):
    return str(v).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def reply(self, code, body, ctype="application/xml", extra=None):
        b = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(b)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        u = urlsplit(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query, keep_blank_values=True).items()}
        if u.path == "/_log":
            return self.reply(200, json.dumps(LOG), "application/json")
        if u.path == "/_mode":
            MODE[q["p"]] = q.get("m", "ok")
            return self.reply(200, MODE[q["p"]], "text/plain")
        if u.path == "/_reset":
            LOG.clear()
            return self.reply(200, "ok", "text/plain")
        hdr = {k.lower(): v for k, v in self.headers.items() if k.lower() in ("user-agent", "accept", "accept-encoding", "authorization", "x-api-key", "host")}
        LOG.append({"t": round(time.time(), 2), "tls": isinstance(self.connection, ssl.SSLSocket), "path": u.path, "query": q, "headers": hdr})
        host = self.headers.get("Host", "mock")
        if u.path.startswith("/dl/"):
            return self.reply(200, b"d8:announce3:fooe", "application/x-bittorrent")
        if u.path.startswith("/file/"):
            return self.reply(200, torrent_file(), "application/x-bittorrent")
        if u.path.startswith("/tomagnet/"):
            return self.reply(302, "", "text/plain", {"Location": magnet("redirect").replace("&amp;", "&")})
        if u.path.startswith("/broken/"):
            return self.reply(500, "broken", "text/plain")
        mode = u.path.split("/")[1]
        if mode.startswith("flip"):
            mode = MODE.get(mode, "ok")
        if mode == "german" and t_is_search(q):
            return german(self, q, host)
        if mode == "paged" and t_is_search(q):
            return paged(self, q, host)
        if mode == "magnets" and t_is_search(q):
            return self.reply(200, magnets(host, q))
        t = q.get("t", "")
        if mode in ("attrs", "attrsmulti", "attrsnzb") and t != "caps":
            return attrs(self, host, "newznab" if mode == "attrsnzb" else "torznab", mode)
        if t == "caps":
            if mode == "textonly":  # caps that offer no id search: the *arr must fall back to q=
                return self.reply(200, CAPS.replace(',tvdbid,imdbid', '').replace('q,imdbid,tmdbid', 'q').replace(',tvdbid', ''))
            return self.reply(200, CAPS)
        mode, _, arg = mode.partition(":")  # e.g. rl429:1800 = Retry-After 1800
        if mode == "rl429":
            return self.reply(429, "<error code='429' description='Request limit reached'/>", extra={"Retry-After": arg or "600"})
        if mode == "rl503":
            return self.reply(503, "busy", "text/plain", {"Retry-After": arg or "600"})
        if mode == "err100":
            return self.reply(200, "<error code='100' description='Incorrect user credentials'/>")
        if mode == "textonly":
            mode = "ok"
        if mode == "redirect":
            return self.reply(302, "", "text/plain", {"Location": "/ok/api?t=caps"})
        if t in ("search", "tvsearch", "movie"):
            return self.reply(200, results(host, q))
        self.reply(400, "<error code='202' description='No such function'/>")


def serve(port, tls):
    s = ThreadingHTTPServer(("0.0.0.0", port), H)
    if tls:
        c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        c.load_cert_chain("/tmp/tls/cert.pem", "/tmp/tls/key.pem")
        s.socket = c.wrap_socket(s.socket, server_side=True)
    s.serve_forever()


threading.Thread(target=serve, args=(8443, True), daemon=True).start()
serve(8080, False)
