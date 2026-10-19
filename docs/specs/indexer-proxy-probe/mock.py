"""Mock Newznab/Torznab indexer + request recorder for the indexer-proxy probe.

Not part of predatarr. Serves http on :8080 and https (self-signed) on :8443.
Paths: /ok/api, /rl429/api, /rl503/api, /err100/api, /redirect/api, /textonly/api (behaviour per prefix),
/flip*/api (behaviour set at run time with /_mode?p=flipX&m=),
/dl/<n> (a fake .torrent), /_log (JSON of every request seen), /_reset.
"""
import json, ssl, threading, time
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


def results(host):
    items = ""
    for i, (t, cat) in enumerate([("Some.Movie.2020.1080p.BluRay.x264-GRP", 2040), ("Some.Show.S01E01.1080p.WEB.h264-GRP", 5040)]):
        items += f"""<item><title>{t}</title><guid>mock-{i}</guid><link>http://{host}/dl/{i}?apikey=UPSTREAMSECRET</link>
<pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{1500000000+i}</size><category>{cat}</category>
<enclosure url="http://{host}/dl/{i}?apikey=UPSTREAMSECRET" length="{1500000000+i}" type="application/x-bittorrent"/>
<torznab:attr name="category" value="{cat}"/><torznab:attr name="seeders" value="12"/><torznab:attr name="peers" value="14"/>
<torznab:attr name="infohash" value="{i:040x}"/></item>"""
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>mock</title>{items}</channel></rss>"""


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
        mode = u.path.split("/")[1]
        if mode.startswith("flip"):
            mode = MODE.get(mode, "ok")
        t = q.get("t", "")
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
            return self.reply(200, results(host))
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
