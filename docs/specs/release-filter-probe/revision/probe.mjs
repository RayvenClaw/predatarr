// Asks a real Radarr and Sonarr what they make of releases for an item whose file is a PROPER, and for
// one whose file is a first release, below and at the profile's cutoff, under each "Propers and
// Repacks" setting (docs/specs/release-filter.md §13 P12 and P17). Run by probe.sh.
const [RK, SK] = [process.env.KEY_RADARR, process.env.KEY_SONARR];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = (base, key) => async (method, path, body) => {
  const r = await fetch(base + "/api/v3" + path, { method, headers: { "X-Api-Key": key, "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const text = await r.text();
  let json = null; try { json = JSON.parse(text); } catch {}
  if (!r.ok) throw new Error(`${method} ${path} -> ${r.status} ${text.slice(0, 400)}`);
  return json;
};
const waitCommand = async (a, id) => { for (let i = 0; i < 120; i++) { const c = await a("GET", `/command/${id}`); if (["completed", "failed", "aborted"].includes(c.status)) return c.status; await sleep(1000); } return "timeout"; };

async function setup(a, kind) {
  const cf = await a("POST", "/customformat", { name: "German", includeCustomFormatWhenRenaming: false, specifications: [{ name: "German", implementation: "ReleaseTitleSpecification", negate: false, required: true, fields: [{ name: "value", value: "\\bGerman\\b" }] }] });
  const profiles = await a("GET", "/qualityprofile");
  const p = profiles.find((x) => x.name === "HD-1080p");
  p.upgradeAllowed = true; p.minFormatScore = 0; p.cutoffFormatScore = 500; p.minUpgradeFormatScore = 1;
  p.formatItems = [{ format: cf.id, name: "German", score: 500 }];
  await a("PUT", `/qualityprofile/${p.id}`, p);
  await a("POST", "/rootfolder", { path: kind === "radarr" ? "/media/movies" : "/media/tv" });
  await a("POST", "/indexer?forceSave=true", { name: "mock", implementation: "Newznab", configContract: "NewznabSettings", protocol: "usenet", enableRss: false, enableAutomaticSearch: true, enableInteractiveSearch: true, priority: 25, tags: [],
    fields: [{ name: "baseUrl", value: "http://mock:8080" }, { name: "apiPath", value: "/api" }, { name: "apiKey", value: "x" }, { name: "categories", value: kind === "radarr" ? [2000, 2040] : [5000, 5040] }] });
  return p;
}
const show = (rs) => rs.map((r) => `    ${r.title}\n      quality=${r.quality.quality.name} v${r.quality.revision.version}${r.quality.revision.real ? ` real=${r.quality.revision.real}` : ""} cf=${r.customFormatScore} rejected=${r.rejected} ${JSON.stringify(r.rejections)}`).join("\n");
const showFiles = (name, files) => console.log(`${name} file:`, [...new Map(files.map((f) => [f.id, f])).values()].map((f) => `${f.relativePath} quality=${f.quality.quality.name} revision=${JSON.stringify(f.quality.revision)} cf=${f.customFormatScore} cutoffNotMet=${f.qualityCutoffNotMet}`));

// Every setting for every item: `items` are [what the file is, release query, title prefix].
async function ask(a, name, items) {
  for (const [what, query, prefix] of items) {
    for (const mode of ["preferAndUpgrade", "doNotUpgrade", "doNotPrefer"]) {
      const mm = await a("GET", "/config/mediamanagement");
      mm.downloadPropersAndRepacks = mode;
      await a("PUT", `/config/mediamanagement/${mm.id}`, mm);
      const rs = (await a("GET", `/release?${query}`)).filter((r) => r.title.startsWith(prefix));
      console.log(`${name} ${what} downloadPropersAndRepacks=${mode}:\n${show(rs)}`);
    }
  }
}
// First with a score the files (cf 0) do not reach, then with one they do: only then is the whole
// cutoff met, as the *arr sees it.
async function askAtBothCutoffs(a, name, p, items) {
  for (const score of [500, 0]) {
    const now = await a("GET", `/qualityprofile/${p.id}`);
    now.cutoffFormatScore = score;
    const saved = await a("PUT", `/qualityprofile/${p.id}`, now);
    console.log(`== ${name} cutoffFormatScore=${saved.cutoffFormatScore}: cutoff ${score > 0 ? "not met (score)" : "met"}`);
    await ask(a, name, items);
  }
}

async function radarr() {
  const a = api("http://radarr:7878", RK);
  const p = await setup(a, "radarr");
  const items = [];
  for (const [tmdb, what, prefix] of [[603, "PROPER file", "The.Matrix.1999."], [604, "first-release file", "The.Matrix.Reloaded.2003."]]) {
    // A library that already has the title needs no lookup (a run without the egress network).
    const [own] = await a("GET", `/movie?tmdbId=${tmdb}`);
    const [m] = own ? [] : await a("GET", `/movie/lookup?term=tmdb%3A${tmdb}`);
    const movie = own ?? await a("POST", "/movie", { ...m, qualityProfileId: p.id, rootFolderPath: "/media/movies", monitored: true, minimumAvailability: "released", addOptions: { searchForMovie: false } });
    const cmd = await a("POST", "/command", { name: "RescanMovie", movieId: movie.id });
    console.log("radarr rescan:", await waitCommand(a, cmd.id));
    let files = [];
    for (let i = 0; i < 30 && files.length === 0; i++) { files = await a("GET", `/moviefile?movieId=${movie.id}`); if (!files.length) await sleep(2000); }
    showFiles("radarr", files);
    items.push([what, `movieId=${movie.id}`, prefix]);
  }
  await askAtBothCutoffs(a, "radarr", p, items);
}
async function sonarr() {
  const a = api("http://sonarr:8989", SK);
  const p = await setup(a, "sonarr");
  const [own] = await a("GET", "/series?tvdbId=81189");
  const [s] = own ? [] : await a("GET", "/series/lookup?term=tvdb%3A81189");
  const series = own ?? await a("POST", "/series", { ...s, qualityProfileId: p.id, rootFolderPath: "/media/tv", path: "/media/tv/Breaking Bad", monitored: true, seasonFolder: true, addOptions: { searchForMissingEpisodes: false, monitor: "all" } });
  let files = [];
  for (let i = 0; i < 60 && files.length < 2; i++) {
    const cmd = await a("POST", "/command", { name: "RescanSeries", seriesId: series.id });
    await waitCommand(a, cmd.id);
    files = await a("GET", `/episodefile?seriesId=${series.id}`);
    if (files.length < 2) await sleep(3000);
  }
  showFiles("sonarr", files);
  const eps = await a("GET", `/episode?seriesId=${series.id}`);
  const id = (n) => eps.find((e) => e.seasonNumber === 1 && e.episodeNumber === n).id;
  await askAtBothCutoffs(a, "sonarr", p, [
    ["PROPER file", `episodeId=${id(1)}`, "Breaking.Bad.S01E01."],
    ["first-release file", `episodeId=${id(2)}`, "Breaking.Bad.S01E02."],
  ]);
}
for (const [name, f] of [["radarr", radarr], ["sonarr", sonarr]]) {
  try { await f(); } catch (e) { console.log(`${name} probe failed: ${e.message}`); }
}
