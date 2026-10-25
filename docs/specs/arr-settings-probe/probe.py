"""Probe for the *arr settings specs: what do real Radarr 6.4.4 and Sonarr 4.0.20 do?

Run by probe.sh against the stack in compose.yaml. Prints one 'FINDING' block per question:
webhook schema, transport, auth and events (docs/specs/arr-webhook.md), custom formats and profile scores
(arr-language-formats.md), media management writes (arr-extra-files.md), delay profiles (arr-delay-profiles.md)
and the health list (arr-health.md).
"""
import json, os, shutil, sqlite3, time, traceback, urllib.error, urllib.request

K = {"radarr": ("http://radarr:7878", os.environ["KEY_RADARR"]), "sonarr": ("http://sonarr:8989", os.environ["KEY_SONARR"])}
HOOK = "http://hook:8080"
SECRET = "probe-secret-1234567890"


def call(app, m, path, body=None):
    b, k = K[app]
    r = urllib.request.Request(b + path, method=m, headers={"X-Api-Key": k, "Content-Type": "application/json"},
                               data=json.dumps(body).encode() if body is not None else None)
    try:
        with urllib.request.urlopen(r, timeout=120) as x:
            t = x.read()
            return x.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        t = e.read().decode()[:1500]
        try:
            return e.code, json.loads(t)
        except ValueError:
            return e.code, t


def hook(p):
    with urllib.request.urlopen(HOOK + p, timeout=30) as x:
        t = x.read()
    return json.loads(t) if p == "/_log" else None


def events(path=None):
    return [e for e in hook("/_log") if path is None or e["path"] == path]


def finding(title, *lines):
    print("\nFINDING", title, flush=True)
    for l in lines:
        print("   ", l, flush=True)


def errmsg(r):
    if isinstance(r, list) and r and isinstance(r[0], dict):
        return "; ".join(str(x.get("errorMessage", x))[:200] for x in r)
    if isinstance(r, dict):
        return str(r.get("message") or r)[:300]
    return str(r)[:300]


def wait(what, secs, f):
    end = time.time() + secs
    while time.time() < end:
        v = f()
        if v:
            return v
        time.sleep(2)
    print(f"    (gave up waiting for {what} after {secs} s)", flush=True)
    return None


def section(f):
    def run(*a):
        try:
            f(*a)
        except Exception:
            finding(f"{f.__name__}{a}: probe step failed", *traceback.format_exc().splitlines()[-6:])
    return run


def keys_of(d, depth=0):
    """Field names of a payload, nested one level ('movie.id', ...)."""
    out = []
    for k, v in (d or {}).items():
        if isinstance(v, dict) and depth == 0:
            out.append(k + "{" + ",".join(sorted(v)) + "}")
        elif isinstance(v, list) and v and isinstance(v[0], dict) and depth == 0:
            out.append(k + "[{" + ",".join(sorted(v[0])) + "}]")
        else:
            out.append(k)
    return ", ".join(sorted(out))


def wait_commands(app, secs=120):
    wait(f"{app} commands", secs, lambda: not any(c["status"] in ("queued", "started") for c in call(app, "GET", "/api/v3/command")[1]))


# --- setup -----------------------------------------------------------------------------------------------------------

def prepare(app, root):
    if not any(r["path"] == root for r in call(app, "GET", "/api/v3/rootfolder")[1]):
        call(app, "POST", "/api/v3/rootfolder", {"path": root})
    profiles = call(app, "GET", "/api/v3/qualityprofile")[1]
    return next((p for p in profiles if p["name"] == "Any"), profiles[0])["id"]


def add_movie(profile, tmdb, folder, tags=()):
    for m in call("radarr", "GET", "/api/v3/movie")[1]:
        if m["tmdbId"] == tmdb:
            return m["id"]
    m = call("radarr", "GET", f"/api/v3/movie/lookup/tmdb?tmdbId={tmdb}")[1]
    m.update(qualityProfileId=profile, path=f"/media/movies/{folder}", monitored=True, minimumAvailability="released",
             tags=list(tags), addOptions={"searchForMovie": False, "monitor": "movieOnly"})
    s, r = call("radarr", "POST", "/api/v3/movie", m)
    assert s < 300, (s, r)
    return r["id"]


def add_series(profile, tvdb, folder):
    for x in call("sonarr", "GET", "/api/v3/series")[1]:
        if x["tvdbId"] == tvdb:
            return x["id"]
    x = call("sonarr", "GET", f"/api/v3/series/lookup?term=tvdb:{tvdb}")[1][0]
    x.update(qualityProfileId=profile, path=f"/media/tv/{folder}", monitored=True, seasonFolder=True,
             addOptions={"monitor": "all", "searchForMissingEpisodes": False, "searchForCutoffUnmetEpisodes": False})
    s, r = call("sonarr", "POST", "/api/v3/series", x)
    assert s < 300, (s, r)
    return r["id"]


def blackhole(app):
    sch = [x for x in call(app, "GET", "/api/v3/downloadclient/schema")[1] if x["implementation"] == "UsenetBlackhole"][0]
    sch["name"] = "probe blackhole"
    sch["enable"] = True
    for f in sch["fields"]:
        if f["name"] == "nzbFolder":
            f["value"] = f"/media/blackhole/{app}/nzb"
        if f["name"] == "watchFolder":
            f["value"] = f"/media/blackhole/{app}/watch"
    s, r = call(app, "POST", "/api/v3/downloadclient", sch)
    assert s < 300, (s, r)


# --- webhook ---------------------------------------------------------------------------------------------------------

def webhook_resource(app, name, url, password=SECRET, **flags):
    sch = [x for x in call(app, "GET", "/api/v3/notification/schema")[1] if x["implementation"] == "Webhook"][0]
    sch["name"] = name
    for k in list(sch):
        if k.startswith("on") and isinstance(sch[k], bool):
            sch[k] = flags.get(k, sch.get("supportsO" + k[1:], False))
    for f in sch["fields"]:
        if f["name"] == "url":
            f["value"] = url
        if f["name"] == "method":
            f["value"] = 1
        if f["name"] == "username":
            f["value"] = "predatarr"
        if f["name"] == "password":
            f["value"] = password
    return sch


@section
def webhook_schema(app):
    sch = [x for x in call(app, "GET", "/api/v3/notification/schema")[1] if x["implementation"] == "Webhook"][0]
    fields = [f'{f["name"]} ({f.get("type")}{", privacy " + f["privacy"] if f.get("privacy") not in (None, "normal") else ""})'
              for f in sch["fields"]]
    method = next((f.get("selectOptions") for f in sch["fields"] if f["name"] == "method"), None)
    flags = sorted(k for k in sch if k.startswith("on") and isinstance(sch[k], bool))
    supports = sorted(k for k in sch if k.startswith("supportsOn") and sch[k])
    finding(f"{app}: Webhook notification schema",
            "fields: " + "; ".join(fields),
            "method options: %s" % [(o["value"], o["name"]) for o in method or []],
            "event flags: " + ", ".join(flags),
            "supported (supportsOn*=true): " + ", ".join(supports),
            "other top level: " + ", ".join(sorted(k for k in sch if not k.startswith(("on", "supportsOn")) and k not in ("fields", "presets"))))


@section
def webhook_save(app):
    hook("/_reset")
    hook("/_status?code=401")
    s1, r1 = call(app, "POST", "/api/v3/notification", webhook_resource(app, "probe-401", f"{HOOK}/hook/{app}/401"))
    hook("/_status?code=500")
    s2, r2 = call(app, "POST", "/api/v3/notification", webhook_resource(app, "probe-500", f"{HOOK}/hook/{app}/500"))
    s2f, r2f = call(app, "POST", "/api/v3/notification?forceSave=true", webhook_resource(app, "probe-500f", f"{HOOK}/hook/{app}/500f"))
    hook("/_status?code=200")
    s3, r3 = call(app, "POST", "/api/v3/notification", webhook_resource(app, "Webhook (predatarr)", f"{HOOK}/hook/{app}"))
    tested = events()
    finding(f"{app}: creating a webhook (POST /api/v3/notification)",
            f"receiver answers 401 -> {s1} {errmsg(r1) if s1 >= 300 else ''}",
            f"receiver answers 500 -> {s2} {errmsg(r2) if s2 >= 300 else ''}",
            f"receiver answers 500, ?forceSave=true -> {s2f} {errmsg(r2f) if s2f >= 300 else ''}",
            f"receiver answers 200 -> {s3}",
            "requests the saves sent: %s" % [(e["method"], e["path"], (e["body"] or {}).get("eventType") if isinstance(e["body"], dict) else e["body"]) for e in tested])
    for n in ("probe-401", "probe-500", "probe-500f"):
        for x in call(app, "GET", "/api/v3/notification")[1]:
            if x["name"] == n:
                call(app, "DELETE", f"/api/v3/notification/{x['id']}")
    t = next((e for e in tested if e["path"] == f"/hook/{app}"), None)
    if t:
        auth = t["headers"].get("authorization", "")
        finding(f"{app}: what a webhook request looks like (the save's test event)",
                "headers: " + ", ".join(sorted(t["headers"])),
                "authorization: %s" % ("Basic <base64 of predatarr:secret>" if auth.startswith("Basic ") else repr(auth)),
                "basic credentials decode to the configured pair: %s" % (
                    __import__("base64").b64decode(auth[6:]).decode() == f"predatarr:{SECRET}" if auth.startswith("Basic ") else False),
                "content-type: %s; user-agent: %s" % (t["headers"].get("content-type"), t["headers"].get("user-agent")),
                "test payload fields: " + keys_of(t["body"]),
                "test payload: " + json.dumps(t["body"])[:600])
    mine = next(x for x in call(app, "GET", "/api/v3/notification")[1] if x["name"] == "Webhook (predatarr)")
    pw = next(f.get("value") for f in mine["fields"] if f["name"] == "password")
    # PUT the read-back resource unchanged: does the masked password survive?
    hook("/_reset")
    s4, _ = call(app, "PUT", f"/api/v3/notification/{mine['id']}", mine)
    after = events(f"/hook/{app}")
    auth = after[-1]["headers"].get("authorization", "") if after else ""
    ok = auth.startswith("Basic ") and __import__("base64").b64decode(auth[6:]).decode() == f"predatarr:{SECRET}"
    s5, _ = call(app, "POST", "/api/v3/notification/test", mine)
    finding(f"{app}: reading a webhook back and saving it again",
            f"GET password field value -> {pw!r}",
            f"PUT of the read-back resource -> {s4}; it sent {len(after)} test request(s); the stored password still works: {ok}",
            f"POST /notification/test -> {s5}",
            "name unique? second POST with the same name -> %s %s" % (
                lambda r: (r[0], errmsg(r[1]) if r[0] >= 300 else ""))(call(app, "POST", "/api/v3/notification", webhook_resource(app, "Webhook (predatarr)", f"{HOOK}/hook/{app}/dup"))))
    for x in call(app, "GET", "/api/v3/notification")[1]:
        if x["name"] == "Webhook (predatarr)" and x["id"] != mine["id"]:
            call(app, "DELETE", f"/api/v3/notification/{x['id']}")


def payloads(app, since):
    return [e for e in hook("/_log") if e["path"] == f"/hook/{app}" and e["t"] >= since and isinstance(e["body"], dict)]


def basic_ok(e):
    import base64
    a = e["headers"].get("authorization", "")
    return a.startswith("Basic ") and base64.b64decode(a[6:]).decode() == f"predatarr:{SECRET}"


def show_events(app, since, label):
    got = payloads(app, since)
    lines = [f'{e["body"].get("eventType")}: {e["bytes"]} bytes, credentials ok {basic_ok(e)}; fields: {keys_of(e["body"])}' for e in got]
    finding(f"{app}: events after {label}", *(lines or ["none"]))
    return got


@section
def radarr_events():
    profile = prepare("radarr", "/media/movies")
    t0 = time.time()
    matrix = add_movie(profile, 603, "The Matrix (1999)")
    godfather = add_movie(profile, 238, "The Godfather (1972)")
    wait("Matrix import", 180, lambda: call("radarr", "GET", f"/api/v3/movie/{matrix}")[1].get("hasFile"))
    wait_commands("radarr")
    got = show_events("radarr", t0, "adding two movies (one with a file on disk)")
    added = [e["body"] for e in got if e["body"].get("eventType") == "MovieAdded"]
    if added:
        finding("radarr: MovieAdded payload", json.dumps(added[0])[:900])
    # Grab and import through a blackhole client.
    blackhole("radarr")
    t1 = time.time()
    title = "The.Godfather.1972.1080p.BluRay.x264-PROBE"
    s, r = call("radarr", "POST", "/api/v3/release/push", {"title": title, "downloadUrl": f"{HOOK}/x.nzb", "protocol": "usenet",
                                                            "publishDate": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "indexer": "probe"})
    finding("radarr: release push", f"-> {s} approved={r[0].get('approved') if isinstance(r, list) and r else r}"
            f" rejections={r[0].get('rejections') if isinstance(r, list) and r else ''}")
    wait("Grab webhook", 60, lambda: any(e["body"].get("eventType") == "Grab" for e in payloads("radarr", t1)))
    grab = [e["body"] for e in payloads("radarr", t1) if e["body"].get("eventType") == "Grab"]
    if grab:
        finding("radarr: Grab payload", json.dumps(grab[0])[:1500])
    os.makedirs(f"/media/blackhole/radarr/watch/{title}", exist_ok=True)
    shutil.copy("/media/movies/Inception (2010)/Inception (2010) Bluray-1080p German DL.mkv",
                f"/media/blackhole/radarr/watch/{title}/{title}.mkv")
    imported = wait("automatic import", 90, lambda: call("radarr", "GET", f"/api/v3/movie/{godfather}")[1].get("hasFile"))
    if not imported:
        q = call("radarr", "GET", "/api/v3/queue?includeMovie=false")[1]
        rec = next((x for x in q.get("records", []) if x.get("movieId") == godfather), None)
        finding("radarr: the blackhole download in the queue", json.dumps({k: rec.get(k) for k in ("status", "trackedDownloadStatus", "trackedDownloadState", "statusMessages", "downloadId")} if rec else q)[:900])
        if rec:
            files = call("radarr", "GET", f"/api/v3/manualimport?downloadId={urllib.request.quote(rec['downloadId'])}&filterExistingFiles=false")[1]
            f = files[0]
            s, r = call("radarr", "POST", "/api/v3/command", {"name": "ManualImport", "importMode": "auto", "files": [
                {"path": f["path"], "movieId": godfather, "quality": f["quality"], "languages": f["languages"], "downloadId": rec["downloadId"],
                 "releaseGroup": f.get("releaseGroup")}]})
            wait("manual import", 90, lambda: call("radarr", "GET", f"/api/v3/movie/{godfather}")[1].get("hasFile"))
    wait_commands("radarr")
    got = show_events("radarr", t1, "a pushed release is grabbed and its download imported")
    dl = [e["body"] for e in got if e["body"].get("eventType") == "Download"]
    if dl:
        finding("radarr: Download payload", json.dumps(dl[0])[:1500])
    # Rename, file delete, movie delete.
    t2 = time.time()
    nm = call("radarr", "GET", "/api/v3/config/naming")[1]
    nm.update(renameMovies=True, standardMovieFormat="{Movie.Title}.{Release.Year}.{Quality.Full}")
    call("radarr", "PUT", f"/api/v3/config/naming/{nm['id']}", nm)
    files = call("radarr", "GET", f"/api/v3/moviefile?movieId={matrix}")[1]
    call("radarr", "POST", "/api/v3/command", {"name": "RenameFiles", "movieId": matrix, "files": [f["id"] for f in files]})
    wait_commands("radarr")
    time.sleep(3)
    files = call("radarr", "GET", f"/api/v3/moviefile?movieId={matrix}")[1]
    call("radarr", "DELETE", f"/api/v3/moviefile/{files[0]['id']}")
    time.sleep(3)
    call("radarr", "DELETE", f"/api/v3/movie/{godfather}?deleteFiles=false&addImportExclusion=false")
    time.sleep(5)
    got = show_events("radarr", t2, "rename, deleting a movie file, deleting a movie")
    for ev in ("Rename", "MovieFileDelete", "MovieDelete"):
        b = next((e["body"] for e in got if e["body"].get("eventType") == ev), None)
        if b:
            finding(f"radarr: {ev} payload", json.dumps(b)[:900])


@section
def sonarr_events():
    profile = prepare("sonarr", "/media/tv")
    t0 = time.time()
    bb = add_series(profile, 81189, "Breaking Bad")
    wait("Breaking Bad import", 240, lambda: len(call("sonarr", "GET", f"/api/v3/episodefile?seriesId={bb}")[1]) >= 2)
    wait_commands("sonarr", 180)
    got = show_events("sonarr", t0, "adding a series with two episode files on disk")
    added = [e["body"] for e in got if e["body"].get("eventType") == "SeriesAdd"]
    if added:
        finding("sonarr: SeriesAdd payload", json.dumps(added[0])[:900])
    blackhole("sonarr")
    t1 = time.time()
    title = "Breaking.Bad.S01E03.1080p.BluRay.x264-PROBE"
    s, r = call("sonarr", "POST", "/api/v3/release/push", {"title": title, "downloadUrl": f"{HOOK}/y.nzb", "protocol": "usenet",
                                                            "publishDate": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "indexer": "probe"})
    finding("sonarr: release push", f"-> {s} approved={r[0].get('approved') if isinstance(r, list) and r else r}"
            f" rejections={r[0].get('rejections') if isinstance(r, list) and r else ''}")
    wait("Grab webhook", 60, lambda: any(e["body"].get("eventType") == "Grab" for e in payloads("sonarr", t1)))
    grab = [e["body"] for e in payloads("sonarr", t1) if e["body"].get("eventType") == "Grab"]
    if grab:
        finding("sonarr: Grab payload", json.dumps(grab[0])[:1500])
    os.makedirs(f"/media/blackhole/sonarr/watch/{title}", exist_ok=True)
    shutil.copy("/media/tv/Breaking Bad/Season 01/Breaking Bad - S01E02 - Cats in the Bag Bluray-1080p.mkv",
                f"/media/blackhole/sonarr/watch/{title}/{title}.mkv")
    def has_e3():
        return any(e["episodeNumber"] == 3 and e["hasFile"] for e in call("sonarr", "GET", f"/api/v3/episode?seriesId={bb}")[1] if e["seasonNumber"] == 1)
    if not wait("automatic import", 90, has_e3):
        q = call("sonarr", "GET", "/api/v3/queue")[1]
        rec = next((x for x in q.get("records", []) if x.get("seriesId") == bb), None)
        finding("sonarr: the blackhole download in the queue", json.dumps({k: rec.get(k) for k in ("status", "trackedDownloadStatus", "trackedDownloadState", "statusMessages", "downloadId")} if rec else q)[:900])
        if rec:
            files = call("sonarr", "GET", f"/api/v3/manualimport?downloadId={urllib.request.quote(rec['downloadId'])}&filterExistingFiles=false")[1]
            f = files[0]
            call("sonarr", "POST", "/api/v3/command", {"name": "ManualImport", "importMode": "auto", "files": [
                {"path": f["path"], "seriesId": bb, "episodeIds": [e["id"] for e in f["episodes"]], "quality": f["quality"],
                 "languages": f["languages"], "downloadId": rec["downloadId"], "releaseGroup": f.get("releaseGroup")}]})
            wait("manual import", 90, has_e3)
    wait_commands("sonarr")
    got = show_events("sonarr", t1, "a pushed release is grabbed and its download imported")
    dl = [e["body"] for e in got if e["body"].get("eventType") == "Download"]
    if dl:
        finding("sonarr: Download payload", json.dumps(dl[0])[:1500])
    t2 = time.time()
    nm = call("sonarr", "GET", "/api/v3/config/naming")[1]
    nm.update(renameEpisodes=True, standardEpisodeFormat="{Series.Title}.S{season:00}E{episode:00}.{Quality.Full}")
    call("sonarr", "PUT", f"/api/v3/config/naming/{nm['id']}", nm)
    files = call("sonarr", "GET", f"/api/v3/episodefile?seriesId={bb}")[1]
    call("sonarr", "POST", "/api/v3/command", {"name": "RenameFiles", "seriesId": bb, "files": [f["id"] for f in files]})
    wait_commands("sonarr")
    time.sleep(3)
    files = call("sonarr", "GET", f"/api/v3/episodefile?seriesId={bb}")[1]
    call("sonarr", "DELETE", f"/api/v3/episodefile/{files[0]['id']}")
    time.sleep(5)
    got = show_events("sonarr", t2, "rename and deleting an episode file")
    for ev in ("Rename", "EpisodeFileDelete"):
        b = next((e["body"] for e in got if e["body"].get("eventType") == ev), None)
        if b:
            finding(f"sonarr: {ev} payload", json.dumps(b)[:900])


def torznab(app, name):
    sch = [x for x in call(app, "GET", "/api/v3/indexer/schema")[1] if x["implementation"] == "Torznab"][0]
    sch.update(name=name, enableRss=True, enableAutomaticSearch=True, enableInteractiveSearch=True)
    for f in sch["fields"]:
        if f["name"] == "baseUrl":
            f["value"] = "http://torznab:8080/ok"
        if f["name"] == "apiKey":
            f["value"] = "k"
        if f["name"] == "categories":
            f["value"] = [2040] if app == "radarr" else [5040]
    return call(app, "POST", "/api/v3/indexer", sch)


@section
def health_events(app):
    before = call(app, "GET", "/api/v3/health")[1]
    t0 = time.time()
    s, ix = torznab(app, "probe health indexer")
    call(app, "POST", "/api/v3/command", {"name": "CheckHealth"})
    wait_commands(app)
    time.sleep(5)
    during = call(app, "GET", "/api/v3/health")[1]
    t1 = time.time()
    if s < 300:
        call(app, "DELETE", f"/api/v3/indexer/{ix['id']}")
    call(app, "POST", "/api/v3/command", {"name": "CheckHealth"})
    wait_commands(app)
    time.sleep(5)
    after = call(app, "GET", "/api/v3/health")[1]
    finding(f"{app}: GET /api/v3/health",
            "item fields: " + (", ".join(sorted(before[0])) if before else "(empty list)"),
            "before (no indexer): %s" % [(h.get("source"), h.get("type"), h.get("message", "")[:120], h.get("wikiUrl")) for h in before],
            f"an RSS-enabled indexer added -> {s} {errmsg(ix) if s >= 300 else ''}",
            "with it: %s" % [(h.get("source"), h.get("type")) for h in during],
            "after deleting it again: %s" % [(h.get("source"), h.get("type")) for h in after])
    got = show_events(app, t0, "the indexer checks recovering and failing again")
    for e in got:
        finding(f"{app}: {e['body'].get('eventType')} payload ({'after deleting' if e['t'] >= t1 else 'after adding'} the indexer)", json.dumps(e["body"])[:700])


@section
def webhook_failures(app):
    """How the *arr treats a receiver that fails: backoff in its NotificationStatus table."""
    mine = next(x for x in call(app, "GET", "/api/v3/notification")[1] if x["name"] == "Webhook (predatarr)")
    hook("/_reset")
    hook("/_status?code=500")
    sent = []
    for i in range(3):
        s, _ = call(app, "POST", "/api/v3/command", {"name": "CheckHealth"})
        # A rename of nothing still runs; the cheapest event to provoke is the test.
        s, r = call(app, "POST", "/api/v3/notification/test", mine)
        sent.append(s)
        time.sleep(2)
    hook("/_status?code=200")
    rows = dump_status(app)
    t = time.time()
    if app == "radarr":
        add_movie(prepare("radarr", "/media/movies"), 242, "The Godfather Part III (1990)")
    else:
        add_series(prepare("sonarr", "/media/tv"), 334824, "Dark")
    time.sleep(10)
    delivered = [e["body"].get("eventType") for e in payloads(app, t)]
    hook("/_status?code=200&delay=40")
    t = time.time()
    s, r = call(app, "POST", "/api/v3/notification/test", mine)
    slow = time.time() - t
    hook("/_status?code=200")
    finding(f"{app}: a failing or slow receiver",
            f"POST /notification/test while it answers 500 -> {sent} {errmsg(r) if s >= 300 else ''}",
            "NotificationStatus rows after the failures: %s" % rows,
            f"a real event right after (receiver back to 200): delivered {delivered}; rows now {dump_status(app)}",
            f"receiver takes 40 s: the test returned {s} after {slow:.1f} s {errmsg(r) if s >= 300 else ''}")


def dump_status(app):
    d = f"/tmp/db-{app}"
    os.makedirs(d, exist_ok=True)
    for f in (f"{app}.db", f"{app}.db-wal", f"{app}.db-shm"):
        if os.path.exists(f"/cfg/{app}/{f}"):
            shutil.copy(f"/cfg/{app}/{f}", f"{d}/{f}")
    c = sqlite3.connect(f"{d}/{app}.db")
    names = dict(c.execute("select Id, Name from Notifications"))
    return [(names.get(r[0]),) + r[1:] for r in c.execute(
        "select ProviderId, InitialFailure, MostRecentFailure, EscalationLevel, DisabledTill from NotificationStatus")]


# --- custom formats and profiles ---------------------------------------------------------------------------------------

@section
def language_formats(app):
    sch = call(app, "GET", "/api/v3/customformat/schema")[1]
    lang = next(x for x in sch if x["implementation"] == "LanguageSpecification")
    opts = next(f for f in lang["fields"] if f["name"] == "value").get("selectOptions") or []
    finding(f"{app}: LanguageSpecification schema",
            "fields: %s" % [(f["name"], f.get("type"), f.get("value")) for f in lang["fields"]],
            "options (first/special): %s" % [(o["value"], o["name"]) for o in opts if o["value"] < 1 or o["name"] in ("German", "English", "Japanese", "Original")],
            "option count: %d" % len(opts),
            "other implementations: %s" % sorted(x["implementation"] for x in sch))
    german = next(o["value"] for o in opts if o["name"] == "German")
    body = {"name": "German Audio (predatarr)", "includeCustomFormatWhenRenaming": False, "specifications": [
        {"name": "German", "implementation": "LanguageSpecification", "negate": False, "required": True,
         "fields": [{"name": "value", "value": german}]}]}
    s, cf = call(app, "POST", "/api/v3/customformat", body)
    s2, r2 = call(app, "POST", "/api/v3/customformat", body)
    profiles = call(app, "GET", "/api/v3/qualityprofile")[1]
    p = next(x for x in profiles if x["name"] == "Any")
    item = next((fi for fi in p["formatItems"] if fi["format"] == cf["id"]), None)
    finding(f"{app}: creating a language custom format",
            f"POST /customformat -> {s}; again with the same name -> {s2} {errmsg(r2) if s2 >= 300 else ''}",
            "read back: " + json.dumps(cf)[:500],
            f"every profile lists it at once: {all(any(fi['format'] == cf['id'] for fi in x['formatItems']) for x in profiles)}; its score in 'Any': {item and item['score']}",
            "profile fields: " + ", ".join(sorted(p)),
            f"'Any' before: upgradeAllowed={p['upgradeAllowed']} minFormatScore={p['minFormatScore']} cutoffFormatScore={p['cutoffFormatScore']} minUpgradeFormatScore={p.get('minUpgradeFormatScore')}")
    title = {"radarr": "The.Matrix.1999.German.DL.1080p.BluRay.x264-GRP", "sonarr": "Breaking.Bad.S01E01.German.DL.1080p.BluRay.x264-GRP"}[app]
    plain = title.replace("German.DL.", "")
    before = call(app, "GET", "/api/v3/parse?title=" + urllib.request.quote(title))[1]
    for fi in p["formatItems"]:
        if fi["format"] == cf["id"]:
            fi["score"] = 100
    p["cutoffFormatScore"] = max(p["cutoffFormatScore"], 100)
    p["upgradeAllowed"] = True
    s3, r3 = call(app, "PUT", f"/api/v3/qualityprofile/{p['id']}", p)
    back = call(app, "GET", f"/api/v3/qualityprofile/{p['id']}")[1]
    after = call(app, "GET", "/api/v3/parse?title=" + urllib.request.quote(title))[1]
    eng = call(app, "GET", "/api/v3/parse?title=" + urllib.request.quote(plain))[1]
    multi = call(app, "GET", "/api/v3/parse?title=" + urllib.request.quote(title.replace("German.DL", "MULTi")))[1]
    pick = lambda r: (r.get("customFormatScore"), [c["name"] for c in r.get("customFormats", [])], [l["name"] for l in (r.get("languages") or (r.get("parsedMovieInfo") or r.get("parsedEpisodeInfo") or {}).get("languages") or [])])
    finding(f"{app}: scoring it in a profile (PUT /qualityprofile/{{id}} with the whole read-back profile)",
            f"PUT -> {s3} {errmsg(r3) if s3 >= 300 else ''}; read back score {next(fi['score'] for fi in back['formatItems'] if fi['format'] == cf['id'])}, cutoffFormatScore {back['cutoffFormatScore']}",
            f"parse '{title}' before scoring: score, formats, languages = {pick(before)}",
            f"after: {pick(after)}",
            f"'{plain}' (no language tag): {pick(eng)}",
            f"MULTi: {pick(multi)}")
    # Partial profile PUT: only id + formatItems.
    s4, r4 = call(app, "PUT", f"/api/v3/qualityprofile/{p['id']}", {"id": p["id"], "formatItems": back["formatItems"]})
    finding(f"{app}: PUT /qualityprofile with only id and formatItems", f"-> {s4} {errmsg(r4) if s4 >= 300 else ''}")
    # Deleting the format: do profiles drop it?
    s5, _ = call(app, "DELETE", f"/api/v3/customformat/{cf['id']}")
    left = any(fi["format"] == cf["id"] for x in call(app, "GET", "/api/v3/qualityprofile")[1] for fi in x["formatItems"])
    finding(f"{app}: DELETE /customformat/{{id}} of a scored format", f"-> {s5}; still listed in a profile: {left}")
    # Recreate for the delay profile probe.
    s, cf = call(app, "POST", "/api/v3/customformat", body)
    p = call(app, "GET", f"/api/v3/qualityprofile/{p['id']}")[1]
    for fi in p["formatItems"]:
        if fi["format"] == cf["id"]:
            fi["score"] = 100
    call(app, "PUT", f"/api/v3/qualityprofile/{p['id']}", p)


# --- media management -----------------------------------------------------------------------------------------------

@section
def media_management(app):
    mm = call(app, "GET", "/api/v3/config/mediamanagement")[1]
    orig = dict(mm)
    mm["importExtraFiles"] = True
    mm["extraFileExtensions"] = "srt,ass"
    s, r = call(app, "PUT", f"/api/v3/config/mediamanagement/{mm['id']}", mm)
    back = call(app, "GET", "/api/v3/config/mediamanagement")[1]
    changed = sorted(k for k in back if back.get(k) != orig.get(k))
    s2, r2 = call(app, "PUT", f"/api/v3/config/mediamanagement/{mm['id']}", {"id": mm["id"], "importExtraFiles": False, "extraFileExtensions": "srt"})
    back2 = call(app, "GET", "/api/v3/config/mediamanagement")[1]
    reset = sorted(k for k in back2 if back2.get(k) != back.get(k))
    s3, r3 = call(app, "PUT", f"/api/v3/config/mediamanagement/{mm['id']}", dict(back, extraFileExtensions="srt,../x,sub"))
    finding(f"{app}: media management",
            "fields: " + ", ".join(sorted(orig)),
            f"defaults: importExtraFiles={orig.get('importExtraFiles')} extraFileExtensions={orig.get('extraFileExtensions')!r}",
            f"PUT /config/mediamanagement/{{id}} with the whole read-back object, two fields changed -> {s}; fields that changed: {changed}",
            f"PUT with only id and the two fields -> {s2} {errmsg(r2) if s2 >= 300 else ''}; fields that changed: {reset}",
            f"PUT with an odd extension list 'srt,../x,sub' -> {s3} {errmsg(r3) if s3 >= 300 else ''}")
    call(app, "PUT", f"/api/v3/config/mediamanagement/{mm['id']}", dict(orig, importExtraFiles=True, extraFileExtensions="srt"))


# --- delay profiles -------------------------------------------------------------------------------------------------

@section
def delay_profiles(app):
    dps = call(app, "GET", "/api/v3/delayprofile")[1]
    finding(f"{app}: delay profiles", "default: " + json.dumps(dps)[:600])
    s, tag = call(app, "POST", "/api/v3/tag", {"label": "predatarr-lang-wait"})
    body = dict(dps[0])
    body.pop("id", None)
    body.update(enableUsenet=True, enableTorrent=True, preferredProtocol="usenet", usenetDelay=240, torrentDelay=240,
                bypassIfHighestQuality=False, bypassIfAboveCustomFormatScore=True, minimumCustomFormatScore=100, tags=[tag["id"]])
    s1, dp = call(app, "POST", "/api/v3/delayprofile", body)
    s2, r2 = call(app, "POST", "/api/v3/delayprofile", dict(body, tags=[]))
    finding(f"{app}: creating a tagged delay profile",
            f"POST -> {s1}; read back: {json.dumps(dp)[:500]}",
            f"a second one without tags -> {s2} {errmsg(r2) if s2 >= 300 else ''}",
            "order of all: %s" % [(x["id"], x["order"], x["tags"]) for x in call(app, "GET", "/api/v3/delayprofile")[1]])
    if s2 < 300 and isinstance(r2, dict):
        call(app, "DELETE", f"/api/v3/delayprofile/{r2['id']}")
    if app != "radarr":
        return
    # Behaviour: an English release for a tagged movie waits, a German one (score 100) bypasses.
    profile = prepare("radarr", "/media/movies")
    p = call("radarr", "GET", f"/api/v3/qualityprofile/{profile}")[1]
    lang_before = p.get("language")
    p["language"] = {"id": -1, "name": "Any"}
    s0, _ = call("radarr", "PUT", f"/api/v3/qualityprofile/{profile}", p)
    finding("radarr: the profile's own language", f"'Any' profile language before: {lang_before}; set to Any (-1) -> {s0}")
    gf2 = add_movie(profile, 240, "The Godfather Part II (1974)", tags=[tag["id"]])
    now = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    t = time.time()
    s3, r3 = call("radarr", "POST", "/api/v3/release/push", {"title": "The.Godfather.Part.II.1974.1080p.BluRay.x264-ENG", "downloadUrl": f"{HOOK}/e.nzb",
                                                              "protocol": "usenet", "publishDate": now, "indexer": "probe"})
    time.sleep(5)
    q = call("radarr", "GET", "/api/v3/queue?includeUnknownMovieItems=true")[1]
    pend = [(x.get("title"), x.get("status")) for x in q.get("records", []) if x.get("movieId") == gf2]
    s4, r4 = call("radarr", "POST", "/api/v3/release/push", {"title": "The.Godfather.Part.II.1974.German.DL.1080p.BluRay.x264-GER", "downloadUrl": f"{HOOK}/g.nzb",
                                                              "protocol": "usenet", "publishDate": now, "indexer": "probe"})
    time.sleep(8)
    q = call("radarr", "GET", "/api/v3/queue?includeUnknownMovieItems=true")[1]
    later = [(x.get("title"), x.get("status")) for x in q.get("records", []) if x.get("movieId") == gf2]
    grabs = [e["body"].get("release", {}).get("releaseTitle") for e in payloads("radarr", t) if e["body"].get("eventType") == "Grab"]
    finding("radarr: does the delay hold an English release and let a German one through?",
            f"English push -> {s3} approved {r3[0].get('approved') if isinstance(r3, list) and r3 else r3} {r3[0].get('rejections') if isinstance(r3, list) and r3 else ''}; queue for the movie: {pend}",
            f"German push -> {s4} approved {r4[0].get('approved') if isinstance(r4, list) and r4 else r4} {r4[0].get('rejections') if isinstance(r4, list) and r4 else ''} score {r4[0].get('customFormatScore') if isinstance(r4, list) and r4 else ''}; queue now: {later}",
            f"Grab webhooks since: {grabs}")


def main():
    for app in K:
        webhook_schema(app)
        webhook_save(app)
    radarr_events()
    sonarr_events()
    for app in K:
        health_events(app)
        language_formats(app)
        media_management(app)
        delay_profiles(app)
        webhook_failures(app)


main()
