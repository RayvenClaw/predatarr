"""What each version of Radarr and Sonarr answers about the size of a release and about release profiles
(docs/specs/release-filter.md §13 P19, P20). Run by probe.sh, which names the containers as `app:version`
arguments, oldest first, and mounts their /config below /work. This process is also the Newznab indexer
they search. Writes /out/filter-limits.json and prints what the versions answer differently.

The library is written into each database: what the *arr decides then depends on nothing outside, and the
runtimes, tags and air dates are the ones the questions need."""
import collections
import datetime
import json
import os
import re
import sqlite3
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from xml.sax.saxutils import escape

PORT = {"radarr": 7878, "sonarr": 8989}
MB = 1 << 20
TB = 1 << 40
FEEDS = {}  # "app-version/indexer" -> [(title, size)]

# Quality -> (minSize, maxSize) in MB per minute. Fractions show where the *arr round.
DEFINITIONS = {
    "WEBDL-1080p": (10.3, 33.35),
    "WEBRip-1080p": (5, 5.1),
    "Bluray-1080p": (0.7, None),
    "HDTV-1080p": (0, 20.7),
    "HDTV-720p": (None, 0),
    "Unknown": (1, 20),
}
NAMES = {
    "WEBDL-1080p": "1080p.WEB-DL.x264-GRP",
    "WEBRip-1080p": "1080p.WEBRip.x264-GRP",
    "Bluray-1080p": "1080p.BluRay.x264-GRP",
    "HDTV-1080p": "1080p.HDTV.x264-GRP",
    "HDTV-720p": "720p.HDTV.x264-GRP",
    "Unknown": "GRP",
}
MOVIES = [  # title, runtime
    ("Kestrel Harbor", 97),
    ("Lantern Quarry", 0),
]
# title, runtime, type, [(season, episode, absolute, runtime, hours after the season's first episode)]
SERIES = [
    ("Kestrel Harbor", 40, 0, [(0, 1, None, 30, 0), (1, 1, None, 47, 0), (1, 2, None, 43, 168), (1, 3, None, 0, 336),
                               (2, 1, None, 50, 0), (2, 2, None, 0, 168), (3, 1, None, 0, 0), (3, 2, None, 0, 168)]),
    ("Lantern Quarry", 0, 0, [(0, 1, None, 0, 0), (1, 1, None, 0, 0), (1, 2, None, 0, 5), (1, 3, None, 0, 168),
                              (2, 1, None, 0, 0), (2, 2, None, 0, 23), (3, 1, None, 50, 0), (3, 2, None, 0, 168)]),
    ("Marble Orchard", 24, 2, [(1, 1, 1, 24, 0), (1, 2, 2, 25, 168), (1, 3, 3, 0, 336)]),
]
SHAPES = {  # series -> [(name, query)]
    "Kestrel Harbor": [("S01E01", (1, 1)), ("S01E02", (1, 2)), ("S01E03", (1, 3)), ("S01E01E02", (1, 1)),
                       ("S01E01-E03", (1, 1)), ("S01E02E03", (1, 2)), ("S01", (1, None)), ("S02", (2, None)),
                       ("S02E02", (2, 2)), ("S03E01", (3, 1)), ("S03", (3, None)), ("S00E01", (0, 1)),
                       ("S01-S02", (1, None)), ("S01E01.S01E02", (1, 1)), ("S01E01.Special", (1, 1)), ("S01E01.OVA", (1, 1)),
                       ("S01E01.Extras", (1, 1)), ("S01.Extras", (1, None))],
    "Lantern Quarry": [("S01E01", (1, 1)), ("S01E02", (1, 2)), ("S01E03", (1, 3)), ("S01E01E02", (1, 1)),
                       ("S01", (1, None)), ("S02", (2, None)), ("S02E02", (2, 2)), ("S03E01", (3, 1)),
                       ("S03E02", (3, 2)), ("S03", (3, None)), ("S00E01", (0, 1))],
    "Marble Orchard": [("- 01", (1, 1)), ("- 03", (1, 3)), ("- 01-02", (1, 1)), ("S01E01", (1, 1)), ("S01", (1, None)),
                       ("- 01v2", (1, 1)), ("- 01 OVA", (1, 1)), ("- 01 Special", (1, 1)), ("- OVA 01", (1, 1))],
}
TERM_TITLES = [
    "German.DL.1080p.WEB-DL.x264-GRP",
    "GERMAN 1080p BluRay x264-GRP",
    "French.1080p.WEB-DL.H.264-german",
    "1080p.WEB-DL.x264-Grp.mkv",
    "Köln.1080p.WEB-DL.x264-GRP",
    "KÖLN.STRASSE.İzmir.1080p.WEB-DL.x264-GRP",
    "1080p_WEB-DL_x264-[GRP]",
    "a/b & c.1080p.WEB-DL.x264-GRP",
]
TERMS = [
    ["german"], ["GERMAN"], ["german", "bluray"], ["nothing", "never"], ["x264-grp"], ["bluray.x264"], ["web dl"],
    ["german,bluray"], [" german"], ["german "], ["dl "], [" "], ["[grp]"], ["a/b"], ["b & c"], [".mkv"], ["vesper"],
    ["köln"], ["KÖLN"], ["straße"], ["izmir"], ["ı"],
    ["/german/"], ["/German/"], ["/german/i"], ["/GERMAN/I"], ["/bluray.x264/i"], ["/web.dl/i"], ["/^german/i"],
    ["/^vesper/i"], ["/grp$/i"], ["/GRP$/"], ["/german/m"], ["/german/s"], ["/german/x"], ["/g e r m a n/ix"],
    ["/german/g"], ["/german/ig"], ["/german"], ["german/"], ["german/i"], ["/a/b/"], ["/a\\/b/"], ["//"], ["/"], ["/./"],
    ["/(?<=\\.)dl(?=\\.)/i"], ["/(?<!web-)dl/i"], ["/\\bdl\\b/i"], ["/k\\wln/i"], ["/KÖLN/i"], ["/ german/i"], [" /german/i"],
    ["/german/i "], ["/ger(man/i"], ["/[a-z-[aeiou]]{3}-/i"], ["/(?i)german/"], ["/german|bluray/i"], ["/german/i", "never"],
    ["a/b/"], ["x /german/i"], ["/german/i x"], ["/german/ i"], ["never", "/ger(man/i"], ["german", "/ger(man/i"], ["/ger(man/i", "german"],
]


# The items of the questions about terms, none of whose names holds one of the terms by itself.
CASES = [f"Vesper {a}{b}" for a in "QXZK" for b in "acefhijkoqrstuvwxyz"] + [f"Hollow {a}{b}" for a in "QXZK" for b in "acefhijkoqrstuvwxyz"]
CASES = CASES[:2 * len(TERMS)]


class Mock(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        query = dict(urllib.parse.parse_qsl(url.query))
        key = url.path.strip("/").removesuffix("/api")
        if query.get("t") == "caps":
            body = ('<caps><limits max="1000" default="1000"/><searching><search available="yes" supportedParams="q"/>'
                    '<tv-search available="yes" supportedParams="q,season,ep,tvdbid"/>'
                    '<movie-search available="yes" supportedParams="q,imdbid,tmdbid"/></searching><categories>'
                    '<category id="2000" name="Movies"/><category id="5000" name="TV"/></categories></caps>')
        else:
            items = FEEDS.get(key) or [("Nothing.2000.1080p.WEB-DL.x264-GRP", MB)]
            items = [] if int(query.get("offset", 0)) else items
            category = 2000 if key.startswith("radarr") else 5000
            date = datetime.datetime.now(datetime.UTC).strftime("%a, %d %b %Y %H:%M:%S +0000")
            body = "".join(
                f'<item><title>{escape(title)}</title><guid isPermaLink="false">{key}/{i}</guid>'
                f'<link>http://probe:8080/{key}/{i}.nzb</link><pubDate>{date}</pubDate>'
                f'<enclosure url="http://probe:8080/{key}/{i}.nzb" length="{size}" type="application/x-nzb"/>'
                f'<newznab:attr name="category" value="{category}"/><newznab:attr name="size" value="{size}"/></item>'
                for i, (title, size) in enumerate(items))
            body = ('<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel>'
                    f'<newznab:response offset="0" total="{len(items)}"/>{body}</channel></rss>')
        body = ('<?xml version="1.0" encoding="UTF-8"?>' + body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/xml; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def fill(db, table, values):
    """Insert a row: `values` for the columns this version has, something empty for its other required ones."""
    columns = db.execute(f'PRAGMA table_info("{table}")').fetchall()
    row = {}
    for _, name, kind, required, default, _ in columns:
        if name in values:
            row[name] = values[name]
        elif required and default is None:
            row[name] = 0 if kind in ("INTEGER", "NUMERIC") else "[]"
    names = ", ".join(f'"{n}"' for n in row)
    db.execute(f'INSERT INTO "{table}" ({names}) VALUES ({", ".join("?" * len(row))})', list(row.values()))


class Arr:
    def __init__(self, app, version):
        self.app, self.version, self.key = app, version, f"{app}-{version}"
        self.media = "movie" if app == "radarr" else "series"

    def call(self, method, path, body=None):
        request = urllib.request.Request(
            f"http://{self.key}:{PORT[self.app]}/api/v3{path}", method=method,
            headers={"X-Api-Key": os.environ["KEY"], "Content-Type": "application/json"},
            data=None if body is None else json.dumps(body).encode())
        try:
            with urllib.request.urlopen(request, timeout=300) as answer:
                text = answer.read()
        except urllib.error.HTTPError as e:
            raise RuntimeError(f"{self.key}: {method} {path}: {e.code} {e.read().decode()[:400]}") from None
        return json.loads(text) if text else None

    def wait(self):
        for _ in range(120):
            try:
                assert self.call("GET", "/system/status")["version"] == self.version
                return
            except (OSError, RuntimeError):
                time.sleep(1)
        sys.exit(f"{self.key} did not start")

    def library(self):
        def own(i):
            """The tag of the first item, and one for each question about terms."""
            at = i - 1 - len(MOVIES if self.app == "radarr" else SERIES)
            return f"[{self.tags[0]}]" if i == 1 else f"[{self.tags[2 + at]}]" if at >= 0 else "[]"
        db = sqlite3.connect(f"/work/{self.key}/{self.app}.db", timeout=30)
        long_ago = datetime.datetime(2001, 3, 1, 20)
        when = lambda hours: (long_ago + datetime.timedelta(hours=hours)).strftime("%Y-%m-%d %H:%M:%SZ")
        clean = lambda title: title.lower().replace(" ", "")
        if self.app == "radarr":
            for i, (title, runtime) in enumerate(MOVIES + [(name, 100) for name in CASES], 1):
                fill(db, "MovieMetadata", {
                    "Id": i, "TmdbId": 900 + i, "Title": title, "SortTitle": title.lower(), "CleanTitle": clean(title),
                    "OriginalTitle": title, "CleanOriginalTitle": clean(title), "OriginalLanguage": 1, "Status": 3,
                    "Runtime": runtime, "Year": 2001, "InCinemas": when(0), "DigitalRelease": when(0), "PhysicalRelease": when(0),
                    "Ratings": "{}", "LastInfoSync": when(0)})
                fill(db, "Movies", {
                    "Id": i, "Path": f"/config/{i}", "Monitored": 1, "QualityProfileId": 1, "Added": when(0),
                    "Tags": own(i), "MinimumAvailability": 1, "MovieMetadataId": i})
        else:
            at = 0
            named = [(name, 50, 0, [(1, 1, None, 50, 0)]) for name in CASES]
            for i, (title, runtime, kind, episodes) in enumerate(SERIES + named, 1):
                seasons = sorted({e[0] for e in episodes})
                fill(db, "Series", {
                    "Id": i, "TvdbId": 900 + i, "Title": title, "TitleSlug": title.lower().replace(" ", "-"),
                    "CleanTitle": clean(title), "SortTitle": title.lower(), "Status": 1, "Path": f"/config/{i}", "Monitored": 1,
                    "SeasonFolder": 1, "Runtime": runtime, "SeriesType": kind, "Year": 2001, "QualityProfileId": 1,
                    "Seasons": json.dumps([{"seasonNumber": s, "monitored": True, "images": []} for s in seasons]),
                    "Tags": own(i), "OriginalLanguage": 1, "FirstAired": when(0), "Added": when(0),
                    "Ratings": "{}", "LastInfoSync": when(0)})
                for season, episode, absolute, minutes, hours in episodes:
                    at += 1
                    fill(db, "Episodes", {
                        "Id": at, "SeriesId": i, "SeasonNumber": season, "EpisodeNumber": episode, "Title": f"Part {episode}",
                        "AbsoluteEpisodeNumber": absolute, "Monitored": 1, "Runtime": minutes, "EpisodeFileId": 0, "Ratings": "{}",
                        "AirDateUtc": when(season * 9000 + hours), "AirDate": when(season * 9000 + hours)[:10]})
        db.commit()
        db.close()

    def setup(self):
        self.wait()
        self.tags = [self.call("POST", "/tag", {"label": label})["id"] for label in ["mine", "other"] + [f"case{i}" for i in range(len(CASES))]]
        self.library()
        profile = self.call("GET", "/qualityprofile/1")
        for item in profile["items"]:
            item["allowed"] = True
            for member in item["items"]:
                member["allowed"] = True
        self.call("PUT", "/qualityprofile/1", profile)
        self.definitions = {}
        for d in self.call("GET", "/qualitydefinition"):
            if d["quality"]["name"] in DEFINITIONS:
                d["minSize"], d["maxSize"] = DEFINITIONS[d["quality"]["name"]]
                d["preferredSize"] = d["maxSize"] and (d["minSize"] or 0)
                self.call("PUT", f"/qualitydefinition/{d['id']}", d)
        for d in self.call("GET", "/qualitydefinition"):
            if d["quality"]["name"] in DEFINITIONS:
                self.definitions[d["quality"]["name"]] = [d.get("minSize"), d.get("maxSize")]
        schema = next(i for i in self.call("GET", "/indexer/schema") if i["implementation"] == "Newznab")
        self.indexers = []
        for name in ("1", "2"):
            schema |= {"name": name, "enableRss": True, "enableAutomaticSearch": True, "enableInteractiveSearch": True}
            categories = [2000 if self.app == "radarr" else 5000]
            values = {"baseUrl": f"http://probe:8080/{self.key}/{name}", "apiKey": "x", "categories": categories,
                      "animeCategories": categories}
            for field in schema["fields"]:
                field["value"] = values.get(field["name"], field.get("value"))
            self.indexers.append(self.call("POST", "/indexer?forceSave=true", schema)["id"])

    def ask(self, query, items, second=()):
        """[(indexer, title, size, [rejections about sizes and terms])] in the feed's order."""
        FEEDS[f"{self.key}/1"], FEEDS[f"{self.key}/2"] = list(items), list(second)
        answer = {r["guid"]: r for r in self.call("GET", f"/release{query}")}
        FEEDS.pop(f"{self.key}/1"), FEEDS.pop(f"{self.key}/2")
        out = []
        for indexer, those in (("1", items), ("2", second)):
            for i, (title, size) in enumerate(those):
                release = answer[f"{self.key}/{indexer}/{i}"]
                texts = [r if isinstance(r, str) else r["reason"] for r in release["rejections"]]
                other = [t for t in texts if not re.search(r"smaller than min|larger than max|too big|[Rr]untime|terms|Specification", t)]
                self.others.update(other)
                out.append((indexer, title, size, [t for t in texts if t not in other], release))
        return out

    def item(self, at, season=None, episode=None):
        if self.app == "radarr":
            return f"?movieId={at + 1}"
        if episode is None:
            return f"?seriesId={at + 1}&seasonNumber={season}"
        rows = [(i, e) for i, (_, _, _, episodes) in enumerate(SERIES) for e in episodes]
        return f"?episodeId={next(n for n, (i, e) in enumerate(rows, 1) if (i, e[0], e[1]) == (at, season, episode))}"


def edges(limit, runtime):
    """Sizes around `limit` MB a minute, by each way of rounding it."""
    if not limit or not runtime:
        return set()
    at = {round(limit * MB) * runtime, int(limit * MB) * runtime, round(limit * runtime * MB)}
    return {a + d for a in at for d in (-1, 0, 1)}


def record(arr):
    """The *arr wait two seconds between two requests to an indexer, so as much as possible is asked at once:
    an RSS answer (`GET /release` without an item) judges any number of releases, each for its own item."""
    arr.others = collections.Counter()
    arr.setup()
    movies = arr.app == "radarr"
    out = {"definitions": arr.definitions, "sizes": [], "terms": [], "scopes": [], "maximum": []}
    year = "2001" if movies else "S01E01"
    prefix = f"Kestrel.Harbor.{year}."
    # Sizes: of every shape a far too small and a far too large one, of the plain ones every edge.
    if movies:
        shapes = [(at, title, "2001", arr.item(at), runtime) for at, (title, runtime) in enumerate(MOVIES)]
    else:
        shapes = [(at, title, shape, arr.item(at, *of), 47 if (at, shape) == (0, "S01E01") else 0)
                  for at, (title, *_) in enumerate(SERIES) for shape, of in SHAPES[title]]
    sized, of_item = [], {}
    for at, title, shape, query, runtime in shapes:
        for quality, name in NAMES.items():
            sizes = {0, 1, MB, 500 * TB}
            for limit in DEFINITIONS[quality]:
                sizes |= edges(limit, runtime)
            anime = not movies and SERIES[at][2] == 2 and shape.startswith("-")
            named = f"[GRP] {title} {shape} [{name.removesuffix('-GRP')}]" if anime else f"{title.replace(' ', '.')}.{shape}.{name}"
            those = [(named, size) for size in sorted(sizes)]
            sized += those
            if quality == "WEBDL-1080p" and shape in ("2001", "S01E01", "S02", "- 01"):
                of_item[query] = those
    # Terms: an item, a tag and a release profile for each question.
    cases, termed = [], []
    for i, (terms, field) in enumerate((terms, field) for terms in TERMS for field in ("required", "ignored")):
        cases.append({"item": f"{CASES[i].replace(' ', '.')}.{year}.", "field": field, "terms": terms})
        try:
            made = arr.call("POST", "/releaseprofile", {"name": "probe", "enabled": True, "required": [], "ignored": [], "indexerId": 0,
                                                        "tags": [arr.tags[2 + i]], field: terms})
            cases[-1]["stored"] = made[field]
        except RuntimeError as e:
            cases[-1]["refused"] = re.sub(r"\s+", " ", str(e).split(": ", 2)[2])[:200]
            continue
        termed += [(cases[i]["item"] + t, 1000 * MB, i, t) for t in TERM_TITLES]
    answers = arr.ask("", sized + [t[:2] for t in termed])
    for _, name, size, why, release in answers[:len(sized)]:
        out["sizes"].append({"title": name, "size": size, "quality": release["quality"]["quality"]["name"], "why": why})
    for (_, _, i, title), (*_, why, _) in zip(termed, answers[len(sized):]):
        found = [w for w in why if "terms" in w]
        cases[i].setdefault("rejected", []).append(bool(found))
        if odd := [w for w in why if "Specification" in w]:
            cases[i]["error"] = odd[0]
    out["terms"] = cases
    # A search judges sizes as an RSS poll does.
    said = {(t, s): why for _, t, s, why, _ in answers}
    for query, items in of_item.items():
        for _, title, size, why, _ in arr.ask(query, items):
            assert why == said[title, size], (arr.key, title, size, why, said[title, size])
    # What the lists say that predatarr reads the runtimes from.
    if movies:
        out["listed"] = [[m["title"], m["runtime"]] for m in arr.call("GET", "/movie")[:len(MOVIES)]]
    else:
        series = sorted(arr.call("GET", "/series"), key=lambda s: s["id"])[:len(SERIES)]
        out["listed"] = [[s["title"], s["runtime"], s["useSceneNumbering"], [
            [e["seasonNumber"], e["episodeNumber"], e.get("runtime")] for e in arr.call("GET", f"/episode?seriesId={s['id']}")]]
            for s in series]
    # The *arr's own maximum for every release.
    first = arr.item(0, 1, 1)
    options = arr.call("GET", "/config/indexer")
    arr.call("PUT", f"/config/indexer/{options['id']}", options | {"maximumSize": 1500})
    items = [(prefix + NAMES["Bluray-1080p"], 1500 * MB + d) for d in (-1, 0, 1)] + [(prefix + NAMES["Unknown"], 1501 * MB)]
    out["maximum"] = [{"title": t, "size": s, "why": why} for _, t, s, why, _ in arr.ask(first, items)]
    arr.call("PUT", f"/config/indexer/{options['id']}", options)
    # Which releases a profile is for: by the item's tags and by the indexer.
    mine, other = arr.tags[:2]
    items = [(prefix + NAMES["Bluray-1080p"], 1000 * MB)]
    for name, fields in {
        "tag of the item": {"tags": [mine]}, "another tag": {"tags": [other]}, "both tags": {"tags": [mine, other]},
        "no tag": {}, "off": {"enabled": False}, "second indexer": {"indexerId": arr.indexers[1]},
        "tag and second indexer": {"tags": [mine], "indexerId": arr.indexers[1]},
        "another tag and second indexer": {"tags": [other], "indexerId": arr.indexers[1]},
    }.items():
        made = arr.call("POST", "/releaseprofile", {"name": name, "enabled": True, "required": ["never"], "ignored": [],
                                                    "indexerId": 0, "tags": []} | fields)
        for where, query in (("search", first), ("rss", "")):
            answers = arr.ask(query, items, items)
            out["scopes"].append({"profile": name, "asked": where, "rejected": [bool(why) for *_, why, _ in answers]})
        arr.call("DELETE", f"/releaseprofile/{made['id']}")
    out["titles"] = TERM_TITLES
    print(f"{arr.key}: done", file=sys.stderr, flush=True)
    return out


def main():
    server = ThreadingHTTPServer(("", 8080), Mock)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    arrs = [Arr(*argument.split(":")) for argument in sys.argv[1:]]
    with ThreadPoolExecutor(len(arrs)) as pool:
        answers = list(pool.map(record, arrs))
    out = {}
    for app in PORT:
        those = [(arr.version, answer) for arr, answer in zip(arrs, answers) if arr.app == app]
        if not those:
            continue
        # Every different answer once, with the versions that gave it.
        for arr in arrs:
            if arr.app == app:
                print(f"\n{arr.key} refused other releases for: {dict(arr.others)}")
        grouped = []
        for version, answer in those:
            same = next((g for g in grouped if g["answer"] == answer), None)
            if same:
                same["versions"].append(version)
            else:
                grouped.append({"versions": [version], "answer": answer})
        out[app] = [{"versions": g["versions"]} | g["answer"] for g in grouped]
        print(f"\nFINDING {app}: {len(grouped)} different answers")
        for g in grouped:
            answer = g["answer"]
            print(f"\n  {', '.join(g['versions'])}\n    definitions {answer['definitions']}")
            seen = set()
            for row in answer["sizes"] + answer["maximum"]:
                # The recording has all of them.
                if row.get("quality", "WEBDL-1080p") == "WEBDL-1080p" and (row["title"], str(row["why"])) not in seen:
                    seen.add((row["title"], str(row["why"])))
                    print(f"    {row['title']} | {row['size']} | {row.get('quality')} | {row['why']}")
            for row in answer["terms"]:
                print(f"    {row['field']} {row['terms']}: " + (f"refused: {row['refused']}" if "refused" in row else
                      f"rejects {''.join('x' if r else '.' for r in row['rejected'])}, stored {row['stored']} {row.get('error', '')}"))
            for row in answer["scopes"]:
                print(f"    {row}")
    with open("/out/filter-limits.json", "w", encoding="utf-8") as file:
        json.dump(out, file, ensure_ascii=False, indent=0, sort_keys=True)
        file.write("\n")


if __name__ == "__main__":
    main()
