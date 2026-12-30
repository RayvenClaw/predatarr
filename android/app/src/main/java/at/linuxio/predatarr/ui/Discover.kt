package at.linuxio.predatarr.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Candidate
import at.linuxio.predatarr.data.Found
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import at.linuxio.predatarr.data.wire
import java.time.LocalDate
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable
import at.linuxio.predatarr.data.Page as Sheet
import at.linuxio.predatarr.data.PartialDate as Start
import at.linuxio.predatarr.data.Plan

// Titles that are announced, the rules that find them, and the parts of film series one lacks.

private val views = listOf(
    "To review" to "proposed", "Added" to "approved,adding,added,season_monitored", "Waiting" to "unmapped,pending", "Skipped" to "skipped,filtered_out,expired", "Rejected" to "rejected,failed", "All" to "",
)
private val catalogs = listOf("anime" to "Anime", "series" to "Series", "movies" to "Movies")
private val outcomes = mapOf("partial" to "incomplete", "truncated" to "cut short", "failed" to "failed")

@Serializable private data class UpcomingView(val at: Int = 0, val catalog: String = "", val format: String = "", val season: String = "", val q: String = "")

/** The seasons anime is broadcast in, from this one on, each with the days it is between. */
internal fun quarters(today: LocalDate, n: Int): List<Triple<String, Int, Int>> = (0 until n).map { i ->
    val q = (today.monthValue - 1) / 3 + i
    val year = today.year + q / 4
    val first = q % 4 * 3 + 1
    Triple("${listOf("Winter", "Spring", "Summer", "Fall")[q % 4]} $year", year * 10000 + first * 100, year * 10000 + (first + 2) * 100 + 99)
}

@Composable
fun UpcomingPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var view by rememberDraft { UpcomingView() }
    var opened by remember { mutableStateOf<Long?>(null) }
    var chosen by remember { mutableStateOf<Set<Long>>(emptySet()) }
    TopBar("Upcoming titles", { shell.back() }) { IconButton(Icons.Sliders, "Rules and settings") { shell.go(Page.Rules) } }
    val status = rememberLoaded<DiscoveryStatus>("discovery state", Topic.UPCOMING) { get("discovery/status") }.value
    val n = status?.counts?.get("proposed") ?: 0
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { delay(300); q = view.q } }
    val asked = view.copy(q = q.trim())
    LaunchedEffect(asked) { chosen = emptySet() }
    SearchBar(view.q, "Search titles") { view = view.copy(q = it.take(200)) }
    val quarters = remember { quarters(LocalDate.now(), 6) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        PickChip("Kind", listOf("" to "All kinds") + catalogs, view.catalog, "") { view = view.copy(catalog = it) }
        PickChip("Season", listOf("" to "All seasons") + quarters.map { it.first to it.first }, view.season, "") { view = view.copy(season = it) }
        PickChip("Format", listOf("" to "All formats") + FORMAT.filterKeys { it != "OTHER" && it != "MUSIC" }.toList(), view.format, "") { view = view.copy(format = it) }
    }
    Tabs(views.mapIndexed { i, (name) -> if (i == 0 && n > 0) "$name · $n" else name }, view.at) { view = view.copy(at = it) }
    val list = rememberPaged<Candidate>("upcoming $asked", Topic.UPCOMING, id = { it.anilistId }) { after ->
        val season = quarters.firstOrNull { it.first == asked.season }
        get<Sheet<Candidate>>("discovery/candidates", "state" to views[asked.at].second, "catalog" to asked.catalog, "format" to asked.format, "from" to season?.second, "to" to season?.third, "q" to asked.q, "cursor" to after, "limit" to 50).let { Chunk(it.items, it.nextCursor) }
    }
    val rows = list.paged.items.orEmpty()
    LongList(
        list, { it.anilistId }, {
            if (status?.enabled == false && asked == UpcomingView()) Empty(Icons.Calendar, "Not in use yet", "Predatarr can look for new anime, series and movies by your rules, and propose them here.", "Make a rule") { shell.go(Page.Rules) }
            else Empty(Icons.Calendar, if (asked.at == 0) "Nothing to review" else "Nothing here", if (asked.at == 0) "What your rules find next shows up here." else "No title is in this state.")
        }, Modifier.weight(1f),
        head = {
            if (status != null) item("state") {
                Row(Modifier.padding(start = Sizes.edge + 6.dp, end = Sizes.edge).padding(bottom = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                    val last = status.lastRun
                    Muted(
                        parts(
                            if (status.running) "Looking now" else if (last == null) "Never looked" else "Looked ${ago(last.startedAt, now)}${last.outcome?.let { outcomes[it] }?.let { ", $it" } ?: ""}",
                            if (status.enabled) status.nextRunAt?.let { "next ${ago(it, now, true)}" } else "not by itself", "${number(status.writesLast24h)} of ${number(status.maxAddsPerDay)} changes today",
                        ), Modifier.weight(1f),
                    )
                    Button("Look now", enabled = !status.running && !shell.busy) { shell.run { shell.api.order("discovery/run"); shell.app.live.bump(Topic.UPCOMING); shell.say("Predatarr asks the sources now.") } }
                }
            }
        },
    ) { title, first, last ->
        CardRow(first, last, chosen = if (chosen.isEmpty()) null else title.anilistId in chosen, onHold = { chosen = chosen + title.anilistId }, onClick = {
            if (chosen.isEmpty()) opened = title.anilistId else chosen = if (title.anilistId in chosen) chosen - title.anilistId else chosen + title.anilistId
        }) {
            Poster(if (title.hasCover) shell.api.url("discovery/candidates/${title.anilistId}/cover") else null, 44.dp, posterSize, if (title.catalog == "movies") Icons.Film else Icons.Tv)
            Lines(title.title, parts(title.start.text(), FORMAT.of(title.format), if (title.isSequel) "sequel" else null), if (asked.at == 0) title.decision?.plan?.text() else title.decision?.reason?.let { DISCOVERY_REASON.of(it) } ?: title.genres.take(3).joinToString(", "))
            if (asked.at != 0) MoodTag(DISCOVERY_STATE.of(title.decision?.state), mood2(title.decision?.state))
        }
    }
    if (chosen.isNotEmpty()) {
        BackHandler { chosen = emptySet() }
        val picked = chosen.toList()
        val addable = rows.filter { it.anilistId in chosen && it.decision?.state in listOf("proposed", "failed") }.map { it.anilistId }
        ToolBar(listOfNotNull(
            if (addable.isNotEmpty()) Tool(Icons.Plus, "Add ${addable.size}") { shell.question = Question("Add ${count(addable.size, "title")}?", "Each one is added as its rule says. What waits for a mapping stays here.", "Add") { shell.discover("approve", addable); chosen = emptySet() } } else null,
            Tool(Icons.Close, "Reject", "Reject the chosen") { shell.discover("reject", picked); chosen = emptySet() },
            Tool(Icons.Refresh, "Reset", "Decide about them anew") { shell.question = Question("Reset ${count(picked.size, "title")}?", "What was decided for them is forgotten, and they are checked against your rules again.", "Reset") { shell.discover("reset", picked); chosen = emptySet() } },
            Tool(Icons.Back, "Cancel") { chosen = emptySet() },
        ))
    }
    BottomSheet(opened, { "Upcoming" }, { opened = null }) { id -> CandidateSheet(id) }
}

private fun mood2(state: String?) = when (state) { "added", "season_monitored" -> Mood.GOOD; "failed" -> Mood.BAD; "approved", "adding" -> Mood.BUSY; "unmapped" -> Mood.WARN; else -> Mood.QUIET }

private fun Shell.discover(action: String, ids: List<Long>, mapping: DiscoveryActions? = null) = run {
    val done: DiscoveryActionResult = api.post("discovery/actions", mapping ?: DiscoveryActions(action, ids))
    app.live.bump(Topic.UPCOMING)
    val what = when (action) { "approve" -> "will be added"; "reject" -> "rejected"; "map" -> "mapped, and planned anew in a moment"; else -> "will be decided about anew" }
    say(if (done.affected.isEmpty()) "Nothing was done: it has changed meanwhile, or it needs a mapping first." else "${count(done.affected.size, "title")} $what." + if (done.skipped.isNotEmpty()) " ${number(done.skipped.size)} left as they are." else "")
}

private val vias = mapOf("manual" to "picked by hand", "arm" to "from ARM", "kometa" to "from Kometa Anime-IDs", "fribb" to "from Fribb anime-lists", "prequel" to "from its prequel")
private val confidences = mapOf("confirmed" to "confirmed", "inferred" to "inferred", "conflict" to "the sources disagree", "unmapped" to "unmapped")
private fun Answer.said() = "TVDB $tvdbId${season?.let { ", season $it" } ?: ""}"

@Composable
private fun CandidateSheet(id: Long) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val now = now
    val context = LocalContext.current
    val loaded = rememberLoaded<CandidateDetail>("candidate $id", Topic.UPCOMING) { get("discovery/candidates/$id") }
    Await(loaded) { t ->
        val movie = t.format == "MOVIE"
        val d = t.decision
        val plan = d?.plan?.let { p -> runCatching { wire.decodeFromJsonElement(Plan.serializer(), p) }.getOrNull() }
        val arr = if (plan?.kind == "add_movie" || plan == null && movie) "Radarr" else "Sonarr"
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Card {
                Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    if (t.hasCover) Poster(shell.api.url("discovery/candidates/$id/cover"), 88.dp, Modifier.size(88.dp, 130.dp), if (movie) Icons.Film else Icons.Tv)
                    Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                        Text(t.title, style = Type.title)
                        if (t.titles.native != null) Muted(t.titles.native)
                        Muted(parts(Start(t.start.year?.toInt(), t.start.month?.toInt(), t.start.day?.toInt()).text(), FORMAT.of(t.format), t.episodes?.let { count(it, "episode") }))
                        if (d != null) MoodTag(DISCOVERY_STATE.of(d.state), mood2(d.state))
                    }
                }
                val about = parts(t.studios.joinToString(", "), t.genres.joinToString(", "), t.language, if (t.source == "anilist") "${number(t.popularity)} AniList users" else null)
                if (about.isNotEmpty()) Muted(about)
            }
            if (d?.reason != null) Notice(DISCOVERY_REASON.of(d.reason), Icons.Info)
            for (w in d?.warnings.orEmpty()) Notice(if (w == "series_type_mismatch") "The series is not of the type anime in Sonarr. Predatarr won't change that." else w.replace('_', ' '))
            if (plan != null) Fact("In $arr", plan.text())
            if (d?.retryAt != null) Muted("$arr could not take it yet. Next try ${ago(d.retryAt, now, coming = true)}.")
            else if (d?.state == "approved") Muted("Waiting to be added to $arr, within the changes allowed for a day.")
            val state = d?.state
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (d != null && state !in listOf("rejected", "adding", "added", "season_monitored")) Button(if (state == "approved") "Take it back" else "Reject", Modifier.weight(1f), Icons.Close) { shell.discover("reject", listOf(id)) }
                if (state in listOf("proposed", "failed") && plan != null) Button(if (state == "failed") "Try again" else "Add to $arr", Modifier.weight(1f), Icons.Check, primary = true) { shell.discover("approve", listOf(id)) }
            }
            if (d != null && state !in listOf("adding", "approved", "pending")) TextButton("Decide about it anew by your rules") { shell.discover("reset", listOf(id)) }
            Card(spacing = 2.dp, title = "Your rules") {
                if (t.trace.isEmpty()) Muted("No rule has looked at this title yet.")
                for (line in t.trace) Fact(line.rule, if (line.result == "match") "Matches" else DISCOVERY_REASON.of(line.result))
            }
            val m = t.mapping
            val mapped = if (movie) m?.tmdbId else m?.tvdbId
            Card(spacing = 2.dp, title = if (movie) "Which movie it is" else "Which series it is") {
                Fact(if (movie) "TMDB" else "TVDB", if (mapped == null) (if (m?.confidence == "conflict") "The sources disagree" else "Not known yet") else parts("$mapped", m?.season?.takeIf { !movie }?.let { "season $it" }, m?.via?.let { vias.of(it) }, m?.confidence?.let { confidences.of(it) }))
                val e = t.evidence
                if (movie) { FactIf("ARM", e.movie?.arm?.let { "TMDB $it" }); FactIf("Fribb anime-lists", e.movie?.fribb?.let { "TMDB $it" }) }
                FactIf("ARM", e.arm?.said()); FactIf("Kometa Anime-IDs", e.kometa?.said()); FactIf("Fribb anime-lists", e.fribb?.said())
                FactIf("Its prequel", e.prequel?.let { "TVDB ${it.tvdbId}${it.season?.let { s -> ", season $s" } ?: ""}" })
            }
            if (state !in listOf("adding", "added", "season_monitored") && (mapped == null || m?.confidence != "confirmed")) MapPicker(t, movie)
            if (t.siteUrl != null) TextButton("Read more on ${when (t.source) { "anilist" -> "AniList"; "tvmaze" -> "TVmaze"; else -> "Wikidata" }}") { shell.web(context, t.siteUrl) }
            if (t.malId != null) TextButton("Open on MyAnimeList") { shell.web(context, "https://myanimelist.net/anime/${t.malId}") }
            d?.updatedAt?.let { Muted("Changed ${ago(it, now)}") }
        }
    }
}

/** Somebody says which title of TVDB or TMDB it is. */
@Composable
private fun MapPicker(t: CandidateDetail, movie: Boolean) {
    val shell = shell
    val arrs = rememberInstances().filter { it.kind == if (movie) "radarr" else "sonarr" }
    var instance by remember { mutableStateOf(t.decision?.instanceId) }
    val where = instance ?: arrs.firstOrNull()?.id
    var found by remember { mutableStateOf<List<Triple<Long, String, String>>?>(null) }
    var id by remember { mutableStateOf<Long?>(null) }
    var season by remember { mutableStateOf<Long?>(null) }
    Card(title = "Say it yourself") {
        if (arrs.size > 1) Pick("Look it up in", arrs.map { it.id to it.name }, where) { instance = it }
        if (where != null) Button("Find it by its title", Modifier.fillMaxWidth(), Icons.Search, enabled = !shell.busy) {
            shell.run {
                found = if (movie) shell.api.get<List<MovieSuggestion>>("discovery/candidates/${t.anilistId}/tmdb-suggestions", "instance_id" to where).map { Triple(it.tmdbId, it.title + (it.year?.let { y -> " ($y)" } ?: ""), parts("TMDB ${it.tmdbId}", if (it.inLibrary) "in Radarr" else null)) }
                else shell.api.get<List<Suggestion>>("discovery/candidates/${t.anilistId}/tvdb-suggestions", "instance_id" to where).map { Triple(it.tvdbId, it.title + (it.year?.let { y -> " ($y)" } ?: ""), parts("TVDB ${it.tvdbId}", count(it.seasons, "season"), if (it.inLibrary) "in Sonarr" else null)) }
            }
        }
        found?.let { all ->
            if (all.isEmpty()) Muted("Nothing was found for this title.")
            for ((one, name, hint) in all) NavRow(name, hint, arrow = false, trailing = { if (id == one) Pic(Icons.Check, look.accentText, 20.dp) }, chosen = id == one) { id = one }
        }
        NumberField(id, if (movie) "TMDB id of the movie" else "TVDB id", least = 1, most = Int.MAX_VALUE.toLong(), empty = "", last = movie) { id = it }
        if (!movie) NumberField(season, "Season", hint = "Leave it empty if TVDB has none for it yet.", most = 1000, empty = "", last = true) { season = it }
        Button("Use this", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = id != null && !shell.busy) {
            shell.discover("map", emptyList(), DiscoveryActions("map", listOf(t.anilistId), id.takeIf { movie }, id.takeUnless { movie }, season.takeUnless { movie }))
        }
    }
}

// ---- the rules ----

private val sources = listOf("anilist" to "AniList", "arm" to "ARM, for TVDB and TMDB ids", "kometa" to "Kometa Anime-IDs", "fribb" to "Fribb anime-lists", "tvmaze" to "TVmaze, for series", "wikidata" to "Wikidata, for movies")
private val sourceErrors = mapOf("source_unreachable" to "Not reachable", "source_rate_limited" to "Too many requests", "source_error" to "Answered with an error", "source_response_too_large" to "Answer too large", "source_invalid_response" to "Answer not readable")

@Composable
fun RulesPage() {
    val shell = shell
    val now = now
    val rules = rememberLoaded<List<RuleOut>>("rules", Topic.SETUP) { get("discovery/rules") }
    val instances = rememberInstances()
    val status = rememberLoaded<DiscoveryStatus>("discovery state", Topic.UPCOMING) { get("discovery/status") }.value
    SubPage("Discovery", { IconButton(Icons.Plus, "New rule") { if (instances.isEmpty()) shell.say("Add a Sonarr or Radarr first.") else shell.go(Page.OneRule()) } }) {
        Await(rules) { all ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (all.isEmpty()) Empty(Icons.Sparkles, "No rules yet", "A rule says which upcoming anime, series or movies you want, and whether to add them by itself or list them for you to pick.", "Make a rule".takeIf { instances.isNotEmpty() }) { shell.go(Page.OneRule()) }
                for ((catalog, name) in catalogs) {
                    val own = all.filter { (it.definition.catalog ?: "anime") == catalog }
                    if (own.isNotEmpty()) Card(spacing = 0.dp, title = name) {
                        for (r in own) {
                            val d = r.definition
                            val where = d.radarr?.instanceId ?: d.sonarr?.instanceId
                            NavRow(d.name, parts(if (d.enabled == false) "Switched off" else if (d.action == "add") "Adds by itself" else "Proposes", "to ${instances.firstOrNull { it.id == where }?.name ?: "instance $where"}", "place ${r.position}"), if (d.radarr != null) Icons.Film else Icons.Tv, if (d.enabled == false) look.muted else look.accent) { shell.go(Page.OneRule(r.id)) }
                        }
                    }
                }
            }
        }
        status?.let { s ->
            val health = with(s.sources) { mapOf("anilist" to anilist, "arm" to arm, "kometa" to kometa, "fribb" to fribb, "tvmaze" to tvmaze, "wikidata" to wikidata) }
            Card(spacing = 2.dp, title = "Where it looks") {
                for ((key, name) in sources) health[key]?.let { h ->
                    val bad = h.lastErrorAt != null && h.lastErrorAt > (h.lastOkAt ?: 0)
                    Fact(name, parts(h.lastOkAt?.let { "worked ${ago(it, now)}" } ?: "not asked yet", h.lastError?.let { "${sourceErrors.of(it).replaceFirstChar(Char::lowercase)} ${ago(h.lastErrorAt, now)}" }), trailing = { if (bad) Pic(Icons.Alert, look.warn, 18.dp) })
                }
                for (l in s.lists) Muted("${l.name}: ${count(l.entries, "entry", "entries")}, fetched ${ago(l.fetchedAt, now)}${if (l.stale) ", unchanged for over 30 days" else ""}")
            }
        }
        RuleSettings()
    }
}

@Composable
private fun RuleSettings() {
    val shell = shell
    val loaded = rememberLoaded<DiscoverySettings>("discovery settings", Topic.SETUP) { get("discovery/settings") }
    val was = loaded.value ?: return
    var draft by remember(was) { mutableStateOf(was) }
    Card(title = "Settings") {
        Toggle("Ask the sources by itself", draft.discoveryEnabled == true, hint = "Otherwise only “Look now” does.") { draft = draft.copy(discoveryEnabled = it) }
        NumberField(draft.fetchInterval?.div(3600), "Every so many hours", least = 6, most = 168) { draft = draft.copy(fetchInterval = it?.times(3600)) }
        NumberField(draft.seasonsAhead, "Broadcast seasons ahead", hint = "Winter, spring, summer, fall. 0 is only the one that runs.", most = 4) { draft = draft.copy(seasonsAhead = it) }
        NumberField(draft.maxAddsPerRun, "Added by itself each time", hint = "0 turns adding by itself off everywhere.", most = 100) { draft = draft.copy(maxAddsPerRun = it) }
        NumberField(draft.maxAddsPerDay, "Changes in Sonarr and Radarr a day", hint = "What you approve counts too.", least = 1, most = 500) { draft = draft.copy(maxAddsPerDay = it) }
        NumberField(draft.unmappedGiveUpDays, "Days until it gives up finding an id", hint = "Counted from the start of the title.", least = 1, most = 365) { draft = draft.copy(unmappedGiveUpDays = it) }
        NumberField(draft.lookbackDays, "Days to look back", hint = "A show that began this long ago still counts.", most = 60) { draft = draft.copy(lookbackDays = it) }
        NumberField(draft.maxPages, "AniList pages each time", hint = "50 shows a page.", least = 1, most = 100) { draft = draft.copy(maxPages = it) }
        NumberField(draft.anilistRpm, "AniList requests a minute", hint = "AniList allows 30.", least = 1, most = 30) { draft = draft.copy(anilistRpm = it) }
        NumberField(draft.mappingListRefresh?.div(86_400), "Days until the id lists are fetched again", least = 1, most = 30, last = true) { draft = draft.copy(mappingListRefresh = it?.times(86_400)) }
        if (draft != was) Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
            if (listOf(draft.fetchInterval, draft.seasonsAhead, draft.maxAddsPerRun, draft.maxAddsPerDay, draft.unmappedGiveUpDays, draft.lookbackDays, draft.maxPages, draft.anilistRpm, draft.mappingListRefresh).any { it == null }) shell.say("Every field needs a number.")
            else shell.run { loaded.value = shell.api.send<DiscoverySettings, DiscoverySettings>("PATCH", "discovery/settings", draft); shell.app.live.bump(Topic.UPCOMING); shell.say("Saved.") }
        }
    }
    Guard(draft != was)
}

private val genres = mapOf(
    "anime" to "Action, Adventure, Comedy, Drama, Ecchi, Fantasy, Hentai, Horror, Mahou Shoujo, Mecha, Music, Mystery, Psychological, Romance, Sci-Fi, Slice of Life, Sports, Supernatural, Thriller",
    "series" to "Action, Adventure, Children, Comedy, Crime, DIY, Drama, Espionage, Family, Fantasy, Food, History, Horror, Legal, Medical, Music, Mystery, Nature, Romance, Science-Fiction, Sports, Supernatural, Thriller, Travel, War, Western",
    "movies" to "Action, Adventure, Animation, Comedy, Crime, Documentary, Drama, Family, Fantasy, History, Horror, Music, Mystery, Romance, Science Fiction, Thriller, War, Western",
).mapValues { it.value.split(", ") }
private val seriesKinds = "Scripted, Animation, Reality, Talk Show, Documentary, Game Show, News, Sports, Variety, Award Show, Panel Show".split(", ").map { it to it }
private val material = listOf(
    "ORIGINAL" to "Original", "MANGA" to "Manga", "LIGHT_NOVEL" to "Light novel", "VISUAL_NOVEL" to "Visual novel", "VIDEO_GAME" to "Video game", "GAME" to "Game", "NOVEL" to "Novel", "WEB_NOVEL" to "Web novel", "DOUJINSHI" to "Doujinshi", "COMIC" to "Comic",
    "PICTURE_BOOK" to "Picture book", "ANIME" to "Anime", "LIVE_ACTION" to "Live action", "MULTIMEDIA_PROJECT" to "Multimedia project", "OTHER" to "Other",
)

/** Where a rule begins: what makes sense for anime makes none for a drama. */
internal fun blank(catalog: String): Match {
    val anime = catalog == "anime"
    return Match(
        countries = if (anime) listOf("JP") else emptyList(), formats = when (catalog) { "anime" -> listOf("TV", "ONA"); "movies" -> listOf("MOVIE"); else -> listOf("TV") }, genres = IncExc(if (anime) listOf("Hentai") else emptyList(), emptyList()),
        languages = emptyList(), minEpisodes = null, minPopularity = if (anime) 5000 else 0, sequels = if (catalog == "movies") "filter" else "library_only", sources = IncExc(emptyList(), emptyList()), tags = TagFilter(emptyList(), emptyList(), 60), titleExclude = if (anime) listOf("recap") else emptyList(),
    )
}

/** What the server would refuse of a rule, in words. */
internal fun fault(d: RuleDef): String? {
    val m = d.match ?: return "It says nothing."
    val lists = listOf(m.tags?.excludeAny, m.tags?.includeAny, m.languages, m.titleExclude).map { it.orEmpty() }
    val tags = d.radarr?.tags ?: d.sonarr?.tags.orEmpty()
    return when {
        d.name.trim().length !in 1..64 -> "Give it a name of at most 64 characters."
        (d.radarr?.instanceId ?: d.sonarr?.instanceId ?: 0) == 0L -> "Choose the instance it adds to."
        (d.radarr?.rootFolder ?: d.sonarr?.rootFolder).isNullOrEmpty() -> "Choose a folder."
        (d.radarr?.qualityProfileId ?: d.sonarr?.qualityProfileId ?: 0) == 0L -> "Choose a quality profile."
        d.catalog == "anime" && d.sonarr != null && m.formats.isNullOrEmpty() -> "Pick at least one format."
        m.countries.orEmpty().size > 16 || m.countries.orEmpty().any { !Regex("[A-Z]{2}").matches(it) } -> "Countries are two letters each, such as JP, CN, KR."
        tags.size > 8 || tags.any { !Regex("[a-z0-9-]{1,32}").matches(it) } -> "At most 8 tags, of a to z, 0 to 9 and hyphens."
        lists.any { it.size > 32 || it.any { one -> one.length > 64 } } -> "A list has at most 32 entries of 64 characters each."
        m.minPopularity == null || m.tags?.minRank == null -> "Every field needs a number."
        else -> null
    }
}

@Composable
fun RulePage(id: Long?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    if (id == null) RuleForm(null)
    else {
        val loaded = rememberLoaded<RuleOut>("rule $id") { get("discovery/rules/$id") }
        val rule = loaded.value
        if (rule == null) { TopBar("Rule", { shell.back() }); Await(loaded) { } } else RuleForm(rule)
    }
}

/** A field for a list, typed with commas. */
@Composable
fun ListField(value: List<String>, label: String, hint: String? = null, last: Boolean = false, shape: (String) -> String = { it }, onChange: (List<String>) -> Unit) {
    var text by rememberSaveable { mutableStateOf(value.joinToString(", ")) }
    fun read(typed: String) = typed.split(',').map { shape(it.trim()) }.filter { it.isNotEmpty() }
    LaunchedEffect(value) { if (read(text) != value) text = value.joinToString(", ") }
    Field(text, { text = it; onChange(read(it)) }, label, hint = hint, last = last)
}

@Composable
private fun ColumnScope.RuleForm(rule: RuleOut?) {
    val shell = shell
    val spot = spot
    val instances = rememberInstances()
    var def by rememberDraft {
        rule?.definition?.let { d -> blank(d.catalog ?: "anime").let { b -> d.copy(match = d.match?.let { m -> m.copy(tags = m.tags ?: b.tags, genres = m.genres ?: b.genres, sources = m.sources ?: b.sources, minPopularity = m.minPopularity ?: 0, sequels = m.sequels ?: b.sequels) } ?: b) } }
            ?: RuleDef(action = "propose", catalog = "anime", enabled = true, match = blank("anime"), name = "", sonarr = SonarrDest(0, "future", 0, "", false, true, listOf("predatarr-discover")))
    }
    var position by rememberSaveable { mutableStateOf<Long?>(rule?.position ?: 0) }
    val start = remember { def to position }
    val movie = def.radarr != null
    val anime = def.catalog == "anime"
    val m = def.match ?: blank("anime")
    fun match(next: Match) { def = def.copy(match = next) }
    val arrs = instances.filter { it.kind == if (movie) "radarr" else "sonarr" }
    val where = (def.radarr?.instanceId ?: def.sonarr?.instanceId ?: 0).takeIf { it > 0 }
    LaunchedEffect(arrs.size, movie) { if (where == null && arrs.isNotEmpty()) def = def.copy(sonarr = def.sonarr?.copy(instanceId = arrs.first().id), radarr = def.radarr?.copy(instanceId = arrs.first().id)) }
    val options = if (where != null) rememberLoaded<SonarrOptions>("rule options $movie $where") { get("discovery/${if (movie) "radarr" else "sonarr"}/$where/options") } else null
    LaunchedEffect(options?.value) {
        options?.value?.let { o ->
            def = def.copy(
                sonarr = def.sonarr?.let { it.copy(rootFolder = it.rootFolder.ifEmpty { o.rootFolders.firstOrNull().orEmpty() }, qualityProfileId = it.qualityProfileId.takeIf { q -> q > 0 } ?: o.qualityProfiles.firstOrNull()?.id ?: 0) },
                radarr = def.radarr?.let { it.copy(rootFolder = it.rootFolder.ifEmpty { o.rootFolders.firstOrNull().orEmpty() }, qualityProfileId = it.qualityProfileId.takeIf { q -> q > 0 } ?: o.qualityProfiles.firstOrNull()?.id ?: 0) },
            )
        }
    }
    var preview by remember { mutableStateOf<RulePreview?>(null) }
    LaunchedEffect(def) { preview = null }
    fun choose(catalog: String, toRadarr: Boolean) {
        def = def.copy(
            catalog = catalog, match = if (catalog != def.catalog) blank(catalog) else m.copy(formats = if (toRadarr) listOf("MOVIE") else blank(catalog).formats),
            sonarr = if (toRadarr) null else def.sonarr ?: SonarrDest(0, "future", 0, "", false, true, listOf("predatarr-discover")), radarr = if (toRadarr) def.radarr ?: RadarrDest(0, "released", 0, "", false, listOf("predatarr-discover")) else null,
        )
    }
    TopBar(rule?.definition?.name ?: "New rule", { shell.back() }) {
        if (rule != null) IconButton(Icons.Trash, "Delete") {
            shell.question = Question("Delete “${rule.definition.name}”?", "What it matched stays as it is; nothing in Sonarr or Radarr changes.", "Delete", danger = true) { shell.run { shell.api.delete("discovery/rules/${rule.id}"); shell.app.live.bump(Topic.SETUP, Topic.UPCOMING); shell.leave(spot) } }
        }
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
        Field(def.name, { def = def.copy(name = it) }, "Name")
        Toggle("Switched on", def.enabled != false) { def = def.copy(enabled = it) }
        NumberField(position, "Place", hint = "Lower ones go first. The first rule that matches owns a title.", most = 1000) { position = it }
        Choice("What it finds", listOf(("anime" to false) to "Anime shows", ("anime" to true) to "Anime films", ("series" to false) to "Series", ("movies" to true) to "Movies"), (def.catalog ?: "anime") to movie) { choose(it.first, it.second) }
        Note(when { anime -> "From AniList, added to ${if (movie) "Radarr" else "Sonarr"}."; movie -> "From Wikidata, added to Radarr."; else -> "From TVmaze, added to Sonarr." })
        Choice("When a title matches", listOf("propose" to "List it for me", "add" to "Add it by itself"), def.action ?: "propose") { def = def.copy(action = it) }
        if (def.action == "add") Muted("Only with a confirmed ${if (movie) "TMDB" else "TVDB"} id, and within the changes allowed for a day.")
        Card(title = "Where it goes") {
            if (arrs.isEmpty()) Muted("Add a ${if (movie) "Radarr" else "Sonarr"} first; this rule sends to it.")
            else Pick("Instance", arrs.map { it.id to it.name }, where) { to -> if (to != null) def = def.copy(sonarr = def.sonarr?.copy(instanceId = to, rootFolder = "", qualityProfileId = 0), radarr = def.radarr?.copy(instanceId = to, rootFolder = "", qualityProfileId = 0)) }
            if (options != null) Await(options) { o ->
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Pick("Folder", o.rootFolders.map { it to it }, def.radarr?.rootFolder ?: def.sonarr?.rootFolder.orEmpty()) { def = def.copy(sonarr = def.sonarr?.copy(rootFolder = it), radarr = def.radarr?.copy(rootFolder = it)) }
                    Pick("Quality profile", listOf(0L to "Choose one") + o.qualityProfiles.map { it.id to it.name }, def.radarr?.qualityProfileId ?: def.sonarr?.qualityProfileId ?: 0) { def = def.copy(sonarr = def.sonarr?.copy(qualityProfileId = it), radarr = def.radarr?.copy(qualityProfileId = it)) }
                }
            }
            def.sonarr?.let { s ->
                Pick("Watch for", listOf("future" to "Future episodes", "all" to "All episodes", "firstSeason" to "First season", "latestSeason" to "Latest season", "none" to "None"), s.monitor ?: "future", hint = "For new series. Of a sequel only the new season is watched for.") { def = def.copy(sonarr = s.copy(monitor = it)) }
                Toggle("A folder for each season", s.seasonFolder != false) { def = def.copy(sonarr = s.copy(seasonFolder = it)) }
                Toggle("Search for aired episodes at once", s.searchOnAdd == true) { def = def.copy(sonarr = s.copy(searchOnAdd = it)) }
                ListField(s.tags.orEmpty(), "Tags in Sonarr", "With commas between. Made if missing.") { def = def.copy(sonarr = s.copy(tags = it)) }
            }
            def.radarr?.let { r ->
                Pick("Search for it once it is", listOf("released" to "Released", "inCinemas" to "In cinemas", "announced" to "Announced"), r.minimumAvailability ?: "released") { def = def.copy(radarr = r.copy(minimumAvailability = it)) }
                Toggle("Search for the movie at once", r.searchOnAdd == true) { def = def.copy(radarr = r.copy(searchOnAdd = it)) }
                ListField(r.tags.orEmpty(), "Tags in Radarr", "With commas between. Made if missing.") { def = def.copy(radarr = r.copy(tags = it)) }
            }
        }
        Card(title = if (movie) "Which movies" else "Which shows") {
            if (anime && !movie) Some("Formats", listOf("TV", "TV_SHORT", "ONA", "OVA", "SPECIAL").map { it to FORMAT.of(it) }, m.formats.orEmpty().toSet()) { match(m.copy(formats = it.toList())) }
            ListField(m.countries.orEmpty(), "Countries", "Two letters each. Empty is any. ${if (anime) "JP, CN, KR" else "US, GB, DE"}", shape = String::uppercase) { match(m.copy(countries = it)) }
            NumberField(m.minPopularity, "Popularity of at least", hint = when { anime -> "AniList users with it on a list. Sequels of your shows are let through."; movie -> "How many Wikipedias have an article about it. Most announced films have a few."; else -> "The weight TVmaze gives it, 0 to 100. Later seasons of your shows are let through." }, most = 10_000_000) { match(m.copy(minPopularity = it)) }
            if (!movie) NumberField(m.minEpisodes, "Episodes, at least", hint = "A show whose number is not known yet passes.", least = 1, most = 10_000, empty = "Any") { match(m.copy(minEpisodes = it)) }
            if (def.catalog != "movies") Pick("Sequels", listOf("library_only" to "Only of what I have", "filter" to "Like new shows", "skip" to "Never"), m.sequels ?: "library_only") { match(m.copy(sequels = it)) }
            val known = genres.getValue(def.catalog ?: "anime").map { it to it }
            val g = m.genres ?: IncExc()
            PickMany("Only these genres", known, g.includeAny.orEmpty(), none = "Any") { match(m.copy(genres = g.copy(includeAny = it))) }
            PickMany("Without these genres", known, g.excludeAny.orEmpty()) { match(m.copy(genres = g.copy(excludeAny = it))) }
            val from = if (anime) material else if (def.catalog == "series") seriesKinds else emptyList()
            if (from.isNotEmpty()) {
                val s = m.sources ?: IncExc()
                PickMany(if (anime) "Only made from" else "Only this kind of show", from, s.includeAny.orEmpty(), hint = "What is not known passes.", none = "Any") { match(m.copy(sources = s.copy(includeAny = it))) }
                PickMany(if (anime) "Not made from" else "Not this kind of show", from, s.excludeAny.orEmpty()) { match(m.copy(sources = s.copy(excludeAny = it))) }
            }
            if (!anime) ListField(m.languages.orEmpty(), "Original languages", "By name: English, German. Empty is any.") { match(m.copy(languages = it)) }
            if (anime) {
                val t = m.tags ?: TagFilter()
                ListField(t.includeAny.orEmpty(), "Only with these tags", "Tags of AniList. Empty is any.") { match(m.copy(tags = t.copy(includeAny = it))) }
                ListField(t.excludeAny.orEmpty(), "Without these tags", "For example Isekai.") { match(m.copy(tags = t.copy(excludeAny = it))) }
                NumberField(t.minRank, "A tag counts from this rank", hint = "How well it fits the show, 0 to 100.", most = 100) { match(m.copy(tags = t.copy(minRank = it))) }
            }
            ListField(m.titleExclude.orEmpty(), "Without titles that contain", "For example recap, picture drama.", last = true) { match(m.copy(titleExclude = it)) }
        }
        Button("Try it", Modifier.fillMaxWidth(), Icons.Play, enabled = !shell.busy) {
            fault(def.copy(name = def.name.ifBlank { "Preview" }))?.let { return@Button shell.say(it) }
            shell.run { preview = shell.api.send<RulePreviewIn, RulePreview>("POST", "discovery/rules/preview", RulePreviewIn(def.copy(name = def.name.ifBlank { "Preview" }))) }
        }
        preview?.let { p ->
            Card(spacing = 2.dp) {
                Text("${number(p.counts.firstOrNull { it.key == "match" }?.count ?: 0)} of ${number(p.candidates)} known titles match", style = Type.row)
                for (c in p.counts.filter { it.key != "match" }) Fact(DISCOVERY_REASON.of(c.key), number(c.count))
                if (p.samples.isNotEmpty()) Muted("Such as ${p.samples.take(5).joinToString(", ") { it.title }}")
                if (!p.libraryKnown) Muted("${if (movie) "Radarr" else "Sonarr"} has not been read yet, so sequels count as not in your library.")
            }
        }
    }
    SaveBar(rule == null || (def to position) != start, if (rule == null) "Make the rule" else "Save") {
        val at = position ?: return@SaveBar shell.say("Its place needs a number.")
        fault(def)?.let { return@SaveBar shell.say(it) }
        shell.run {
            shell.api.change(if (rule == null) "POST" else "PUT", if (rule == null) "discovery/rules" else "discovery/rules/${rule.id}", RuleIn(def.copy(name = def.name.trim()), at))
            shell.app.live.bump(Topic.SETUP, Topic.UPCOMING)
            shell.say("Saved.")
            shell.leave(spot)
        }
    }
}

// ---- film series ----

@Serializable private data class FilmsView(val instance: Long? = null, val q: String = "", val soon: Boolean = false, val sort: String = "")

@Composable
fun FilmSeriesPage(start: String = "") = Column(Modifier.fillMaxSize()) {
    val shell = shell
    var view by rememberDraft { FilmsView(q = start) }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { delay(300); q = view.q } }
    val asked = view.copy(q = q.trim())
    var head by remember { mutableStateOf<CollectionsOut?>(null) }
    TopBar("Film series", { shell.back() })
    SearchBar(view.q, "Search series or films") { view = view.copy(q = it.take(200)) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        PickChip("Fewest missing first", listOf("" to "Fewest missing first", "title" to "By name"), view.sort, "") { view = view.copy(sort = it) }
        Chip("With films not out yet", view.soon) { view = view.copy(soon = !view.soon) }
        val radarrs = rememberInstances().filter { it.kind == "radarr" }
        if (radarrs.size > 1) for (one in radarrs) Chip(one.name, view.instance == one.id) { view = view.copy(instance = if (view.instance == one.id) null else one.id) }
    }
    val list = rememberPaged<FilmCollection>("films $asked", Topic.LIBRARY, id = { it.tmdbId }) { after ->
        val page = get<CollectionsOut>("collections", "instance" to asked.instance, "q" to asked.q, "upcoming" to true.takeIf { asked.soon }, "sort" to asked.sort, "offset" to after)
        if (after == null) head = page
        Chunk(page.collections, page.nextOffset?.toString())
    }
    LongList(
        list, { it.tmdbId }, {
            val h = head
            if (h?.asked == 0L) Empty(Icons.Film, "No Radarr is connected", "Radarr knows which films belong together.", "To the instances") { shell.go(Page.Instances) }
            else if (h != null && h.problems.isNotEmpty()) Empty(Icons.Alert, "${h.problems.first().name} did not answer", SYNC_ERROR.of(h.problems.first().code))
            else if (asked.q.isNotEmpty()) Empty(Icons.Search, "No film series matches", "Try another word.")
            else Empty(Icons.Check, "Nothing is missing", "Every film series you have a part of is complete.")
        }, Modifier.weight(1f), between = 12.dp,
        head = {
            item("head") {
                Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(8.dp)) {
                    head?.let { h ->
                        Muted("${count(h.missing, "film")} missing from ${count(h.total, "series", "series")} you have a part of.")
                        for (p in h.problems) Notice(SYNC_ERROR.of(p.code), title = "${p.name} did not answer")
                    }
                }
            }
        },
    ) { c, _, _ ->
        Card(Modifier.padding(horizontal = Sizes.edge), spacing = 4.dp, title = c.title) {
            Muted("${number(c.owned)} of ${count(c.owned + c.missing, "film")} in the library${if (c.presets.any { it.monitored }) ". Radarr adds the missing ones by itself" else ""}.")
            for (part in c.parts) {
                val film = part.film
                val page = film.instances.firstOrNull { it.libraryId != null }?.libraryId
                Row(Modifier.fillMaxWidth().tap { if (page != null) shell.go(Page.OneTitle(page)) else if (part.owned) shell.say("It is in Radarr, and shows up in the library after the next sync.") else shell.go(Page.AddTitle(film.found(), c.presets)) }.padding(vertical = 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Poster(film.poster?.let { shell.api.url("lookup/cover", "u" to it) }, 44.dp, posterSize)
                    Lines(film.title, film.year?.toString() ?: "No date yet")
                    if (part.owned) MoodTag(if (part.hasFile) "In the library" else "No file yet", if (part.hasFile) Mood.GOOD else Mood.QUIET)
                    else { if (!part.out) Tag("Not out yet"); Pic(Icons.Plus, look.accentText) }
                }
            }
        }
    }
}

/** The same film as somebody would have found it by its name. */
private fun LookupTitle.found() = wire.decodeFromJsonElement(Found.serializer(), wire.encodeToJsonElement(LookupTitle.serializer(), this))
