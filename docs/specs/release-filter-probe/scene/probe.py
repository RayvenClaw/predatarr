"""Asks a real Sonarr to search episodes and prints what it asked the indexer (release-filter.md §13 P18). Run by probe.sh."""
import json, os, time, urllib.request

KEY = os.environ["KEY_SONARR"]


def api(method, path, body=None):
    r = urllib.request.Request("http://sonarr:8989/api/v3" + path, method=method,
                               headers={"X-Api-Key": KEY, "Content-Type": "application/json"},
                               data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.urlopen(r, timeout=100) as x:
        return json.loads(x.read() or "null")


def mock(path):
    return urllib.request.urlopen("http://mock:8080" + path).read()


def asked():
    keys = ("t", "tvdbid", "q", "season", "ep")
    seen = []
    for r in json.loads(mock("/_log")):
        q = r["query"]
        if q.get("t") == "caps":
            continue
        line = " ".join(f"{k}={q[k]}" for k in keys if k in q)
        if line not in seen:
            seen.append(line)
    return seen or ["(nothing)"]


def offer(title):
    items = [{"guid": title, "title": title, "cat": 5040}]
    mock("/_mode?p=attrs&m=" + urllib.request.quote(json.dumps(items)))


print("Sonarr", api("GET", "/system/status")["version"])
offer("Some.Show.S01E01.1080p.WEB-DL.x264-GRP")
api("POST", "/indexer?forceSave=true", {
    "name": "mock", "implementation": "Torznab", "configContract": "TorznabSettings", "protocol": "torrent",
    "enableRss": False, "enableAutomaticSearch": True, "enableInteractiveSearch": True, "priority": 25, "tags": [],
    "fields": [{"name": "baseUrl", "value": "http://mock:8080/attrs"}, {"name": "apiPath", "value": "/api"}, {"name": "apiKey", "value": "x"},
               {"name": "categories", "value": [5000, 5040]}, {"name": "animeCategories", "value": [5070]},
               {"name": "animeStandardFormatSearch", "value": True}, {"name": "minimumSeeders", "value": 1}]})

for s in sorted(api("GET", "/series"), key=lambda s: s["tvdbId"]):
    alts = [{k: a.get(k) for k in ("title", "seasonNumber", "sceneSeasonNumber", "sceneOrigin")} for a in s.get("alternateTitles") or []]
    print(f"\n{s['title']} (tvdbid {s['tvdbId']}, {s['seriesType']}) useSceneNumbering={s['useSceneNumbering']} alternateTitles={json.dumps(alts)}")
    episodes = sorted(api("GET", f"/episode?seriesId={s['id']}"), key=lambda e: (e["seasonNumber"], e["episodeNumber"]))
    for e in episodes:
        mock("/_reset")
        api("GET", f"/release?episodeId={e['id']}")
        scene = f"{e.get('sceneSeasonNumber')}x{e.get('sceneEpisodeNumber')}"
        print(f"  episode {e['seasonNumber']}x{e['episodeNumber']} (API scene {scene}, file {e['hasFile']}) asks: " + " | ".join(asked()))
    for season in (1, 2):
        mock("/_reset")
        api("GET", f"/release?seriesId={s['id']}&seasonNumber={season}")
        print(f"  season {season} asks: " + " | ".join(asked()))

# The wanted release: 1x3 has no file, and the indexer names it as the scene does. TVDB's 2x1 has one.
print("\nWhat Sonarr makes of Splitshow.S02E01.1080p.WEB-DL.x264-GRP:")
offer("Splitshow.S02E01.1080p.WEB-DL.x264-GRP")
time.sleep(1)
split = next(s for s in api("GET", "/series") if s["tvdbId"] == 900002)
for e in api("GET", f"/episode?seriesId={split['id']}"):
    if (e["seasonNumber"], e["episodeNumber"]) == (1, 3):
        for r in api("GET", f"/release?episodeId={e['id']}"):
            mapped = [f"{m['seasonNumber']}x{m['episodeNumber']}" for m in r.get("mappedEpisodeInfo") or []]
            print(f"  in the search of 1x3: episodes {mapped} rejected={r['rejected']} {json.dumps(r['rejections'])}")
