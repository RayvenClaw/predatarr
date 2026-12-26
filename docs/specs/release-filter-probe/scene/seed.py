"""The library of probe.sh, written into a stopped Sonarr's database (made-up names and ids)."""
import json, sqlite3

db = sqlite3.connect("/config/sonarr.db")
STANDARD, ANIME = 0, 2
LONG_AGO = "2020-01-01 00:00:00Z"


def insert(table, **values):
    cols = ", ".join(f'"{c}"' for c in values)
    return db.execute(f'INSERT INTO "{table}" ({cols}) VALUES ({", ".join("?" * len(values))})', list(values.values())).lastrowid


def series(tvdb, title, episodes, kind=STANDARD, scene=False):
    """`episodes`: (season, episode, scene season, scene episode, absolute, has a file)."""
    seasons = sorted({e[0] for e in episodes})
    clean = title.lower().replace(" ", "")
    sid = insert("Series", TvdbId=tvdb, TvRageId=0, TvMazeId=0, Title=title, TitleSlug=clean, CleanTitle=clean, SortTitle=title.lower(),
                 Status=1, Images="[]", Path=f"/config/tv/{title}", Monitored=1, SeasonFolder=1, Runtime=45, SeriesType=kind,
                 UseSceneNumbering=int(scene), Year=2020, Seasons=json.dumps([{"seasonNumber": s, "monitored": True} for s in seasons]),
                 Actors="[]", Ratings="{}", Genres="[]", QualityProfileId=4, Tags="[]", Added=LONG_AGO, OriginalLanguage=1,
                 LastInfoSync="2099-01-01 00:00:00Z")
    for s, e, ss, se, absolute, has_file in episodes:
        fid = 0
        if has_file:
            fid = insert("EpisodeFiles", SeriesId=sid, Quality=json.dumps({"quality": 7, "revision": {"version": 1, "real": 0, "isRepack": False}}),
                         Size=1_000_000_000, DateAdded=LONG_AGO, SeasonNumber=s, RelativePath=f"S{s:02}E{e:02}.mkv", Languages="[1]")
        insert("Episodes", SeriesId=sid, SeasonNumber=s, EpisodeNumber=e, Title=f"Part {s}-{e}", EpisodeFileId=fid,
               AbsoluteEpisodeNumber=absolute, SceneSeasonNumber=ss, SceneEpisodeNumber=se, Monitored=1, AirDateUtc=LONG_AGO,
               AirDate="2020-01-01", Ratings="{}", Images="[]", UnverifiedSceneNumbering=0, TvdbId=tvdb * 100 + s * 10 + e, Runtime=45)


def mapping(tvdb, term, season, scene_season, origin=None, mode=None):
    insert("SceneMappings", TvdbId=tvdb, SeasonNumber=season, SearchTerm=term, ParseTerm=term.lower().replace(" ", ""), Title=term,
           Type="Probe", SceneSeasonNumber=scene_season, SceneOrigin=origin, SearchMode=mode)


# Two seasons on TVDB that the scene counts as three: S01E03 is scene S02E01, S02E01 is scene S03E01.
SPLIT = [(1, 1, 1, 1, 1, 0), (1, 2, 1, 2, 2, 0), (1, 3, 2, 1, 3, 0), (1, 4, 2, 2, 4, 0), (2, 1, 3, 1, 5, 1), (2, 2, 3, 2, 6, 0)]
PLAIN = [(s, e, None, None, (s - 1) * 2 + e, 0) for s in (1, 2) for e in (1, 2)]
series(900001, "Plainshow", PLAIN)
series(900002, "Splitshow", SPLIT, scene=True)
series(900003, "Splitanime", SPLIT, kind=ANIME, scene=True)
# Alternate titles with a season of their own; no episode has a scene number.
series(900004, "Aliasshow", PLAIN)
mapping(900004, "Aliasshow", 2, 5)
series(900005, "Renamedshow", PLAIN)
mapping(900005, "Renamedshow Next", 2, 1)
# The same, beside scene numbers: once in the scene's numbering, once in TVDB's.
series(900006, "Mixedscene", SPLIT, scene=True)
mapping(900006, "Mixedscene", 3, 7)
series(900007, "Mixedtvdb", SPLIT, scene=True)
mapping(900007, "Mixedtvdb", 2, 7, origin="tvdb")
db.commit()
