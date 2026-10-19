"""Probe for docs/specs/indexer-proxy.md §12: what do real Radarr/Sonarr/Prowlarr do?

Run by probe.sh against the stack in compose.yaml. Prints one 'FINDING' block per question.
Stage 1 (default): everything except the CA test. Stage `ca`: Radarr with the probe CA in its OS store.
"""
import collections, json, os, sqlite3, subprocess, sys, time, urllib.request

K = {a: (u, os.environ["KEY_" + a.upper()]) for a, u in
     (("radarr", "http://radarr:7878"), ("sonarr", "http://sonarr:8989"), ("prowlarr", "http://prowlarr:9696"))}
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


def schema(app, impl):
    return [x for x in call(app, "GET", "/api/v3/indexer/schema")[1] if x["implementation"] == impl][0]


def make(app, name, base, key="SECRETKEY123", flags=True):
    x = schema(app, "Torznab")
    x["name"] = name
    x.update(enableRss=flags, enableAutomaticSearch=flags, enableInteractiveSearch=flags)
    for f in x["fields"]:
        if f["name"] == "baseUrl":
            f["value"] = base
        if f["name"] == "apiKey":
            f["value"] = key
    return x


def reqs(kinds=("movie", "tvsearch", "search")):
    return [{k: v for k, v in e["query"].items() if k != "apikey"} | {"_path": e["path"]}
            for e in mock("/_log") if e["query"].get("t") in kinds]


def finding(title, *lines):
    print("\nFINDING", title)
    for l in lines:
        print("   ", l)


def errmsg(r):
    try:
        return json.loads(r)[0]["errorMessage"][:160]
    except Exception:
        return str(r)[:160]


def clear(app):
    for x in call(app, "GET", "/api/v3/indexer")[1]:
        call(app, "DELETE", "/api/v3/indexer/%d" % x["id"])


def dump_db(app):
    """The *arr's own record of indexer failures: copy its sqlite files (the config volume is mounted read-only at /cfg)."""
    import shutil
    d = "/tmp/db-" + app
    os.makedirs(d, exist_ok=True)
    for f in ("%s.db" % app, "%s.db-wal" % app, "%s.db-shm" % app):
        if os.path.exists(f"/cfg/{app}/{f}"):
            shutil.copy(f"/cfg/{app}/{f}", f"{d}/{f}")
    c = sqlite3.connect(f"{d}/{app}.db")
    names = dict(c.execute("select Id,Name from Indexers"))
    return [(names.get(r[0]),) + r[1:] for r in c.execute("select ProviderId,InitialFailure,MostRecentFailure,EscalationLevel,DisabledTill from IndexerStatus")]


def stage_main():
    # --- Q1/Q4: schema, how the *arr calls an indexer, masked key ----------------------------
    for app in ARRS:
        sch = [x for x in call(app, "GET", "/api/v3/indexer/schema")[1] if x["implementation"] == "Torznab"][0]
        finding(f"{app}: Torznab indexer schema",
                "fields: " + ", ".join(f["name"] for f in sch["fields"]),
                "top level: " + ", ".join(k for k in sch if k not in ("fields", "presets", "infoLink", "implementationName")))
    mock("/_reset")
    for app in ARRS:
        s, r = call(app, "POST", "/api/v3/indexer", make(app, "ok", "http://mock:8080/ok"))
        g = call(app, "GET", "/api/v3/indexer")[1]
        finding(f"{app}: save, key transport and masking", f"POST /indexer -> {s}",
                "GET /indexer apiKey -> %r" % [f["value"] for f in g[0]["fields"] if f["name"] == "apiKey"])
    log = mock("/_log")
    finding("request the *arr sends to an indexer",
            "headers seen: " + json.dumps(sorted({k for e in log for k in e["headers"]})),
            "any Authorization / X-Api-Key header: %s" % any(k in e["headers"] for e in log for k in ("authorization", "x-api-key")),
            "user-agents: %s" % sorted({e["headers"]["user-agent"] for e in log}),
            "accept-encoding: %s" % sorted({e["headers"]["accept-encoding"] for e in log}),
            "apikey travels as query parameter: %s" % all("apikey" in e["query"] for e in log),
            "sequence on save: " + " -> ".join(e["query"]["t"] for e in log[:2]) + " (the save test is a real RSS-style search, not only caps)",
            "save-test params: %s" % reqs()[0])
    # --- validation on save, forceSave, disabled indexers, redirects, TLS -----------------------
    for app in ARRS:
        clear(app)
        out = []
        for name, base in (("429", "rl429"), ("503", "rl503"), ("err100", "err100"), ("empty-after-redirect", "redirect")):
            s, r = call(app, "POST", "/api/v3/indexer?forceSave=true", make(app, name, "http://mock:8080/" + base))
            out.append(f"{name}: forceSave=true -> {s} {errmsg(r)}")
        x = make(app, "off", "http://mock:8080/rl429", flags=False)
        s, r = call(app, "POST", "/api/v3/indexer", x)
        out.append(f"upstream down but all three enable flags off -> {s} (validation skipped for a disabled indexer)")
        s, r = call(app, "POST", "/api/v3/indexer", make(app, "tls", "https://mock:8443/ok"))
        out.append(f"self-signed https upstream (certificateValidation=enabled, the default) -> {s} {errmsg(r)}")
        finding(f"{app}: what blocks creating an indexer", *out)
    log = mock("/_log")
    finding("redirects", "the *arr followed a 302 from /redirect/api to /ok/api: %s" % any(e["path"] == "/ok/api" and e["query"].get("t") == "caps" for e in log))
    # --- Q3: Retry-After ------------------------------------------------------------------------
    cases = {"flipA": "rl429:60", "flipB": "rl429:600", "flipC": "rl429:1800", "flipD": "rl429:7200",
             "flipE": "rl503:1800", "flipF": "err100", "flipG": "rl429"}
    for app in ARRS:
        clear(app)
        for p in cases:
            assert call(app, "POST", "/api/v3/indexer", make(app, p, "http://mock:8080/" + p))[0] < 300
    for p, m in cases.items():
        mock(f"/_mode?p={p}&m={m}")
    for app in ARRS:
        mock("/_reset")
        call(app, "POST", "/api/v3/command", {"name": "RssSync"})
        time.sleep(10)
        first = collections.Counter(e["path"].split("/")[1] for e in mock("/_log") if e["query"].get("t") != "caps")
        mock("/_reset")
        call(app, "POST", "/api/v3/command", {"name": "RssSync"})
        time.sleep(10)
        second = sum(1 for e in mock("/_log") if e["query"].get("t") != "caps")
        rows = []
        for name, first_f, last_f, lvl, till in dump_db(app):
            secs = round((time.mktime(time.strptime(till[:19], "%Y-%m-%d %H:%M:%S")) - time.mktime(time.strptime(last_f[:19], "%Y-%m-%d %H:%M:%S")))) if till else None
            rows.append(f"{name} ({cases[name]}): backed off for {secs} s, escalation level {lvl}")
        finding(f"{app}: Retry-After and failure backoff", f"upstream searches on RssSync #1: {dict(first)}; on #2 (20 s later): {second}", *sorted(rows))
    # --- Q6: which requests arrive for RSS / automatic / interactive ----------------------------
    for app in ARRS:
        clear(app)
        call(app, "POST", "/api/v3/indexer", make(app, "ok", "http://mock:8080/ok"))
        root = "/config/movies" if app == "radarr" else "/config/tv"
        call(app, "POST", "/api/v3/rootfolder", {"path": root})
    s, l = call("radarr", "GET", "/api/v3/movie/lookup?term=tmdb:603")
    if s != 200 or not l:
        finding("library add", "movie lookup failed (needs internet for TMDB metadata): %s" % l)
        return
    m = l[0] | dict(rootFolderPath="/config/movies", qualityProfileId=1, monitored=True, addOptions={"searchForMovie": False})
    mid = call("radarr", "POST", "/api/v3/movie", m)[1]["id"]
    l = call("sonarr", "GET", "/api/v3/series/lookup?term=tvdb:81189")[1]
    sr = l[0] | dict(rootFolderPath="/config/tv", qualityProfileId=1, languageProfileId=1, monitored=True, seasonFolder=True,
                     addOptions={"searchForMissingEpisodes": False, "monitor": "all"})
    sid = call("sonarr", "POST", "/api/v3/series", sr)[1]["id"]
    time.sleep(10)
    eid = [e for e in call("sonarr", "GET", "/api/v3/episode?seriesId=%d" % sid)[1] if e["seasonNumber"] == 1 and e["episodeNumber"] == 1][0]["id"]
    steps = [("radarr interactive search", "radarr", lambda: call("radarr", "GET", "/api/v3/release?movieId=%d" % mid)),
             ("radarr MoviesSearch command", "radarr", lambda: call("radarr", "POST", "/api/v3/command", {"name": "MoviesSearch", "movieIds": [mid]})),
             ("radarr RssSync", "radarr", lambda: call("radarr", "POST", "/api/v3/command", {"name": "RssSync"})),
             ("sonarr interactive search", "sonarr", lambda: call("sonarr", "GET", "/api/v3/release?episodeId=%d" % eid)),
             ("sonarr EpisodeSearch command", "sonarr", lambda: call("sonarr", "POST", "/api/v3/command", {"name": "EpisodeSearch", "episodeIds": [eid]})),
             ("sonarr SeasonSearch command", "sonarr", lambda: call("sonarr", "POST", "/api/v3/command", {"name": "SeasonSearch", "seriesId": sid, "seasonNumber": 1})),
             ("sonarr RssSync", "sonarr", lambda: call("sonarr", "POST", "/api/v3/command", {"name": "RssSync"}))]
    out = []
    for label, _, fn in steps:
        mock("/_reset")
        fn()
        time.sleep(7)
        out.append(f"{label}: {[{k: v for k, v in r.items() if k != '_path'} for r in reqs()]}")
    for app, ep in (("radarr", "/api/v3/release?movieId=%d" % mid), ("sonarr", "/api/v3/release?episodeId=%d" % eid)):
        for x in call(app, "GET", "/api/v3/indexer")[1]:
            call(app, "DELETE", "/api/v3/indexer/%d" % x["id"])
        call(app, "POST", "/api/v3/indexer", make(app, "textonly", "http://mock:8080/textonly"))
        mock("/_reset")
        call(app, "GET", ep)
        time.sleep(6)
        out.append(f"{app} when the caps offer no id search: {[{k: v for k, v in r.items() if k != '_path'} for r in reqs()]}")
    finding("search requests as the mock indexer saw them (apikey omitted)", *out,
            "the first three are byte-identical for interactive search and the automatic search command: the proxy cannot tell them apart")
    # --- certificateValidation setting --------------------------------------------------------
    for app in ARRS:
        s, h = call(app, "GET", "/api/v3/config/host")
        res = [f"default certificateValidation = {h['certificateValidation']}"]
        for mode in ("disabledForLocalAddresses", "disabled"):
            h["certificateValidation"] = mode
            call(app, "PUT", "/api/v3/config/host/%d" % h["id"], h)
            s2, r = call(app, "POST", "/api/v3/indexer/test", make(app, "tls", "https://mock:8443/ok"))
            res.append(f"certificateValidation={mode}: test against self-signed https://mock:8443 -> {s2}")
        h["certificateValidation"] = "enabled"
        call(app, "PUT", "/api/v3/config/host/%d" % h["id"], h)
        finding(f"{app}: certificate validation setting", *res)
    # --- Prowlarr -----------------------------------------------------------------------------------
    sch = call("prowlarr", "GET", "/api/v1/indexer/schema")[1]
    cnt = collections.Counter(x["implementation"] if x["implementation"] in ("Cardigann", "Newznab", "Torznab", "TorrentRssIndexer") else "native" for x in sch)
    finding("Prowlarr %d indexer definitions by implementation" % len(sch), json.dumps(dict(cnt)))
    t = [x for x in sch if x["implementation"] == "Torznab"][0]
    t["name"], t["enable"], t["appProfileId"] = "ok", True, 1
    for f in t["fields"]:
        if f["name"] == "baseUrl":
            f["value"] = "http://mock:8080/ok"
        if f["name"] == "apiKey":
            f["value"] = "PROWLARRSECRET"
    s, r = call("prowlarr", "POST", "/api/v1/indexer", t)
    g = call("prowlarr", "GET", "/api/v1/indexer")[1]
    app = [a for a in call("prowlarr", "GET", "/api/v1/applications/schema")[1] if a["implementation"] == "Radarr"][0]
    app["name"], app["syncLevel"] = "radarr", "fullSync"
    for f in app["fields"]:
        f["value"] = {"prowlarrUrl": "http://prowlarr:9696", "baseUrl": "http://radarr:7878", "apiKey": K["radarr"][1]}.get(f["name"], f.get("value"))
    call("prowlarr", "POST", "/api/v1/applications", app)
    time.sleep(15)
    entry = [i for i in call("radarr", "GET", "/api/v3/indexer")[1] if "Prowlarr" in i["name"]]
    finding("Prowlarr's own API and the entries it syncs into Radarr",
            f"create indexer -> {s}; GET /api/v1/indexer apiKey -> {[[f['value'] for f in i['fields'] if f['name'] == 'apiKey'] for i in g]}",
            "Prowlarr's Torznab fields: " + ", ".join(f["name"] for f in t["fields"]),
            *([f"synced entry in Radarr: name={entry[0]['name']!r} baseUrl={[f['value'] for f in entry[0]['fields'] if f['name']=='baseUrl']} apiPath={[f['value'] for f in entry[0]['fields'] if f['name']=='apiPath']} apiKey={[f['value'] for f in entry[0]['fields'] if f['name']=='apiKey']} tags={entry[0]['tags']}"] if entry else ["no entry synced"]))


def stage_ca():
    for host in ("mock", "mock.probe.test"):
        s, r = call("radarr", "POST", "/api/v3/indexer/test", make("radarr", "tls-ca", f"https://{host}:8443/ok"))
        finding("Radarr with the CA in the OS trust store (custom-cont-init: update-ca-certificates)",
                f"test https://{host}:8443 (leaf signed by that CA) -> {s} {'' if s < 300 else errmsg(r)}")


{"ca": stage_ca}.get(sys.argv[1] if len(sys.argv) > 1 else "", stage_main)()
