package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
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
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.Title
import at.linuxio.predatarr.data.TitleDetail
import at.linuxio.predatarr.data.Topic
import kotlinx.coroutines.delay
import okhttp3.HttpUrl

/** What the library shows. [now] is set for whoever came to search. */
data class ShelfView(val media: String? = null, val gaps: Boolean = false, val instance: Long? = null, val q: String = "", val sort: String = "title", val now: Boolean = false)

private val sorts = listOf("title" to "Title", "-added" to "Added last", "-released" to "Newest", "-rating" to "Best rated", "-size" to "Largest")

fun Api.poster(title: Title) = poster(title.id, title.images)
fun Api.poster(title: TitleDetail) = poster(title.id, title.images)
private fun Api.poster(id: Long, images: Map<String, String>): HttpUrl? = images["poster"]?.let { url("library/$id/images/poster", "v" to it) }

@Composable
fun LibraryPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val view = shell.shelf
    var ordering by remember { mutableStateOf(false) }
    MainBar("Library")
    SearchBar(view.q, "Search the library", now = view.now) { shell.shelf = view.copy(q = it, now = false) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        val set = view.sort != "title" || view.instance != null
        Chip(sorts.first { it.first == view.sort }.second, set, Icons.Sort) { ordering = true }
        Chip("Movies", view.media == "movie", Icons.Film) { shell.shelf = view.copy(media = if (view.media == "movie") null else "movie") }
        Chip("Series", view.media == "series", Icons.Tv) { shell.shelf = view.copy(media = if (view.media == "series") null else "series") }
        Chip("Files missing", view.gaps) { shell.shelf = view.copy(gaps = !view.gaps) }
    }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (view.q != q) { delay(300); q = view.q } }
    val asked = view.copy(q = q, now = false)
    val list = rememberPaged<Title>("shelf $asked", Topic.LIBRARY, id = { it.id }) { after ->
        val from = after?.toInt() ?: 0
        val page = get<Shelf>("library", "media" to asked.media, "files" to "missing".takeIf { asked.gaps }, "instance" to asked.instance, "q" to asked.q, "sort" to asked.sort, "offset" to from, "limit" to 60)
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
        else Empty(Icons.Library, "Nothing here", "Movies and series of your instances show up here after their first sync.")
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
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    BottomSheet(view.takeIf { ordering }, { "Order" }, { ordering = false }) { set ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
            Choice("Order", sorts, set.sort) { shell.shelf = set.copy(sort = it) }
            if (instances.size > 1) Choice("Where", listOf(null to "All") + instances.map { it.id to it.name }, set.instance) { shell.shelf = set.copy(instance = it) }
            Button("Show", Modifier.fillMaxWidth(), primary = true) { ordering = false }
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

@Composable
fun TitlePage(id: Long) {
    val shell = shell
    val context = LocalContext.current
    val loaded = rememberLoaded<TitleDetail>("title $id", Topic.LIBRARY, Topic.ITEMS) { get("library/$id") }
    val title = loaded.value
    SubPage(if (title?.media == "movie") "Movie" else if (title != null) "Series" else "", { IconButton(Icons.Outside, "Open in the web interface") { shell.site(context, "/library/$id") } }) {
        Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { TitleCards(it) } }
    }
}

@Composable
private fun TitleCards(title: TitleDetail) {
    val shell = shell
    val movie = title.media == "movie"
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Poster(shell.api.poster(title), 110.dp, Modifier.size(110.dp, 164.dp), mediaIcon(title.media))
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Text(title.title, color = look.text, style = Type.title)
                Muted(parts(title.year?.toString(), title.runtime?.takeIf { it > 0 }?.let { "$it min" }, title.genres.take(3).joinToString(", ")))
                if (movie && title.itemStatus != null) MoodTag(STATUS.of(title.itemStatus), mood(title.itemStatus))
                else if (!movie) Tag("${title.fileCount} of ${title.wantedCount} episodes")
            }
        }
        if (!title.overview.isNullOrBlank()) Overview(title.overview)
    }
    if (movie && title.itemId != null) Card(spacing = 0.dp) { NavRow("What the target asks for", STATUS.of(title.itemStatus), Icons.Hunt) { shell.go(Page.OneItem(title.itemId)) } }
    for (file in if (movie) title.files else emptyList()) Card(spacing = 2.dp, title = "The file") {
        Fact("Quality", parts(file.quality, file.videoCodec, file.audioCodec))
        FactIf("Audio", languages(file.audioLanguages))
        FactIf("Subtitles", languages(file.subtitles))
        Fact("Name", file.relativePath)
        Fact("Size", size(file.size))
    }
    if (!movie) Seasons(title)
    Card(spacing = 2.dp, title = "In ${title.instanceName}") {
        Fact("Monitored", if (title.monitored) "Yes" else "No")
        FactIf("Quality profile", title.qualityProfile?.name)
        FactIf("Target", title.targets.joinToString(", ") { it.name })
        FactIf("Original language", title.originalLanguage?.let(::language))
        FactIf("Next episode", title.nextAiring?.let(::day))
        FactIf("Studio", title.studio)
        FactIf("Rating", title.ratings.firstOrNull()?.let { "${"%.1f".format(it.value)} (${it.source})" })
        if (title.sizeOnDisk > 0) Fact("Size on disk", size(title.sizeOnDisk))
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
    if (title.seasons.isEmpty()) return
    Card(spacing = 0.dp, title = "Seasons", action = "Hunt all".takeIf { title.episodes.any { it.wrong } }, onAction = { shell.huntSeason(title, null) }) {
        for (season in title.seasons.sortedByDescending { it.number }) {
            val episodes = title.episodes.filter { it.season == season.number }
            val wrong = episodes.count { it.wrong }
            NavRow(
                if (season.number == 0) "Specials" else "Season ${season.number}",
                parts("${season.fileCount} of ${season.episodeCount} episodes", if (wrong > 0) "$wrong to fix" else null, if (season.monitored) null else "not monitored"),
                hintColor = if (wrong > 0) look.warn else look.muted, trailing = { Pic(if (open == season.number) Icons.Up else Icons.Down, look.muted, 18.dp) },
            ) { open = if (open == season.number) null else season.number }
            if (open == season.number) {
                for (episode in episodes.sortedByDescending { it.episode }) EpisodeRow(episode, now)
                if (wrong > 0) Button("Hunt this season", Modifier.fillMaxWidth().padding(vertical = 8.dp), Icons.Hunt) { shell.huntSeason(title, season.number) }
            }
        }
    }
}

private val Episode.wrong get() = status == "violation" || status == "missing"

@Composable
private fun EpisodeRow(episode: Episode, now: Long) {
    val shell = shell
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).tap { shell.go(Page.OneItem(episode.itemId)) }.padding(start = 8.dp, top = 4.dp, bottom = 4.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Lines("${episode.episode}. ${episode.title ?: "Episode ${episode.episode}"}", parts(episode.airDate?.let { if (it > now) "airs ${day(it)}" else day(it) }, episode.quality))
        if (episode.status != null && (episode.airDate ?: 0) <= now) MoodTag(STATUS.of(episode.status), mood(episode.status))
    }
}

/** Asks first what it would cost: a season is one search, however many of its episodes need one. */
private fun Shell.huntSeason(title: TitleDetail, season: Int?) = run {
    val ask = GroupHunt(title.instanceId, title.arrId, season)
    val plan = api.post<GroupHunt, GroupHunted>("items/group-hunt", ask.copy(dryRun = true))
    if (plan.items == 0) return@run say("There is nothing to hunt for.")
    question = Question("Hunt ${if (season == null) "every season" else if (season == 0) "the specials" else "season $season"}?", "${count(plan.items, "episode")} ${if (plan.items == 1) "needs" else "need"} a better file. That takes ${count(plan.searches, "search", "searches")} of your limit.", "Hunt") {
        run {
            val done = api.post<GroupHunt, GroupHunted>("items/group-hunt", ask)
            app.live.bump(Topic.ITEMS, Topic.LIBRARY)
            say("${count(done.queued, "episode")} queued to be searched.")
        }
    }
}
