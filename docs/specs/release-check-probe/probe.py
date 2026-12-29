"""What Radarr and Sonarr do with `POST /api/v3/release` for a release that an interactive search listed
(docs/SPEC.md §6.4). Run by probe.sh, which names the containers as `app:version` arguments. This process
is also the Newznab indexer, and the download client is a black hole: a folder the *arr writes the NZB to."""
import json
import os
import sys
import threading
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer

sys.path.insert(0, "/limits")
import record

NZB = ('<?xml version="1.0" encoding="UTF-8"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1000000000" '
       'subject="&quot;a.mkv&quot; yEnc (1/1)"><groups><group>alt.binaries.test</group></groups><segments>'
       '<segment bytes="700000" number="1">a@b</segment></segments></file></nzb>').encode()


class Indexer(record.Mock):
    def do_GET(self):
        if not self.path.endswith(".nzb"):
            return super().do_GET()
        gone = "/1/1.nzb" in self.path
        self.send_response(404 if gone else 200)
        self.send_header("Content-Length", "0" if gone else str(len(NZB)))
        self.end_headers()
        if not gone:
            self.wfile.write(NZB)


def post(arr, body):
    request = urllib.request.Request(
        f"http://{arr.key}:{record.PORT[arr.app]}/api/v3/release", method="POST",
        headers={"X-Api-Key": os.environ["KEY"], "Content-Type": "application/json"}, data=json.dumps(body).encode())
    try:
        with urllib.request.urlopen(request, timeout=60) as answer:
            return answer.status
    except urllib.error.HTTPError as e:
        return e.code


def probe(arr):
    arr.setup()
    movies = arr.app == "radarr"
    hole = next(c for c in arr.call("GET", "/downloadclient/schema") if c["implementation"] == "UsenetBlackhole")
    hole |= {"name": "hole", "enable": True}
    for field in hole["fields"]:
        field["value"] = {"nzbFolder": "/config/nzb", "watchFolder": "/config/done"}.get(field["name"], field.get("value"))
    name = "Kestrel.Harbor." + ("2001" if movies else "S01E01") + ".German.DL.720p.BluRay.x264-GRP"
    items = [(name, 3 << 30), (name.replace("GRP", "GONE"), 3 << 30)]
    record.FEEDS[f"{arr.key}/1"] = items
    query = "?movieId=1" if movies else "?episodeId=2"
    listed = {r["title"]: r for r in arr.call("GET", f"/release{query}")}
    good, gone = (listed[t] for t, _ in items)
    body = lambda r: {"guid": r["guid"], "indexerId": r["indexerId"]}
    print(f"\n{arr.app} {arr.version}: listed, rejected: {good['rejected']} {good['rejections']}")
    print("  no download client:          ", post(arr, body(good)))
    arr.call("POST", "/downloadclient?forceSave=true", hole)
    print("  the indexer has lost the NZB:", post(arr, body(gone)))
    print("  a release it never listed:   ", post(arr, {"guid": "never", "indexerId": good["indexerId"]}))
    print("  guid and indexerId alone:    ", post(arr, body(good)))
    events = arr.call("GET", "/history/since?date=2001-01-01T00:00:00Z")
    item = "movieId" if movies else "episodeId"
    print("  the history right after:     ", [(e["eventType"], e[item], e["sourceTitle"] == name, bool(e.get("downloadId"))) for e in events])


threading.Thread(target=ThreadingHTTPServer(("", 8080), Indexer).serve_forever, daemon=True).start()
for target in sys.argv[1:]:
    probe(record.Arr(*target.split(":")))
