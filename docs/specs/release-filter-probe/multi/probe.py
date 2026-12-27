"""What Radarr and Sonarr read as the languages of a MULTi release, by the `language` attributes of its feed
(docs/specs/indexer-proxy.md §5.13). Run by probe.sh, which names the containers as `app:version` arguments
and mounts their /config below /work. This process is also the indexer they ask. The library holds one
Japanese movie or series, so that the original language is told apart from the usual English."""
import datetime
import json
import os
import sqlite3
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = {"radarr": 7878, "sonarr": 8989}
CASES = [  # words of the title, `language` attributes of the feed
    ("MULTi", []),
    ("MULTi", ["French"]),
    ("MULTi", ["Japanese", "French"]),
    ("MULTi", ["Original", "French"]),
    ("MULTi", ["Original"]),
    ("MULTi.VFF", []),
    ("MULTi.FRENCH", []),
    ("MULTi.FRENCH", ["Japanese", "French"]),
    ("MULTi.German", []),
    ("MULTi", ["Portuguese (Brazil)", "Japanese"]),
    ("MULTi", ["Spanish (Latino)", "Japanese"]),
    ("MULTi", ["Flemish", "Japanese"]),
    ("MULTi", ["Persian", "Japanese"]),
]


class Mock(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        query = dict(urllib.parse.parse_qsl(url.query))
        app, protocol = url.path.strip("/").split("/")[:2]
        if query.get("t") == "caps":
            body = ('<caps><limits max="1000" default="1000"/><searching><search available="yes" supportedParams="q"/>'
                    '<tv-search available="yes" supportedParams="q,season,ep,tvdbid"/>'
                    '<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/></searching><categories>'
                    '<category id="2000" name="Movies"/><category id="5000" name="TV"/></categories></caps>')
        else:
            category = 2000 if app == "radarr" else 5000
            kind = "bittorrent" if protocol == "torznab" else "nzb"
            date = datetime.datetime.now(datetime.UTC).strftime("%a, %d %b %Y %H:%M:%S +0000")
            items = "".join(
                f'<item><title>Kestrel.Harbor.{"2001" if app == "radarr" else "S01E01"}.{words}.1080p.WEB.H264-GRP</title>'
                f'<guid isPermaLink="false">{protocol}/{i}</guid><link>http://probe:8080/{protocol}/{i}</link>'
                f'<pubDate>{date}</pubDate><size>3000000000</size>'
                f'<enclosure url="http://probe:8080/{protocol}/{i}" length="3000000000" type="application/x-{kind}"/>'
                + "".join(f'<x:attr name="{n}" value="{v}"/>' for n, v in
                          [("category", category), ("size", 3000000000), ("seeders", 9), ("peers", 9)] + [("language", v) for v in attrs])
                + "</item>"
                for i, (words, attrs) in enumerate(CASES)) if not int(query.get("offset", 0)) else ""
            space = "http://torznab.com/schemas/2015/feed" if protocol == "torznab" else "http://www.newznab.com/DTD/2010/feeds/attributes/"
            prefix = "torznab" if protocol == "torznab" else "newznab"
            body = f'<rss version="2.0" xmlns:{prefix}="{space}"><channel>{items}</channel></rss>'.replace("x:attr", f"{prefix}:attr")
        body = ('<?xml version="1.0" encoding="UTF-8"?>' + body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/xml; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def fill(db, table, values):
    """Insert a row: `values` for the columns this version has, something empty for its other required ones."""
    row = {}
    for _, name, kind, required, default, _ in db.execute(f'PRAGMA table_info("{table}")').fetchall():
        if name in values:
            row[name] = values[name]
        elif required and default is None:
            row[name] = 0 if kind in ("INTEGER", "NUMERIC") else "[]"
    names = ", ".join(f'"{n}"' for n in row)
    db.execute(f'INSERT INTO "{table}" ({names}) VALUES ({", ".join("?" * len(row))})', list(row.values()))


def call(app, version, method, path, body=None):
    request = urllib.request.Request(
        f"http://{app}-{version}:{PORT[app]}/api/v3{path}", method=method,
        headers={"X-Api-Key": os.environ["KEY"], "Content-Type": "application/json"},
        data=None if body is None else json.dumps(body).encode())
    try:
        with urllib.request.urlopen(request, timeout=300) as answer:
            text = answer.read()
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"{app} {version}: {method} {path}: {e.code} {e.read().decode()[:400]}") from None
    return json.loads(text) if text else None


def library(app, version):
    db = sqlite3.connect(f"/work/{app}-{version}/{app}.db", timeout=30)
    then = "2001-03-01 20:00:00Z"
    both = {"Id": 1, "Title": "Kestrel Harbor", "SortTitle": "kestrel harbor", "CleanTitle": "kestrelharbor", "OriginalLanguage": 8,
            "Year": 2001, "Runtime": 50, "Ratings": "{}", "LastInfoSync": then, "Added": then, "Path": "/config/1", "Monitored": 1,
            "QualityProfileId": 1}
    if app == "radarr":
        fill(db, "MovieMetadata", both | {
            "TmdbId": 901, "OriginalTitle": "Kestrel Harbor", "CleanOriginalTitle": "kestrelharbor", "Status": 3,
            "InCinemas": then, "DigitalRelease": then, "PhysicalRelease": then})
        fill(db, "Movies", both | {"MinimumAvailability": 1, "MovieMetadataId": 1})
    else:
        fill(db, "Series", both | {
            "TvdbId": 901, "TitleSlug": "kestrel-harbor", "Status": 1, "SeasonFolder": 1, "SeriesType": 0, "FirstAired": then,
            "Seasons": json.dumps([{"seasonNumber": 1, "monitored": True, "images": []}])})
        fill(db, "Episodes", {
            "Id": 1, "SeriesId": 1, "SeasonNumber": 1, "EpisodeNumber": 1, "Title": "Part 1", "Monitored": 1, "Runtime": 50,
            "EpisodeFileId": 0, "Ratings": "{}", "AirDateUtc": then, "AirDate": then[:10]})
    db.commit()
    db.close()


def main():
    threading.Thread(target=ThreadingHTTPServer(("", 8080), Mock).serve_forever, daemon=True).start()
    answers = {}
    for app, version in (a.split(":") for a in sys.argv[1:]):
        for _ in range(180):
            try:
                assert call(app, version, "GET", "/system/status")["version"] == version
                break
            except (OSError, RuntimeError):
                time.sleep(1)
        else:
            sys.exit(f"{app} {version} did not start")
        library(app, version)
        for schema in call(app, version, "GET", "/indexer/schema"):
            if (kind := schema["implementation"].lower()) not in ("newznab", "torznab") or schema.get("presets") is None:
                continue
            schema |= {"name": kind, "enableRss": True, "enableAutomaticSearch": True, "enableInteractiveSearch": True}
            category = [2000 if app == "radarr" else 5000]
            values = {"baseUrl": f"http://probe:8080/{app}/{kind}", "apiKey": "x", "categories": category}
            for field in schema["fields"]:
                field["value"] = values.get(field["name"], field.get("value"))
            call(app, version, "POST", "/indexer?forceSave=true", schema)
        for where, query in (("search", "?movieId=1" if app == "radarr" else "?episodeId=1"), ("rss", "")):
            found = {r["guid"]: sorted(l["name"] for l in r["languages"]) for r in call(app, version, "GET", f"/release{query}")}
            for kind in ("newznab", "torznab"):
                answers.setdefault((app, tuple(str(found.get(f"{kind}/{i}")) for i in range(len(CASES)))), []).append(f"{version} {kind} {where}")
    for (app, languages), who in answers.items():
        print(f"\nFINDING {app}, original language Japanese: {'; '.join(who)}")
        for (words, attrs), read in zip(CASES, languages):
            print(f"    {words:13} feed {str(attrs):39} {read}")


main()
