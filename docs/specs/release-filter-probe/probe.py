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
    lang = "LanguageSpecification"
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
        ("Language German", [spec(lang, 4)]),
        ("Language English", [spec(lang, 1)]),
        ("Language French", [spec(lang, 2)]),
        ("Language Japanese", [spec(lang, 8)]),
        ("Language Unknown", [spec(lang, 0)]),
        ("Language Original", [spec(lang, -2)]),
        ("Language except English", [spec(lang, 1, extra=[{"name": "exceptLanguage", "value": True}])]),
        ("Language except Original", [spec(lang, -2, extra=[{"name": "exceptLanguage", "value": True}])]),
        ("Language not German", [spec(lang, 4, negate=True)]),
        ("Language German and English", [spec(lang, 4, "de", required=True), spec(lang, 1, "en", required=True)]),
        ("Language German or French", [spec(lang, 4, "de"), spec(lang, 2, "fr")]),
        ("German DL title", [spec(lang, 4), spec(title, r"\bDL\b", required=True)]),
        ("Size 1-10 GB", [{"name": "size", "implementation": "SizeSpecification", "negate": False, "required": False,
                           "fields": [{"name": "min", "value": 1}, {"name": "max", "value": 10}]}]),
    ]
    for name, value in enums["IndexerFlagSpecification"].items():
        cfs.append((f"Flag {name}", [spec("IndexerFlagSpecification", value)]))
    if app == "radarr":
        mod = enums["QualityModifierSpecification"]
        cfs.append(("Modifier remux", [spec("QualityModifierSpecification", mod.get("remux"))]))
        cfs.append(("Language Any", [spec(lang, -1)]))
        cfs += [
            ("Edition director", [spec("EditionSpecification", r"\bdirector")]),
            ("Edition extended", [spec("EditionSpecification", r"extended")]),
            ("Edition empty", [spec("EditionSpecification", r"^$")]),
            ("Edition not extended", [spec("EditionSpecification", r"extended", negate=True)]),
            ("Year 1990-2005", [{"name": "year", "implementation": "YearSpecification", "negate": False, "required": False,
                                 "fields": [{"name": "min", "value": 1990}, {"name": "max", "value": 2005}]}]),
        ]
    else:
        for name, value in enums["ReleaseTypeSpecification"].items():
            cfs.append((f"Release type {name}", [spec("ReleaseTypeSpecification", value)]))
    # Round 7: group patterns as a user writes them (unanchored words, anchored lists, a negation), the
    # ones a Sonarr may hold, to check which group the filter may rule out without parsing it.
    cfs += [
        ("Group word Raws", [spec(group, r"raws")]),
        ("Group word Subs", [spec(group, r"Subs")]),
        ("Group list anchored", [spec(group, r"^(MSubs|GRP-FTP|GRP-Raws|ToonsHub)$")]),
        ("Not group GRP", [spec(group, r"^GRP$", negate=True)]),
    ]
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
    media = r.get("movie") or r.get("series")
    return {
        "title": title,
        "quality": q.get("quality"),
        "revision": q.get("revision"),
        "group": info.get("releaseGroup"),
        "simple": info.get("simpleReleaseTitle"),
        "release_type": info.get("releaseType"),
        "edition": info.get("edition"),
        "year": info.get("year"),
        # Languages as the title parse found them, and as the *arr decided (with its library's fallbacks).
        "parsed_languages": [x["name"] for x in info.get("languages") or []],
        "languages": [x["name"] for x in r.get("languages") or []],
        # The library item the *arr matched the title to: what the fallbacks and removals used.
        "media": media and {
            "title": media.get("title"),
            "year": media.get("year"),
            "original_language": (media.get("originalLanguage") or {}).get("name"),
            "episodes": [e.get("title") for e in r.get("episodes") or []],
        },
        "formats": sorted(f["id"] for f in r.get("customFormats", [])),
        "score": r.get("customFormatScore"),
    }


# Library items with known original languages (TMDB / TVDB ids): the *arr fall back to these when a
# title names no language, and drop language words that are part of the name (The French Dispatch).
LIBRARY = {
    "radarr": [603, 129, 542178, 387],  # The Matrix (en), Spirited Away (ja), The French Dispatch, Das Boot (de)
    "sonarr": [81189, 424536],  # Breaking Bad (en), Frieren (ja)
}


def library():
    """Add LIBRARY to both *arr (needs the egress network for metadata). Returns {app: [ids]}."""
    ids = {}
    for app, root in (("radarr", "/config/movies"), ("sonarr", "/config/tv")):
        call(app, "POST", "/api/v3/rootfolder", {"path": root})
        ids[app] = []
        for ext in LIBRARY[app]:
            if app == "radarr":
                s, look = call(app, "GET", f"/api/v3/movie/lookup?term=tmdb:{ext}")
                body = look and look[0] | {"qualityProfileId": 1, "rootFolderPath": root, "monitored": True,
                                           "addOptions": {"searchForMovie": False}}
                path = "/api/v3/movie"
            else:
                s, look = call(app, "GET", f"/api/v3/series/lookup?term=tvdb:{ext}")
                body = look and look[0] | {"qualityProfileId": 1, "rootFolderPath": root, "monitored": True, "seasonFolder": True,
                                           "addOptions": {"searchForMissingEpisodes": False, "monitor": "all"}}
                path = "/api/v3/series"
            if s != 200 or not look:
                finding(f"{app}: library", f"lookup of {ext} failed (needs internet for metadata): {str(look)[:200]}")
                continue
            s, r = call(app, "POST", path, body)
            if s >= 300:
                finding(f"{app}: library", f"adding {ext} refused: {s} {str(r)[:200]}")
                continue
            ids[app].append(r["id"])
    # Sonarr fetches the episodes (and their titles) in the background.
    for sid in ids["sonarr"]:
        for _ in range(60):
            if call("sonarr", "GET", f"/api/v3/episode?seriesId={sid}")[1]:
                break
            time.sleep(2)
    got = {app: [(m["title"], (m.get("originalLanguage") or {}).get("name")) for m in call(app, "GET", path)[1]]
           for app, path in (("radarr", "/api/v3/movie"), ("sonarr", "/api/v3/series"))}
    finding("library (original languages)", *(f"{a}: {v}" for a, v in got.items()))
    return ids


def corpus():
    out = {}
    for app in ARRS:
        schema = call(app, "GET", "/api/v3/customformat/schema")[1]
        enums = {impl: options(schema, impl) for impl in ("SourceSpecification", "ResolutionSpecification", "IndexerFlagSpecification")}
        if app == "radarr":
            enums["QualityModifierSpecification"] = options(schema, "QualityModifierSpecification")
        else:
            enums["ReleaseTypeSpecification"] = options(schema, "ReleaseTypeSpecification")
        enums["LanguageSpecification"] = options(schema, "LanguageSpecification")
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


def indexer(app, name, impl, base, fields=None):
    x = next(i for i in call(app, "GET", "/api/v3/indexer/schema")[1] if i["implementation"] == impl)
    x.update(name=name, enableRss=True, enableAutomaticSearch=True, enableInteractiveSearch=True)
    for f in x["fields"]:
        if f["name"] == "baseUrl":
            f["value"] = base
        if f["name"] == "apiKey":
            f["value"] = "PROBEKEY"
        if f["name"] in (fields or {}):
            f["value"] = fields[f["name"]]
    s, r = call(app, "POST", "/api/v3/indexer?forceSave=true", x)
    assert s < 300, (s, r)
    return r["id"]


def torznab(app, name, base):
    indexer(app, name, "Torznab", base)


def first_episode(sid):
    eps = call("sonarr", "GET", f"/api/v3/episode?seriesId={sid}")[1] or []
    return next(e for e in eps if e["seasonNumber"] == 1 and e["episodeNumber"] == 1)


# Feed attributes the proxy passes on (src/indexers/xml.rs KEPT_ATTRS) and some it drops, on releases
# the *arr list in an interactive search (docs/specs/release-filter.md §13 P7, P8).
ATTR_CASES = [
    ("plain", "", [], []),
    ("lang-de", "", [["language", "German"]], []),
    ("lang-de-en", "", [["language", "German"], ["language", "English"]], []),
    ("lang-comma", "", [["language", "German,English"]], []),
    ("lang-iso", "", [["language", "de"]], []),
    ("lang-lower", "", [["language", "german"]], []),
    ("lang-ptbr", "", [["language", "Portuguese (Brazil)"]], []),
    ("lang-unknown", "", [["language", "Klingon"]], []),
    ("lang-element", "", [], [["language", "French"]]),
    ("title-fr", "FRENCH.", [], []),
    ("title-fr-attr-de", "FRENCH.", [["language", "German"]], []),
    ("title-german-dl", "German.DL.", [], []),
    ("multi", "MULTi.", [], []),
    ("multi-fr", "MULTi.FRENCH.", [], []),
    ("dvf0", "", [["downloadvolumefactor", "0"]], []),
    ("dvf05", "", [["downloadvolumefactor", "0.5"]], []),
    ("dvf025", "", [["downloadvolumefactor", "0.25"]], []),
    ("dvf075", "", [["downloadvolumefactor", "0.75"]], []),
    ("uvf2", "", [["uploadvolumefactor", "2"]], []),
    ("tag-internal", "", [["tag", "internal"]], []),
    ("tag-scene", "", [["tag", "scene"]], []),
    ("prematch", "", [["prematch", "1"]], []),
    ("nuked", "", [["nuked", "1"]], []),
]


def attr_probe(lib):
    """What the *arr make of release attributes: languages, indexer flags, and the multi-language setting."""
    out = {}
    if not lib["radarr"] or not lib["sonarr"]:
        finding("attributes", "skipped: the library could not be set up")
        return out
    names = {}
    for app, base, cat, query in (
        ("radarr", "The.Matrix.1999.{}1080p.BluRay.x264-{}", 2040, f"movieId={lib['radarr'][0]}"),
        ("sonarr", "Breaking.Bad.S01E01.{}1080p.BluRay.x264-{}", 5040,
         f"episodeId={first_episode(lib['sonarr'][0])['id']}"),
    ):
        items = [{"guid": g, "title": base.format(tag, "GRP" + chr(65 + i % 26) * (1 + i // 26)), "cat": cat,
                  "attrs": a, "elements": e} for i, (g, tag, a, e) in enumerate(ATTR_CASES)]
        mock("/_mode?p=attrs&m=" + urllib.parse.quote(json.dumps(items)))
        # Added while the feed has items: the *arr test-search an indexer when it is saved.
        names[app] = {
            indexer(app, "attrs", "Torznab", "http://mock:8080/attrs"): "torznab",
            indexer(app, "attrsnzb", "Newznab", "http://mock:8080/attrsnzb"): "newznab",
            indexer(app, "attrsmulti", "Torznab", "http://mock:8080/attrsmulti", {"multiLanguages": [4]}): "torznab_multi_german",
        }
        s, rel = call(app, "GET", f"/api/v3/release?{query}")
        mock("/_mode?p=attrs&m=[]")
        if s != 200 or not isinstance(rel, list):
            finding(f"{app}: attributes", f"interactive search failed: {s} {str(rel)[:300]}")
            continue
        rows = []
        for r in rel:
            ns, _, guid = (r.get("guid") or "").partition("-")
            case = next((c for c in items if c["guid"] == guid), None)
            if not case or r.get("indexerId") not in names[app]:
                continue
            rows.append({
                "case": guid, "indexer": names[app][r["indexerId"]], "title": r.get("title"),
                "attrs": case["attrs"], "elements": case["elements"],
                "languages": [x["name"] for x in r.get("languages") or []],
                "flags": r.get("indexerFlags"),
                "formats": sorted(f["id"] for f in r.get("customFormats", [])),
                "score": r.get("customFormatScore"),
            })
        rows.sort(key=lambda x: (x["indexer"], x["case"]))
        out[app] = rows
        finding(f"{app}: attributes (P7, P8)",
                *(f"{x['indexer']:<22} {x['case']:<17} languages={x['languages']} flags={x['flags']}" for x in rows))
    return out


def paging(lib):
    out = {}
    for app in ARRS:
        torznab(app, "paged", "http://mock:8080/paged")
    if not lib["radarr"] or not lib["sonarr"]:
        finding("paging", "skipped: the library could not be set up")
        return out
    mid = lib["radarr"][0]
    ep = first_episode(lib["sonarr"][0])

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
    lib = library()
    data = corpus()
    data["attributes"] = attr_probe(lib)
    data["paging"] = paging(lib)
    with open("/out/filter-corpus.json", "w") as f:
        json.dump(data, f, indent=1, sort_keys=True)
        f.write("\n")
    print("\nwrote /out/filter-corpus.json")


main()
