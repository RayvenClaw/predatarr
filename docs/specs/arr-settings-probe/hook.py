"""Mock webhook receiver for the *arr settings probe. Logs every request under /hook/; /_log, /_reset and
/_status?code=N control it; /x.nzb serves a minimal NZB for pushed releases."""
import json, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG, LOCK, STATE = [], threading.Lock(), {"code": 200, "delay": 0}
NZB = (b'<?xml version="1.0" encoding="utf-8"?>\n<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">'
       b'<file poster="p" date="1700000000" subject="probe"><groups><group>alt.binaries.test</group></groups>'
       b'<segments><segment bytes="100" number="1">probe@probe</segment></segments></file></nzb>')


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def reply(self, code, body=b"", ctype="application/json"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def handle_any(self):
        u = urllib.parse.urlparse(self.path)
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/_log":
            with LOCK:
                return self.reply(200, json.dumps(LOG).encode())
        if u.path == "/_reset":
            with LOCK:
                LOG.clear()
            return self.reply(200)
        if u.path == "/_status":
            STATE["code"] = int(q.get("code", 200))
            STATE["delay"] = float(q.get("delay", 0))
            return self.reply(200)
        if u.path.endswith(".nzb"):
            return self.reply(200, NZB, "application/x-nzb")
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n) if n else b""
        try:
            body = json.loads(raw) if raw else None
        except ValueError:
            body = raw.decode(errors="replace")[:2000]
        with LOCK:
            LOG.append({"t": time.time(), "method": self.command, "path": u.path, "query": q,
                        "headers": {k.lower(): v for k, v in self.headers.items()}, "bytes": len(raw), "body": body})
        time.sleep(STATE["delay"])
        self.reply(STATE["code"], b"{}")

    do_GET = do_POST = do_PUT = handle_any


ThreadingHTTPServer(("0.0.0.0", 8080), H).serve_forever()
