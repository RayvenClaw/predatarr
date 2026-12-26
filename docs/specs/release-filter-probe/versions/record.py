"""What each version of Radarr and Sonarr reads in the titles of titles.json. Run by probe.sh, which names
the containers as `app:version` arguments, oldest first. Writes /out/filter-versions.json and prints what
changed from each version to the next."""
import collections
import json
import os
import sys
import time
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
PORT = {"radarr": 7878, "sonarr": 8989}


def get(app, version, path):
    request = urllib.request.Request(f"http://{app}-{version}:{PORT[app]}{path}", headers={"X-Api-Key": os.environ["KEY"]})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return json.load(answer)


def wait(app, version):
    for _ in range(120):
        try:
            found = get(app, version, "/api/v3/system/status")["version"]
        except OSError:
            time.sleep(2)
            continue
        assert found == version, f"{app} {version} says it is {found}"
        return
    sys.exit(f"{app} {version} did not start")


def read(app, version, title):
    """The parts of the answer the filter reads, without the ones that say nothing."""
    info = get(app, version, "/api/v3/parse?title=" + urllib.parse.quote(title))
    info = info.get("parsedMovieInfo") or info.get("parsedEpisodeInfo")
    if not info:
        return None
    quality, revision = info["quality"]["quality"], info["quality"]["revision"]
    out = {
        "quality": quality["name"],
        "source": quality["source"],
        "resolution": quality["resolution"],
        "modifier": quality.get("modifier", "none"),
        "revised": revision["version"] > 1 or revision["real"] > 0,
        "group": info.get("releaseGroup"),
        "languages": [language["name"] for language in info["languages"]],
    }
    if app == "radarr":
        out |= {"simple": info["simpleReleaseTitle"], "year": info["year"], "edition": info.get("edition")}
    else:
        out |= {"season": info["seasonNumber"], "episodes": info["episodeNumbers"], "full_season": info["fullSeason"]}
        out |= {"absolute": info["absoluteEpisodeNumbers"]}
    return {key: value for key, value in out.items() if value not in (None, "", [], False, "none")}


def main():
    versions = collections.defaultdict(list)
    for argument in sys.argv[1:]:
        app, version = argument.split(":")
        versions[app].append(version)
    titles = json.load(open(f"{HERE}/titles.json", encoding="utf-8"))
    out = {}
    for app, those in versions.items():
        asked = titles[app]
        answers = []
        for version in those:
            wait(app, version)
            with ThreadPoolExecutor(8) as pool:
                answers.append(list(pool.map(lambda title: read(app, version, title), asked)))
        rows = []
        changed = collections.defaultdict(list)
        for title, each in zip(asked, zip(*answers)):
            # Every different answer once, with the versions that gave it.
            grouped = []
            for version, answer in zip(those, each):
                same = next((g for g in grouped if g["answer"] == answer), None)
                if same is None:
                    grouped.append({"versions": [version], "answer": answer})
                else:
                    same["versions"].append(version)
            rows.append({"title": title, "answers": [g["answer"] | {"versions": g["versions"]} for g in grouped if g["answer"]]})
            for version, before, after in zip(those[1:], each, each[1:]):
                if not (before and after):
                    if before or after:
                        changed[version, "parsed at all"].append(f"{title}: {'no' if before else 'yes'}")
                    continue
                for key in before.keys() | after.keys():
                    old, new = (json.dumps(answer.get(key), ensure_ascii=False) for answer in (before, after))
                    if old != new:
                        changed[version, key].append(f"{title}: {old} -> {new}")
        out[app] = {"versions": those, "titles": rows}
        print(f"\nFINDING {app}: {len(rows)} titles, {', '.join(those)}")
        for before, version in zip(those, those[1:]):
            print(f"  {version}, against {before}:")
            for key, examples in sorted((key, e) for (v, key), e in changed.items() if v == version):
                print(f"    {key}: {len(examples)} titles, for example")
                for example in examples[:3]:
                    print(f"        {example}")
    with open("/out/filter-versions.json", "w", encoding="utf-8") as file:
        # One title a line, so that a later recording can be compared.
        file.write("{\n")
        for i, (app, data) in enumerate(out.items()):
            lines = ",\n".join(json.dumps(row, ensure_ascii=False, separators=(",", ":")) for row in data["titles"])
            file.write(f'"{app}":{{"versions":{json.dumps(data["versions"])},"titles":[\n{lines}\n]}}{"," if i == 0 else ""}\n')
        file.write("}\n")


main()
