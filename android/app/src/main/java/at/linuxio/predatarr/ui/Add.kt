package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Added
import at.linuxio.predatarr.data.Found
import at.linuxio.predatarr.data.Lookup
import at.linuxio.predatarr.data.NewTitle
import at.linuxio.predatarr.data.Options
import at.linuxio.predatarr.data.Settings
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.CollectionPreset
import at.linuxio.predatarr.data.gen.LookupSearchIn
import kotlinx.coroutines.delay

private val additions = listOf(
    Entry("Movie", "To Radarr", Icons.Film, page = Page.FindTitle("movie")), Entry("Series", "To Sonarr", Icons.Tv, page = Page.FindTitle("series")),
    Entry("Release", "Search the indexers yourself", Icons.Search, page = Page.FindRelease()), Entry("Upcoming", "Titles predatarr has found", Icons.Calendar, page = Page.Upcoming),
)

/** Whether the plus sign has anything to offer. */
val Settings.adds get() = additions.any { shows(it.page) }

/** What the plus sign offers. */
@Composable
fun AddSheet() {
    val shell = shell
    val settings = settings
    fun go(page: Page) {
        shell.adding = false
        shell.go(page)
    }
    BottomSheet(Unit.takeIf { shell.adding }, { "Add" }, { shell.adding = false }) {
        Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(10.dp)) {
            for (row in additions.filter { settings.shows(it.page) }.chunked(2)) Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
                for (one in row) AddTile(one.icon, one.name, one.hint, Modifier.weight(1f)) { go(one.page) }
            }
        }
    }
}

@Composable
private fun AddTile(icon: ImageVector, name: String, hint: String, modifier: Modifier, onClick: () -> Unit) = Column(modifier.fillMaxHeight().tap(Shapes.round, look.surface, onTap = onClick).padding(14.dp), Arrangement.spacedBy(2.dp)) {
    IconTile(icon)
    Text(name, Modifier.padding(top = 6.dp), look.text, style = Type.row.atMost(20.dp))
    Text(hint, color = look.muted, style = Type.small)
}

// ---- a movie or a series ----

@Composable
fun FindTitlePage(kind: String) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val movie = kind == "movie"
    var typed by rememberSaveable { mutableStateOf("") }
    var term by rememberSaveable { mutableStateOf("") }
    TopBar(if (movie) "Add a movie" else "Add a series", { shell.back() })
    SearchBar(typed, if (movie) "Name of the movie" else "Name of the series", now = true, onDone = { term = typed.trim() }) { typed = it }
    // one question when somebody has stopped typing, not one for every letter
    LaunchedEffect(typed) { delay(700); if (typed.trim().length > 2 || typed.isBlank()) term = typed.trim() }
    if (term.isEmpty()) return@Column Empty(mediaIcon(kind), if (movie) "Which movie?" else "Which series?", "Type its name. An id works as well, such as ${if (movie) "tmdb:603 or imdb:tt0133093" else "tvdb:81189"}.")
    val loaded = rememberLoaded<Lookup>("lookup $kind $term") { get("lookup", "term" to term, "kind" to kind) }
    Await(loaded, Modifier.weight(1f)) { answer ->
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(top = 12.dp, bottom = 24.dp)) {
            for (problem in answer.problems) Column(Modifier.padding(horizontal = Sizes.edge, vertical = 4.dp)) { Notice(SYNC_ERROR.of(problem.code), title = problem.name) }
            if (answer.results.isEmpty()) {
                if (answer.asked == 0) Empty(Icons.Server, "Nobody to ask", "There is no ${if (movie) "Radarr" else "Sonarr"} instance that is switched on.")
                else if (answer.problems.isEmpty()) Empty(Icons.Search, "Nothing found", "Is it spelled right? The original title often helps.")
            }
            answer.results.forEachIndexed { at, found ->
                val here = found.instances.isNotEmpty() && found.instances.all { it.arrId != null }
                CardRow(at == 0, at == answer.results.lastIndex, onClick = {
                    val id = found.instances.firstOrNull { it.libraryId != null }?.libraryId
                    if (here && id != null) shell.go(Page.OneTitle(id)) else shell.go(Page.AddTitle(found))
                }) {
                    Poster(found.poster?.let { shell.api.url("lookup/cover", "u" to it) }, 44.dp, posterSize, mediaIcon(kind))
                    Lines(found.title, parts(found.year?.toString(), found.seasons?.let { count(it, "season") }), found.overview)
                    if (here) MoodTag("In library", Mood.GOOD) else Pic(Icons.Plus, look.accentText)
                }
            }
        }
    }
}

/** What the manual search is asked for a title: with its id nothing else of the same name is found. */
internal fun Found.asked() = title + if (kind == "movie") tmdbId?.let { " {TmdbId:$it}" }.orEmpty() else tvdbId?.let { " {TvdbId:$it}" }.orEmpty()

private val monitors = listOf("all" to "All episodes", "future" to "Future ones", "firstSeason" to "First season", "latestSeason" to "Latest season", "none" to "None")
private val availabilities = listOf("released" to "Released", "inCinemas" to "In cinemas", "announced" to "Announced")
private val seriesTypes = listOf("standard" to "Standard", "anime" to "Anime", "daily" to "Daily")

@Composable
fun AddTitlePage(found: Found, presets: List<CollectionPreset> = emptyList()) {
    val shell = shell
    val here = spot
    val movie = found.kind == "movie"
    val open = found.instances.filter { it.arrId == null }
    var instance by rememberSaveable { mutableStateOf((open.firstOrNull { o -> presets.any { it.instanceId == o.instanceId } } ?: open.firstOrNull())?.instanceId ?: 0) }
    // how the other films of its series were added
    val preset = presets.firstOrNull { it.instanceId == instance }
    var profile by rememberSaveable(instance) { mutableStateOf<Long?>(null) }
    var folder by rememberSaveable(instance) { mutableStateOf<String?>(null) }
    var monitor by rememberSaveable { mutableStateOf("all") }
    var availability by rememberSaveable(instance) { mutableStateOf(preset?.minimumAvailability ?: "released") }
    var folders by rememberSaveable { mutableStateOf(true) }
    var type by rememberSaveable { mutableStateOf("standard") }
    var search by rememberSaveable { mutableStateOf(true) }
    val options = rememberLoaded<Options>("options $instance") { get("discovery/${if (movie) "radarr" else "sonarr"}/$instance/options") }
    SubPage(if (movie) "Add a movie" else "Add a series") {
        Card {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Poster(found.poster?.let { shell.api.url("lookup/cover", "u" to it) }, 88.dp, Modifier.size(88.dp, 130.dp), mediaIcon(found.kind))
                Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                    Text(found.title, color = look.text, style = Type.title)
                    Muted(parts(found.year?.toString(), found.seasons?.let { count(it, "season") }, found.runtime?.takeIf { it > 0 }?.let { "$it min" }, found.studio, found.status, found.rating?.takeIf { it > 0 }?.let { "rated ${"%.1f".format(it)}" }))
                    if (found.genres.isNotEmpty()) Muted(found.genres.joinToString(", "))
                }
            }
            if (!found.overview.isNullOrBlank()) Text(found.overview, color = look.muted, style = Type.muted, maxLines = 5, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
        Card(spacing = 0.dp) { NavRow("Find releases of it", "Search the indexers yourself", Icons.Search) { shell.go(Page.FindRelease(found.asked(), if (movie) "movie" else "tv")) } }
        for (had in found.instances.filter { it.arrId != null }) Card(spacing = 0.dp) {
            NavRow("${had.name} has it", "Search for it there now", Icons.Hunt, arrow = false) { shell.run { shell.api.tell("lookup/search", LookupSearchIn(had.arrId ?: 0, had.instanceId)); shell.say("The search has started. What it takes shows in the queue.") } }
        }
        if (open.size > 1) Choice("To", open.map { it.instanceId to it.name }, instance) { instance = it }
        if (open.isNotEmpty()) Await(options) { set ->
            val quality = profile ?: set.qualityProfiles.firstOrNull { it.id == preset?.qualityProfileId }?.id ?: set.qualityProfiles.firstOrNull()?.id
            val root = folder ?: set.rootFolders.firstOrNull { it.trimEnd('/', '\\') == preset?.rootFolder?.trimEnd('/', '\\') } ?: set.rootFolders.firstOrNull()
            Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Choice("Quality profile", set.qualityProfiles.map { it.id to it.name }, quality) { profile = it }
                if (set.rootFolders.size > 1) Choice("Folder", set.rootFolders.map { it to it }, root) { folder = it }
                if (movie) Choice("Search for it once it is", availabilities, availability) { availability = it }
                else {
                    Choice("Watch for", monitors, monitor) { monitor = it }
                    Choice("Kind of series", seriesTypes, type) { type = it }
                }
                if (!preset?.tags.isNullOrEmpty()) Muted("Tagged ${preset.tags.joinToString(", ")}, like the parts you have, so the same target judges it.")
                if (!movie) Card { Toggle("A folder for each season", folders) { folders = it } }
                Card { Toggle("Search at once", search, hint = "Otherwise it waits for new releases") { search = it } }
                Button("Add", Modifier.fillMaxWidth(), Icons.Plus, primary = true, enabled = quality != null && root != null && !shell.busy) {
                    shell.run {
                        val done = shell.api.post<NewTitle, Added>(
                            "lookup/add",
                            NewTitle(instance, quality!!, root!!, monitor.takeUnless { movie }, availability.takeIf { movie }, type.takeUnless { movie }, search, found.tmdbId.takeIf { movie }, found.tvdbId.takeUnless { movie }, folders.takeUnless { movie }, preset?.tags?.takeIf { it.isNotEmpty() }),
                        )
                        shell.app.live.bump(Topic.LIBRARY)
                        shell.say(if (done.added) "${found.title} was added." else "${found.title} was there already.")
                        shell.leave(here)
                    }
                }
            }
        }
    }
}
