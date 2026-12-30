package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Episode
import at.linuxio.predatarr.data.GroupHunt
import at.linuxio.predatarr.data.GroupHunted
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.LibraryFile
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.Title
import at.linuxio.predatarr.data.TitleDetail
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.DubMark
import at.linuxio.predatarr.data.gen.DubReport
import at.linuxio.predatarr.data.gen.FormatCounts
import at.linuxio.predatarr.data.gen.LibraryFacets
import at.linuxio.predatarr.data.gen.LibraryFormats
import java.io.IOException
import kotlinx.coroutines.delay
import okhttp3.HttpUrl

/** What the library shows. [now] is set for whoever came to search. */
data class ShelfView(
    val media: String? = null, val files: String? = null, val instance: Long? = null, val q: String = "", val sort: String = "title", val now: Boolean = false,
    val profile: Long? = null, val status: String? = null, val genre: String? = null, val monitored: Boolean? = null,
) {
    val narrowed get() = listOfNotNull(files.takeIf { it != "missing" }, instance, profile, status, genre, monitored).size
}

private val sorts = listOf(
    "title" to "Title, A to Z", "-title" to "Title, Z to A", "-added" to "Added last", "-released" to "Newest release", "released" to "Oldest release", "-rating" to "Best rated", "-size" to "Largest", "-year" to "Newest year",
)
private val fileStates = listOf(null to "Any", "complete" to "All there", "missing" to "Some missing", "none" to "None")
private val states = mapOf("tba" to "TBA", "announced" to "Announced", "inCinemas" to "In cinemas", "released" to "Released", "deleted" to "Gone from the metadata", "continuing" to "Continuing", "ended" to "Ended", "upcoming" to "Upcoming")

fun Api.poster(title: Title) = poster(title.id, title.images)
fun Api.poster(title: TitleDetail) = poster(title.id, title.images)
private fun Api.poster(id: Long, images: Map<String, String>): HttpUrl? = images["poster"]?.let { url("library/$id/images/poster", "v" to it) }

@Composable
fun LibraryPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val settings = settings
    MainBar("Library")
    // a hidden one is there as long as somebody is on it
    val tabs = listOf("Titles" to true, "NZB library" to settings.shows(Page.Nzbs(0)), "Moments" to settings.shows(Page.Moments)).withIndex().filter { (i, tab) -> tab.second || i == shell.place }
    if (tabs.size > 1) Tabs(tabs.map { it.value.first }, tabs.indexOfFirst { it.index == shell.place }) { shell.place = tabs[it].index }
    when (shell.place) {
        1 -> NzbList(null, Modifier.weight(1f))
        2 -> MomentList(Modifier.weight(1f))
        else -> TitleGrid()
    }
}

@Composable
private fun ColumnScope.TitleGrid() {
    val shell = shell
    val view = shell.shelf
    val held = wordsOf(rememberInstances().map { it.kind }.filter { !isMovies(it) }) { it.titles }.upper().ifEmpty { "Series" }
    var ordering by remember { mutableStateOf(false) }
    var counting by remember { mutableStateOf(false) }
    Spacer(Modifier.height(10.dp))
    SearchBar(view.q, "Search the library", now = view.now) { shell.shelf = view.copy(q = it, now = false) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        Chip(sorts.first { it.first == view.sort }.second, view.sort != "title", Icons.Sort) { ordering = true }
        Chip(if (view.narrowed > 0) "Filters · ${view.narrowed}" else "Filters", view.narrowed > 0, Icons.Filter) { ordering = true }
        Chip("Movies", view.media == "movie", Icons.Film) { shell.shelf = view.copy(media = if (view.media == "movie") null else "movie") }
        Chip(held, view.media == "series", Icons.Tv) { shell.shelf = view.copy(media = if (view.media == "series") null else "series") }
        Chip("Files missing", view.files == "missing") { shell.shelf = view.copy(files = if (view.files == "missing") null else "missing") }
        Chip("File formats", false, Icons.Chart) { counting = true }
    }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (view.q != q) { delay(300); q = view.q } }
    val asked = view.copy(q = q, now = false)
    val list = rememberPaged<Title>("shelf $asked", Topic.LIBRARY, id = { it.id }) { after ->
        val from = after?.toInt() ?: 0
        val page = get<Shelf>("library", "media" to asked.media, "files" to asked.files, "instance" to asked.instance, "profile" to asked.profile, "status" to asked.status, "genre" to asked.genre, "monitored" to asked.monitored, "q" to asked.q, "sort" to asked.sort, "offset" to from, "limit" to 60)
        Chunk(page.items, (from + page.items.size).takeIf { page.items.isNotEmpty() && it < page.total }?.toString(), page.total)
    }
    val state = rememberLazyGridState()
    OnAgain { state.animateScrollToItem(0) }
    // another choice begins at the top; coming back to this one does not
    var shown by rememberSaveable { mutableStateOf("$asked") }
    LaunchedEffect("$asked") { if (shown != "$asked") { shown = "$asked"; state.scrollToItem(0) } }
    val paged = list.paged
    Await(paged.items, paged.trouble, paged::again, Modifier.weight(1f)) { titles ->
        if (titles.isEmpty()) return@Await if (asked.q.isNotEmpty()) Empty(Icons.Search, "Not in the library", "Nothing here is called “${asked.q}”.", "Look for it to add") { shell.go(Page.FindTitle(asked.media ?: "movie")) }
        else if (asked.narrowed > 0 || asked.files != null || asked.media != null) Empty(Icons.Filter, "Nothing fits", "No title fits these filters.", "Show everything") { shell.shelf = ShelfView(sort = asked.sort) }
        else Empty(Icons.Library, "Nothing here", "The titles of your instances show up here after their first sync.")
        LazyVerticalGrid(
            GridCells.Adaptive(104.dp), Modifier.fillMaxSize(), state, PaddingValues(start = Sizes.edge, end = Sizes.edge, top = 4.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            paged.total?.let { item("total", { GridItemSpan(maxLineSpan) }) { Muted(count(it, "title"), Modifier.padding(horizontal = 6.dp)) } }
            items(titles, { it.id }) { title -> Tile(title) }
        }
        LaunchedEffect(state, paged) {
            snapshotFlow { ((state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= state.layoutInfo.totalItemsCount - 18) to paged.items?.size }.collect { (near) -> if (near) list.grow() }
        }
    }
    val facets = rememberLoaded<LibraryFacets>("facets", Topic.LIBRARY) { get("library/facets") }.value
    BottomSheet(view.takeIf { ordering }, { "Order and filters" }, { ordering = false }) { set ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
            Choice("Order", sorts, set.sort) { shell.shelf = set.copy(sort = it) }
            Choice("Files", fileStates, set.files) { shell.shelf = set.copy(files = it) }
            Choice("Monitored", listOf(null to "Any", true to "Yes", false to "No"), set.monitored) { shell.shelf = set.copy(monitored = it) }
            if (facets != null) {
                if (facets.instances.size > 1) Pick("Instance", listOf<Pair<Long?, String>>(null to "All") + facets.instances.map { it.id to "${it.name} · ${number(it.count)}" }, set.instance) { shell.shelf = set.copy(instance = it, profile = null) }
                val at = set.instance ?: facets.instances.singleOrNull()?.id
                val profiles = facets.profiles.filter { it.instanceId == at }
                if (profiles.isNotEmpty()) Pick("Quality profile", listOf<Pair<Long?, String>>(null to "Any") + profiles.map { it.id to "${it.name} · ${number(it.count)}" }, set.profile) { shell.shelf = set.copy(instance = at, profile = it) }
                Pick("Status", listOf<Pair<String?, String>>(null to "Any") + facets.statuses.map { it.value to "${states.of(it.value)} · ${number(it.count)}" }, set.status) { shell.shelf = set.copy(status = it) }
                Pick("Genre", listOf<Pair<String?, String>>(null to "Any") + facets.genres.map { it.value to "${it.value} · ${number(it.count)}" }, set.genre) { shell.shelf = set.copy(genre = it) }
            }
            if (set.narrowed > 0) TextButton("Clear the filters") { shell.shelf = ShelfView(set.media, sort = set.sort, q = set.q) }
            Button("Show", Modifier.fillMaxWidth(), primary = true) { ordering = false }
        }
    }
    BottomSheet(Unit.takeIf { counting }, { "File formats" }, { counting = false }) { FormatsSheet() }
}

private val dims = listOf<Pair<String, (FormatCounts) -> List<at.linuxio.predatarr.data.gen.FacetCount>>>(
    "Video codec" to { it.videoCodec }, "HDR" to { it.hdr }, "Resolution" to { it.resolution }, "Audio codec" to { it.audioCodec }, "Container" to { it.container },
)

/** How many files use each codec, resolution and container. */
@Composable
private fun FormatsSheet() = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(14.dp)) {
    val loaded = rememberLoaded<LibraryFormats>("formats", Topic.LIBRARY) { get("library/formats") }
    var instance by remember { mutableStateOf<Long?>(null) }
    Await(loaded) { all ->
        val shown = all.instances.firstOrNull { it.instanceId == instance } ?: all.total
        Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
            if (all.instances.size > 1) Choice("Where", listOf<Pair<Long?, String>>(null to "All") + all.instances.map { it.instanceId to it.instanceName.orEmpty() }, instance) { instance = it }
            Muted("${count(shown.files, "file")} whose format is known.")
            for ((name, of) in dims) if (of(shown).isNotEmpty()) Card(title = name) {
                for (c in of(shown)) Meter(c.value, c.count, shown.files, text = number(c.count))
            }
        }
    }
}

@Composable
private fun Tile(title: Title) {
    val shell = shell
    Column(Modifier.tap(Shapes.radius) { shell.go(Page.OneTitle(title.id)) }.padding(4.dp), Arrangement.spacedBy(4.dp)) {
        Box {
            Poster(shell.api.poster(title), 130.dp, Modifier.fillMaxWidth().aspectRatio(2f / 3), mediaIcon(title.media))
            if (title.wantedCount > title.fileCount) Box(Modifier.align(Alignment.TopEnd).padding(6.dp)) { MoodTag(if (title.media == "movie") "Missing" else "${title.fileCount}/${title.wantedCount}", Mood.WARN) }
        }
        Text(title.title, color = look.text, style = Type.small.strong(), maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(parts(title.year?.toString()), color = look.muted, style = Type.small, maxLines = 1)
    }
}

/** What a page shows is read again from the instance once it is older than this many seconds. */
private const val STALE = 600

@Composable
fun TitlePage(id: Long) {
    val shell = shell
    val context = LocalContext.current
    val loaded = rememberLoaded<TitleDetail>("title $id", Topic.LIBRARY, Topic.ITEMS) { get("library/$id") }
    val title = loaded.value
    LaunchedEffect(id, title != null) {
        if (title == null || (title.freshAt ?: 0) > System.currentTimeMillis() / 1000 - STALE) return@LaunchedEffect
        try { shell.api.order("library/$id/refresh"); delay(4000); loaded.again() } catch (_: IOException) { }
    }
    SubPage(title?.let { appOf(it.instanceKind.ifEmpty { null }, it.media).title.upper() }.orEmpty(), {
        IconButton(Icons.Refresh, "Read it again") { shell.run { shell.api.order("library/$id/refresh"); shell.say("It is read again from ${title?.instanceName ?: "the instance"}."); delay(4000); loaded.again() } }
        if (title?.arrUrl != null) IconButton(Icons.Outside, "Open in ${title.arrName}") { shell.web(context, title.arrUrl) }
    }) {
        Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { TitleCards(it) } }
    }
}

private val TitleDetail.arrName get() = app(instanceKind)
private val ratings = mapOf("imdb" to "IMDb", "tmdb" to "TMDb", "metacritic" to "Metacritic", "rottenTomatoes" to "Rotten Tomatoes", "trakt" to "Trakt", "sonarr" to "Rating")
private fun wrong(status: String?) = status == "violation" || status == "missing"

@Composable
private fun TitleCards(title: TitleDetail) {
    val shell = shell
    val context = LocalContext.current
    val now = now
    val movie = title.media == "movie"
    title.images["fanart"]?.let { Poster(shell.api.url("library/${title.id}/images/fanart", "v" to it), 640.dp, Modifier.fillMaxWidth().aspectRatio(16f / 9), mediaIcon(title.media)) }
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Poster(shell.api.poster(title), 110.dp, Modifier.size(110.dp, 164.dp), mediaIcon(title.media))
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Text(title.title, color = look.text, style = Type.title)
                Muted(parts(title.year?.toString(), title.runtime?.takeIf { it > 0 }?.let { "$it min" }, title.certification, title.studio, title.status?.let { states.of(it) }))
                if (movie && title.itemStatus != null) MoodTag(STATUS.of(title.itemStatus), mood(title.itemStatus))
                else if (!movie) Tag("${title.fileCount} of ${title.wantedCount} ${appOf(title.instanceKind).items}")
            }
        }
        if (title.ratings.isNotEmpty()) Muted(parts(*title.ratings.map { "${ratings.of(it.source)} ${if (it.source == "metacritic") "%.0f".format(it.value) else if (it.source == "rottenTomatoes") "%.0f%%".format(it.value) else "%.1f".format(it.value)}" }.toTypedArray()))
        if (title.genres.isNotEmpty()) ChipLine(inset = 0.dp) { for (g in title.genres) Chip(g, false) { shell.place = 0; shell.shelf = ShelfView(genre = g); shell.go(Page.Library) } }
        if (!title.overview.isNullOrBlank()) Overview(title.overview)
    }
    Card(spacing = 0.dp) {
        if (movie && title.itemId != null) {
            NavRow("What the target asks for", STATUS.of(title.itemStatus), Icons.Aim) { shell.go(Page.OneItem(title.itemId)) }
            if (wrong(title.itemStatus)) NavRow("Hunt now", "Search for a better file, within the limits", Icons.Hunt, arrow = false) { shell.act("hunt", listOf(title.itemId)) }
        }
        NavRow("Search releases", "Ask every indexer yourself", Icons.Search) { shell.go(Page.FindRelease(if (movie && title.year != null) "${title.title} ${title.year}" else title.title, if (!isMain(title.instanceKind)) "search" else if (movie) "movie" else "tv")) }
        if (title.collection != null) NavRow(title.collection, "The other films of its series", Icons.Film) { shell.go(Page.FilmSeries(title.collection)) }
    }
    if (movie) for (file in title.files) Card(spacing = 2.dp, title = "The file") { FileFacts(file) }
    if (movie && title.files.isEmpty()) Muted(if (title.monitored) "${title.arrName} has no file for this movie yet." else "There is no file, and ${title.arrName} does not look for one.", Modifier.padding(horizontal = 6.dp))
    if (!movie) Seasons(title)
    if (isMain(title.instanceKind)) Dubs(title)
    Card(spacing = 2.dp, title = "In ${title.instanceName}") {
        Fact("Monitored", if (title.monitored) "Yes" else "No")
        FactIf("Quality profile", title.qualityProfile?.name)
        if (title.targets.isEmpty()) Fact("Target", "None") { shell.go(Page.OneInstance(title.instanceId)) }
        for (t in title.targets) Fact("Target", t.name) { shell.go(Page.OneTarget(t.id)) }
        FactIf("Tags", title.tags.joinToString(", ") { it.name })
        FactIf("Kind of series", title.seriesType)
        FactIf("Next episode", title.nextAiring?.let(::moment))
        FactIf("First aired", title.firstAired?.let(::day)); FactIf("Last aired", title.lastAired?.let(::day))
        FactIf("In cinemas", title.inCinemas?.let(::day)); FactIf("Digital release", title.digitalRelease?.let(::day)); FactIf("On disc", title.physicalRelease?.let(::day))
        FactIf("Added", title.addedAt?.let(::day))
        FactIf("Original title", title.originalTitle?.takeIf { it != title.title })
        FactIf("Also known as", title.alternateTitles.joinToString(", "))
        FactIf("Folder", title.path)
        if (title.sizeOnDisk > 0) Fact("Size on disk", size(title.sizeOnDisk))
        FactIf("Read", title.freshAt?.let { ago(it, now) })
    }
    if (!isWorks(title.instanceKind)) Card(title = "Original language") { OriginalLanguage("library/${title.id}", title.originalLanguage, title.originalOverride, !movie) }
    val links = listOfNotNull(
        title.imdbId?.let { "IMDb" to "https://www.imdb.com/title/$it/" }, title.tmdbId?.let { "TMDb" to "https://www.themoviedb.org/${if (movie) "movie" else "tv"}/$it" },
        title.tvdbId?.let { "TheTVDB" to "https://thetvdb.com/?tab=series&id=$it" }, title.youtubeTrailerId?.let { "Trailer" to "https://www.youtube.com/watch?v=$it" }, title.website?.takeIf { it.startsWith("http") }?.let { "Website" to it },
    )
    if (links.isNotEmpty()) ChipLine(inset = 0.dp) { for ((name, to) in links) Chip(name, false, Icons.Outside) { shell.web(context, to) } }
}

@Composable
private fun FileFacts(f: LibraryFile) {
    Fact("Quality", f.quality)
    FactIf("Video", parts(f.videoCodec, f.mediaResolution, f.videoDynamicRange, f.videoBitDepth?.takeIf { it > 0 }?.let { "$it bit" }))
    FactIf("Audio", parts(f.audioCodec, f.audioChannels?.takeIf { it > 0 }?.let { "%.1f".format(it) }, languages(f.audioLanguages)))
    FactIf("Subtitles", languages(f.subtitles))
    FactIf("Languages", f.languages.joinToString(", "))
    FactIf("Runs", f.runTime)
    FactIf("Release group", f.releaseGroup)
    FactIf("Release", f.sceneName)
    FactIf("Edition", f.edition)
    FactIf("Custom format score", f.customFormatScore?.toString())
    FactIf("Cutoff", f.cutoffNotMet?.let { if (it) "Not met, an upgrade is allowed" else "Met" })
    Fact("Name", f.relativePath)
    Fact("Size", size(f.size))
    FactIf("Added", f.dateAdded?.let(::day))
}

private val dubStates = mapOf(
    "marked_available" to (Mood.GOOD to "Marked as there"), "on_disk" to (Mood.GOOD to "On disk"), "seen" to (Mood.GOOD to "Release seen"),
    "marked_none" to (Mood.BAD to "Marked as not there"), "none_found" to (Mood.WARN to "None found"), "unknown" to (Mood.QUIET to "Not known yet"),
)

/** Which languages the title can be had in, and what a person says about it. */
@Composable
private fun Dubs(title: TitleDetail) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<DubReport>("dubs ${title.id}", Topic.LIBRARY) { get("library/${title.id}/dubs") }
    val report = loaded.value?.takeIf { it.mode != "off" } ?: return
    val scopes = report.scopes.filter { it.languages.isNotEmpty() }
    var asked by remember { mutableStateOf<Triple<Long, String, String>?>(null) }
    if (scopes.isEmpty()) return
    Card(spacing = 4.dp, title = "Audio languages") {
        Muted("A language counts as not there once searches on ${report.searchDays} days brought no release in it${if (report.mode == "log") ". For now this only warns" else ""}.")
        for (s in scopes) {
            val name = if (s.season < 0) "Whole title" else if (s.season == 0L) "Specials" else "Season ${s.season}"
            Muted(parts(name, if (s.searchDays > 0) "searched on ${count(s.searchDays, "day")}, last ${s.lastSearchAt?.let { ago(it, now) } ?: "never"}" else "not searched yet"), Modifier.padding(top = 6.dp))
            for (l in s.languages) NavRow(l.name, l.release, arrow = false, trailing = { dubStates[l.state]?.let { (mood, text) -> MoodTag(text, mood) } }) { asked = Triple(s.season, l.lang, l.name) }
        }
    }
    fun mark(available: Boolean?) = asked?.let { (season, lang) ->
        asked = null
        shell.run { loaded.value = shell.api.send<DubMark, DubReport>("PUT", "library/${title.id}/dubs", DubMark(available = available, lang = lang, season = season.takeIf { it >= 0 })) }
    }
    asked?.let { (_, _, name) ->
        DeedSheet(name, { asked = null }, listOf(
            Deed(Icons.Search, "Go by what is found", "What searches and files say") { mark(null) },
            Deed(Icons.Check, "It is there", "Releases in $name exist") { mark(true) },
            Deed(Icons.Close, "It is not there", "Nobody made one in $name") { mark(false) },
        ))
    }
}

/** Some lines of it, and all of them after a tap. */
@Composable
private fun Overview(text: String) {
    var all by rememberSaveable { mutableStateOf(false) }
    Text(text, Modifier.tap(Shapes.small, label = if (all) "Show less" else "Show all") { all = !all }, look.muted, Type.muted, maxLines = if (all) Int.MAX_VALUE else 4, overflow = TextOverflow.Ellipsis)
}

@Composable
private fun Seasons(title: TitleDetail) {
    val shell = shell
    val now = now
    var open by rememberSaveable { mutableStateOf(title.seasons.maxOfOrNull { it.number }?.takeIf { title.seasons.size == 1 }) }
    val files = remember(title) { title.files.associateBy { it.id } }
    if (title.seasons.isEmpty()) return Muted("${title.arrName} has listed no ${appOf(title.instanceKind).items} for this ${appOf(title.instanceKind).title} yet.", Modifier.padding(horizontal = 6.dp))
    val app = appOf(title.instanceKind)
    val works = isWorks(title.instanceKind)
    Card(spacing = 0.dp, title = if (works) app.items.upper() else "Seasons", action = "Hunt all".takeIf { title.episodes.any { it.wrong } }, onAction = { shell.huntSeason(title, null) }) {
        for (season in title.seasons.sortedByDescending { it.number }) {
            val episodes = title.episodes.filter { it.season == season.number }
            val wrong = episodes.count { it.wrong }
            NavRow(
                if (works) "All ${app.items}" else season(season.number),
                parts("${season.fileCount} of ${season.episodeCount} ${app.items}", if (season.sizeOnDisk > 0) size(season.sizeOnDisk) else null, if (wrong > 0) "$wrong to fix" else null, if (season.monitored) null else "not monitored"),
                hintColor = if (wrong > 0) look.warn else look.muted, trailing = { Pic(if (open == season.number) Icons.Up else Icons.Down, look.muted, 18.dp) },
            ) { open = if (open == season.number) null else season.number }
            if (open == season.number) {
                val odd = if (season.number == 0 || works) emptyMap() else oddities(episodes.mapNotNull { it.fileId }.distinct().mapNotNull { files[it] })
                for (episode in episodes.sortedWith(compareByDescending<Episode> { it.episode }.thenByDescending { it.airDate ?: Long.MAX_VALUE })) EpisodeRow(title.instanceKind, episode, files[episode.fileId], odd[episode.fileId], now)
                if (wrong > 0 && !works) Button("Hunt this season", Modifier.fillMaxWidth().padding(vertical = 8.dp), Icons.Hunt) { shell.huntSeason(title, season.number) }
            }
        }
    }
}

private val Episode.wrong get() = wrong(status)

/** ISO 639-2 has two codes for these languages: MKV files tend to one, MP4 files to the other. */
private val twins = "alb sqi arm hye baq eus bur mya chi zho cze ces dut nld fre fra geo kat ger deu gre ell ice isl mac mkd mao mri may msa per fas rum ron slo slk tib bod wel cym".split(" ").chunked(2).associate { it[0] to it[1] }
private fun spoken(text: String?): String {
    val codes = text.orEmpty().lowercase().split("/").map { it.trim() }.filter { it.isNotEmpty() }.map { twins[it] ?: it }
    return if ("und" in codes || "unknown" in codes) "" else codes.distinct().sorted().joinToString("/")
}

/** The files of one season that differ from what at least three quarters of it share. What is unknown is neither a difference nor a vote. */
internal fun oddities(files: List<LibraryFile>): Map<Long, List<String>> {
    val out = mutableMapOf<Long, MutableList<String>>()
    val fields = listOf<Triple<String, (LibraryFile) -> String, (LibraryFile) -> String>>(
        Triple("quality", { it.quality }, { f -> f.quality.trim().lowercase().takeIf { it != "unknown" }.orEmpty() }),
        Triple("release group", { it.releaseGroup.orEmpty() }, { it.releaseGroup.orEmpty().trim().lowercase() }), Triple("audio", { it.audioLanguages.orEmpty() }, { spoken(it.audioLanguages) }),
    )
    for ((what, show, key) in fields) {
        val alike = files.groupBy(key).filterKeys { it.isNotEmpty() }
        val known = alike.values.sumOf { it.size }
        val usual = alike.values.firstOrNull { it.size >= known * 0.75 }?.takeIf { known >= 4 } ?: continue
        for (group in alike.values) if (group !== usual) for (f in group) out.getOrPut(f.id) { mutableListOf() } += "$what ${show(f)}, not ${show(usual.first())}"
    }
    return out
}

@Composable
private fun EpisodeRow(kind: String, episode: Episode, file: LibraryFile?, odd: List<String>?, now: Long) {
    val shell = shell
    var facts by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).tap { if (file != null) facts = true else shell.go(Page.OneItem(episode.itemId)) }.padding(start = 8.dp, top = 4.dp, bottom = 4.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Lines(
            if (kind == "sonarr") "${episode.episode}. ${episode.title ?: "Episode ${episode.episode}"}" else episode.title ?: "Without a title",
            parts(episode.airDate?.let { if (it > now) "${if (kind == "sonarr") "airs" else "comes out"} ${day(it)}" else day(it) } ?: "no date yet", episode.quality, file?.let { size(it.size) }, if (episode.monitored) null else "not monitored"), odd?.let { "Unlike the season: ${it.joinToString("; ")}" },
        )
        if (episode.status != null && (episode.airDate ?: 0) <= now) MoodTag(STATUS.of(episode.status), mood(episode.status))
    }
    BottomSheet(file.takeIf { facts }, { if (kind == "sonarr") "${episode.season}x${"%02d".format(episode.episode)}" else episode.title.orEmpty() }, { facts = false }) { f ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(2.dp)) {
            FileFacts(f)
            Button("What the target asks for", Modifier.fillMaxWidth().padding(top = 12.dp), Icons.Aim) { facts = false; shell.go(Page.OneItem(episode.itemId)) }
        }
    }
}

private fun Shell.huntSeason(title: TitleDetail, season: Int?) = huntSeries(title.instanceId, title.arrId, season)

/** Asks first what it would cost: a season is one search, however many of its episodes need one. */
fun Shell.huntSeries(instance: Long, series: Long, season: Int?) = run {
    val ask = GroupHunt(instance, series, season)
    val plan = api.post<GroupHunt, GroupHunted>("items/group-hunt", ask.copy(dryRun = true))
    val kind = api.get<Instance>("instances/$instance").kind
    val name = appOf(kind).item
    if (plan.items == 0) return@run say("There is nothing to hunt for.")
    question = Question("Hunt ${if (season == null) (if (isWorks(kind)) "every $name" else "every season") else if (season == 0) "the specials" else "season $season"}?", "${count(plan.items, name)} ${if (plan.items == 1) "needs" else "need"} a better file. That takes ${count(plan.searches, "search", "searches")} of your limit.", "Hunt") {
        run {
            val done = api.post<GroupHunt, GroupHunted>("items/group-hunt", ask)
            app.live.bump(Topic.ITEMS, Topic.LIBRARY)
            say("${count(done.queued, name)} queued to be searched.")
        }
    }
}
