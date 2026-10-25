"""Probe for docs/specs/release-filter.md §13: what do real Radarr and Sonarr parse, match and page?

Run by probe.sh. Writes the corpus to /out/filter-corpus.json (tests/fixtures/) and prints FINDING blocks.
"""
import json, os, sys, time, urllib.parse, urllib.request

sys.path.insert(0, "/probe")
import titles  # noqa: E402

K = {a: (u, os.environ["KEY_" + a.upper()]) for a, u in (("radarr", "http://radarr:7878"), ("sonarr", "http://sonarr:8989"))}
ARRS = ("radarr", "sonarr")


def call(app, m, path, body=None):
    b, k = K[app]
    r = urllib.request.Request(b + path, method=m, headers={"X-Api-Key": k, "Content-Type": "application/json"},
                               data=json.dumps(body).encode() if body is not None else None)
    try:
        with urllib.request.urlopen(r, timeout=120) as x:
            t = x.read()
            return x.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()[:1500]


def mock(p):
    t = urllib.request.urlopen("http://mock:8080" + p).read()
    return json.loads(t) if p == "/_log" else t


def finding(title, *lines):
    print("\nFINDING", title, flush=True)
    for line in lines:
        print("   ", line)


def options(schema, impl):
    """{option name lowercased: value} of a custom-format specification's select field."""
    spec = next(s for s in schema if s["implementation"] == impl)
    field = next(f for f in spec["fields"] if f["name"] == "value")
    return {o["name"].lower(): o["value"] for o in field.get("selectOptions", [])}


def spec(impl, value, name=None, negate=False, required=False, extra=None):
    fields = [{"name": "value", "value": value}] + (extra or [])
    return {"name": name or impl, "implementation": impl, "negate": negate, "required": required, "fields": fields}


def formats(app, enums):
    """Custom formats covering every specification type the engine evaluates, and some it must call unknown."""
    src = enums["SourceSpecification"]
    title = "ReleaseTitleSpecification"
    group = "ReleaseGroupSpecification"
    res = "ResolutionSpecification"
    bluray = src.get("bluray")
    web = src.get("webdl") if app == "radarr" else src.get("web")
    webrip = src.get("webrip")
    cfs = [
        ("Remux word", [spec(title, r"\bremux\b")]),
        ("x265", [spec(title, r"[xh][ ._-]?265|\bHEVC(\b|\d)")]),
        ("HDR", [spec(title, r"\bHDR(\b|\d)")]),
        ("DV", [spec(title, r"\b(dv|dovi|dolby[ .]?v(ision)?)\b")]),
        ("Not x265", [spec(title, r"[xh][ ._-]?265|HEVC", negate=True)]),
        ("Repack or proper", [spec(title, r"(?<=\b[12]\d{3}\b).*\b(repack|proper)\b")]),
        ("Lookahead 1080p BluRay", [spec(title, r"^(?=.*\b1080p\b)(?=.*\bBlu-?Ray\b)")]),
        ("Name word Matrix", [spec(title, r"\bMatrix\b")]),
        ("Name word Office", [spec(title, r"\bOffice\b")]),
        ("Streaming AMZN", [spec(title, r"\b(amzn|amazon)\b(?=[ ._-]web[ ._-]?(dl|rip)?\b)")]),
        ("LQ groups", [spec(group, r"^(YIFY|YTS(\.MX|\.LT|\.AG)?|RARBG|EVO)$")]),
        ("Tier groups", [spec(group, r"^(FGT|SPARKS|NTb|FLUX|FraMeSToR|EPSiLON|ETHEL)$")]),
        ("Source Bluray", [spec("SourceSpecification", bluray)]),
        ("Source WEBRip", [spec("SourceSpecification", webrip)]),
        ("Resolution 1080p", [spec(res, 1080)]),
        ("Resolution 720p", [spec(res, 720)]),
        ("BluRay or WEB at 2160p", [spec("SourceSpecification", bluray, "bluray"), spec("SourceSpecification", web, "web"),
                                    spec(res, 2160, "2160p", required=True)]),
        ("WEB but not WEBRip title", [spec("SourceSpecification", web), spec(title, r"\bWEB-?Rip\b", negate=True, required=True)]),
        ("Two title options", [spec(title, r"\bDTS\b", "dts"), spec(title, r"\bTrueHD\b", "truehd")]),
        ("Required title pair", [spec(title, r"\b1080p\b", "1080", required=True), spec(title, r"\bx264\b", "x264", required=True)]),
        ("Language German", [spec("LanguageSpecification", 4)]),
        ("Size 1-10 GB", [{"name": "size", "implementation": "SizeSpecification", "negate": False, "required": False,
                           "fields": [{"name": "min", "value": 1}, {"name": "max", "value": 10}]}]),
    ]
    if app == "radarr":
        mod = enums["QualityModifierSpecification"]
        cfs.append(("Modifier remux", [spec("QualityModifierSpecification", mod.get("remux"))]))
    out = []
    for name, specs in cfs:
        s, r = call(app, "POST", "/api/v3/customformat", {"name": name, "includeCustomFormatWhenRenaming": False, "specifications": specs})
        if s >= 300:
            finding(f"{app}: custom format {name!r} refused", f"{s} {str(r)[:300]}")
        else:
            out.append(r["id"])
    return call(app, "GET", "/api/v3/customformat")[1]


def parse(app, title):
    s, r = call(app, "GET", "/api/v3/parse?title=" + urllib.parse.quote(title))
    if s != 200 or not isinstance(r, dict):
        return {"title": title, "error": s}
    info = r.get("parsedMovieInfo") or r.get("parsedEpisodeInfo") or {}
    q = info.get("quality") or {}
    return {
        "title": title,
        "quality": q.get("quality"),
        "revision": q.get("revision"),
        "group": info.get("releaseGroup"),
        "simple": info.get("simpleReleaseTitle"),
        "release_type": info.get("releaseType"),
        "formats": sorted(f["id"] for f in r.get("customFormats", [])),
        "score": r.get("customFormatScore"),
    }


def corpus():
    out = {}
    for app in ARRS:
        schema = call(app, "GET", "/api/v3/customformat/schema")[1]
        enums = {impl: options(schema, impl) for impl in ("SourceSpecification", "ResolutionSpecification")}
        if app == "radarr":
            enums["QualityModifierSpecification"] = options(schema, "QualityModifierSpecification")
        finding(f"{app}: custom-format enums (P4)", *(f"{k}: {v}" for k, v in enums.items()))
        cfs = formats(app, enums)
        names = titles.movie_titles() if app == "radarr" else titles.show_titles()
        parsed = [parse(app, t) for t in names]
        qualities = call(app, "GET", "/api/v3/qualitydefinition")[1]
        out[app] = {
            "version": call(app, "GET", "/api/v3/system/status")[1]["version"],
            "enums": enums,
            "qualities": [{"id": d["quality"]["id"], "name": d["quality"]["name"], "source": d["quality"]["source"],
                           "resolution": d["quality"]["resolution"], **({"modifier": d["quality"]["modifier"]} if "modifier" in d["quality"] else {})}
                          for d in qualities],
            "custom_formats": cfs,
            "titles": parsed,
        }
        dist = {}
        for p in parsed:
            n = (p.get("quality") or {}).get("name", "?")
            dist[n] = dist.get(n, 0) + 1
        finding(f"{app}: corpus parsed", f"{len(parsed)} titles", "qualities: " + json.dumps(dist, sort_keys=True))
    return out


def wait_command(app, cid, limit=180):
    for _ in range(limit):
        s, c = call(app, "GET", f"/api/v3/command/{cid}")
        if c.get("status") in ("completed", "failed", "aborted"):
            return c.get("status")
        time.sleep(1)
    return "timeout"


def offsets(kind):
    return [int(e["query"].get("offset", "0")) for e in mock("/_log") if e["query"].get("t") in kind and e["path"] == "/paged/api"]


def torznab(app, name, base):
    x = next(i for i in call(app, "GET", "/api/v3/indexer/schema")[1] if i["implementation"] == "Torznab")
    x.update(name=name, enableRss=True, enableAutomaticSearch=True, enableInteractiveSearch=True)
    for f in x["fields"]:
        if f["name"] == "baseUrl":
            f["value"] = base
        if f["name"] == "apiKey":
            f["value"] = "PROBEKEY"
    s, r = call(app, "POST", "/api/v3/indexer", x)
    assert s < 300, (s, r)


def paging():
    out = {}
    for app, root in (("radarr", "/config/movies"), ("sonarr", "/config/tv")):
        call(app, "POST", "/api/v3/rootfolder", {"path": root})
        torznab(app, "paged", "http://mock:8080/paged")
    s, look = call("radarr", "GET", "/api/v3/movie/lookup?term=tmdb:603")
    if s != 200 or not look:
        finding("paging", "movie lookup failed (needs internet for TMDB metadata): %s" % str(look)[:200])
        return out
    m = look[0] | {"qualityProfileId": 1, "rootFolderPath": "/config/movies", "monitored": True, "addOptions": {"searchForMovie": False}}
    mid = call("radarr", "POST", "/api/v3/movie", m)[1]["id"]
    sr = call("sonarr", "GET", "/api/v3/series/lookup?term=tvdb:81189")[1][0]
    sr |= {"qualityProfileId": 1, "rootFolderPath": "/config/tv", "monitored": True, "seasonFolder": True,
           "addOptions": {"searchForMissingEpisodes": False, "monitor": "all"}}
    sid = call("sonarr", "POST", "/api/v3/series", sr)[1]["id"]
    time.sleep(5)
    eps = []
    for _ in range(30):
        eps = call("sonarr", "GET", f"/api/v3/episode?seriesId={sid}")[1]
        if eps:
            break
        time.sleep(2)
    ep = next(e for e in eps if e["seasonNumber"] == 1 and e["episodeNumber"] == 1)

    # P2: searches page while full, up to a cap
    for app, cmd in (("radarr", {"name": "MoviesSearch", "movieIds": [mid]}), ("sonarr", {"name": "EpisodeSearch", "episodeIds": [ep["id"]]})):
        mock("/_reset")
        st = wait_command(app, call(app, "POST", "/api/v3/command", cmd)[1]["id"])
        o = offsets(("movie", "tvsearch", "search"))
        out[f"{app}_search_offsets"] = o
        finding(f"{app}: automatic search against 1 500 results in full pages (P2)", f"command {st}",
                f"{len(o)} requests, offsets {o}")
    s, rel = call("radarr", "GET", f"/api/v3/release?movieId={mid}")
    finding("radarr: interactive search (P2)", f"{len(rel) if isinstance(rel, list) else rel} releases listed, offsets {offsets(('movie', 'search'))}")

    # P3: RSS paging
    for app in ARRS:
        rows = []
        for new in (0, 0, 250, 2500):
            mock(f"/_mode?p=pagednew&m={new}")
            mock("/_reset")
            st = wait_command(app, call(app, "POST", "/api/v3/command", {"name": "RssSync"})[1]["id"])
            o = offsets(("movie", "tvsearch", "search"))
            rows.append(f"pagednew={new}: command {st}, {len(o)} requests, offsets {o}")
            out.setdefault(f"{app}_rss", []).append({"new": new, "offsets": o})
        finding(f"{app}: RSS paging (P3)", *rows)
        mock("/_mode?p=pagednew&m=0")
    return out


def main():
    data = corpus()
    data["paging"] = paging()
    with open("/out/filter-corpus.json", "w") as f:
        json.dump(data, f, indent=1, sort_keys=True)
        f.write("\n")
    print("\nwrote /out/filter-corpus.json")


main()
