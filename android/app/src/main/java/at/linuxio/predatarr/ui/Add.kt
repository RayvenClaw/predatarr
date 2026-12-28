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
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Added
import at.linuxio.predatarr.data.Found
import at.linuxio.predatarr.data.Hit
import at.linuxio.predatarr.data.Lookup
import at.linuxio.predatarr.data.NewTitle
import at.linuxio.predatarr.data.Options
import at.linuxio.predatarr.data.ReleasesQuery
import at.linuxio.predatarr.data.SearchFor
import at.linuxio.predatarr.data.SearchId
import at.linuxio.predatarr.data.SearchPage
import at.linuxio.predatarr.data.SearchStatus
import at.linuxio.predatarr.data.Send
import at.linuxio.predatarr.data.SendTargets
import at.linuxio.predatarr.data.Sent
import at.linuxio.predatarr.data.Target
import at.linuxio.predatarr.data.Topic
import kotlinx.coroutines.delay

/** What the plus sign offers. */
@Composable
fun AddSheet() {
    val shell = shell
    fun go(page: Page) {
        shell.adding = false
        shell.go(page)
    }
    BottomSheet(Unit.takeIf { shell.adding }, { "Add" }, { shell.adding = false }) {
        Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(10.dp)) {
            Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
                AddTile(Icons.Film, "Movie", "To Radarr", Modifier.weight(1f)) { go(Page.FindTitle("movie")) }
                AddTile(Icons.Tv, "Series", "To Sonarr", Modifier.weight(1f)) { go(Page.FindTitle("series")) }
            }
            Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
                AddTile(Icons.Search, "Release", "Search the indexers yourself", Modifier.weight(1f)) { go(Page.FindRelease) }
                AddTile(Icons.Calendar, "Upcoming", "Titles predatarr has found", Modifier.weight(1f)) { go(Page.Upcoming) }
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
                    if (!here) shell.go(Page.AddTitle(found)) else if (id != null) shell.go(Page.OneTitle(id)) else shell.say("It is there already, and shows up in the library after the next sync.")
                }) {
                    Poster(found.poster?.let { shell.api.url("lookup/cover", "u" to it) }, 44.dp, posterSize, mediaIcon(kind))
                    Lines(found.title, parts(found.year?.toString(), found.seasons?.let { count(it, "season") }), found.overview)
                    if (here) MoodTag("In library", Mood.GOOD) else Pic(Icons.Plus, look.accentText)
                }
            }
        }
    }
}

private val monitors = listOf("all" to "All episodes", "future" to "Future ones", "firstSeason" to "First season", "latestSeason" to "Latest season", "none" to "None")
private val availabilities = listOf("released" to "Released", "inCinemas" to "In cinemas", "announced" to "Announced")
private val seriesTypes = listOf("standard" to "Standard", "anime" to "Anime", "daily" to "Daily")

@Composable
fun AddTitlePage(found: Found) {
    val shell = shell
    val here = spot
    val movie = found.kind == "movie"
    val open = found.instances.filter { it.arrId == null }
    var instance by rememberSaveable { mutableStateOf(open.firstOrNull()?.instanceId ?: 0) }
    var profile by rememberSaveable(instance) { mutableStateOf<Long?>(null) }
    var folder by rememberSaveable(instance) { mutableStateOf<String?>(null) }
    var monitor by rememberSaveable { mutableStateOf("all") }
    var availability by rememberSaveable { mutableStateOf("released") }
    var type by rememberSaveable { mutableStateOf("standard") }
    var search by rememberSaveable { mutableStateOf(true) }
    val options = rememberLoaded<Options>("options $instance") { get("discovery/${if (movie) "radarr" else "sonarr"}/$instance/options") }
    SubPage(if (movie) "Add a movie" else "Add a series") {
        Card {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Poster(found.poster?.let { shell.api.url("lookup/cover", "u" to it) }, 88.dp, Modifier.size(88.dp, 130.dp), mediaIcon(found.kind))
                Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                    Text(found.title, color = look.text, style = Type.title)
                    Muted(parts(found.year?.toString(), found.seasons?.let { count(it, "season") }))
                }
            }
            if (!found.overview.isNullOrBlank()) Text(found.overview, color = look.muted, style = Type.muted, maxLines = 5, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
        if (open.size > 1) Choice("To", open.map { it.instanceId to it.name }, instance) { instance = it }
        Await(options) { set ->
            val quality = profile ?: set.qualityProfiles.firstOrNull()?.id
            val root = folder ?: set.rootFolders.firstOrNull()
            Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Choice("Quality profile", set.qualityProfiles.map { it.id to it.name }, quality) { profile = it }
                if (set.rootFolders.size > 1) Choice("Folder", set.rootFolders.map { it to it }, root) { folder = it }
                if (movie) Choice("Search for it once it is", availabilities, availability) { availability = it }
                else {
                    Choice("Watch for", monitors, monitor) { monitor = it }
                    Choice("Kind of series", seriesTypes, type) { type = it }
                }
                Card { Toggle("Search at once", search, hint = "Otherwise it waits for new releases") { search = it } }
                Button("Add", Modifier.fillMaxWidth(), Icons.Plus, primary = true, enabled = quality != null && root != null && !shell.busy) {
                    shell.run {
                        val done = shell.api.post<NewTitle, Added>(
                            "lookup/add",
                            NewTitle(instance, quality!!, root!!, monitor.takeUnless { movie }, availability.takeIf { movie }, type.takeUnless { movie }, search, found.tmdbId.takeIf { movie }, found.tvdbId.takeUnless { movie }),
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

// ---- a release ----

private val orders = listOf("published" to "Newest", "size" to "Largest", "grabs" to "Most grabbed")

@Composable
fun FindReleasePage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var typed by rememberSaveable { mutableStateOf("") }
    var search by rememberSaveable { mutableStateOf<String?>(null) }
    var sort by rememberSaveable { mutableStateOf("published") }
    var opened by remember { mutableStateOf<Hit?>(null) }
    TopBar("Find a release", { shell.back() })
    SearchBar(typed, "Name of the release", now = true, onDone = {
        if (typed.isNotBlank()) shell.run { search = shell.api.post<SearchFor, SearchId>("search", SearchFor(typed.trim())).id }
    }) { typed = it }
    val id = search ?: return@Column Empty(Icons.Search, "Search your indexers", "Predatarr asks all of them, and you choose what to download. It counts toward their limits.")
    val status = rememberLoaded<SearchStatus>("search $id") { get("search/$id") }
    val running = status.value?.state == "running"
    LaunchedEffect(running) { while (running) { delay(1000); status.again() } }
    ChipLine(Modifier.padding(vertical = 8.dp)) { for ((code, word) in orders) Chip(word, sort == code) { sort = code } }
    val failed = status.value?.indexers.orEmpty().filter { it.state == "failed" }
    Muted(
        parts(if (running) "Searching…" else null, status.value?.let { count(it.total, "release") }, if (failed.isNotEmpty()) "no answer from ${failed.joinToString(", ") { it.name }}" else null),
        Modifier.padding(horizontal = 18.dp),
    )
    val list = rememberPaged<Hit>("hits $id $sort", id = { it.id }) { after ->
        val from = after?.toInt() ?: 0
        val page = post<ReleasesQuery, SearchPage>("search/$id/releases", ReleasesQuery(50, from, sort, "desc"))
        Chunk(page.releases, (from + page.releases.size).takeIf { page.releases.isNotEmpty() && it < page.matched }?.toString(), page.matched)
    }
    LaunchedEffect(status.value?.total, running) { list.paged.again() }
    LongList(list, { it.id }, { if (!running) Empty(Icons.Search, "Nothing found", "No indexer has a release with these words.") }, Modifier.weight(1f)) { hit, first, last ->
        CardRow(first, last, onClick = { opened = hit }) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(hit.title, color = look.text, style = Type.muted.strong(), maxLines = 3)
                Text(parts(size(hit.size), hit.indexer, hit.published?.let { ago(it, now) }, hit.seeders?.let { count(it, "seeder") }), color = look.muted, style = Type.small)
            }
            if (hit.passworded == true) MoodTag("Password", Mood.WARN)
        }
    }
    SendSheet(opened) { opened = null }
}

/** Only a release of Usenet has a file that predatarr can pass on. */
@Composable
private fun SendSheet(hit: Hit?, onClose: () -> Unit) = BottomSheet(hit, { "Release" }, onClose) { shown ->
    val shell = shell
    val token = shown.download?.substringBefore('?')?.substringAfterLast('/')?.takeIf { it.isNotEmpty() && shown.protocol == "usenet" }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
        Text(shown.title, color = look.text, style = Type.row)
        Muted(parts(size(shown.size), shown.indexer, shown.grabs?.let { "grabbed ${count(it, "time")}" }))
        if (token == null) return@Column Notice("Only releases from Usenet can be sent on. Torrents go through Sonarr or Radarr.", Icons.Info)
        val targets = rememberLoaded<SendTargets>("targets") { get("send-targets") }
        fun send(kind: String, id: Long, name: String) {
            onClose()
            shell.run {
                val sent = shell.api.post<Send, Sent>("search/send", Send(shown.indexerId, token, Target(kind, id)))
                shell.say(if (sent.ok && sent.approved != false) "Sent to $name." else parts(sent.message, sent.rejections.joinToString(", ")).ifEmpty { "$name did not take it." })
                shell.app.live.bump(Topic.QUEUE)
            }
        }
        Await(targets) { all ->
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (all.clients.isEmpty() && all.arrs.isEmpty()) Notice("There is no download client to send it to. Connect one in the web interface.", Icons.Info)
                for (client in all.clients) Button("Download with ${client.name}", Modifier.fillMaxWidth(), Icons.Download, primary = true) { send("client", client.id, client.name) }
                for (arr in all.arrs) Button("Offer it to ${arr.name}", Modifier.fillMaxWidth(), Icons.Send) { send("arr", arr.id, arr.name) }
                if (all.arrs.isNotEmpty()) Muted("Sonarr and Radarr check it against the profile, and say no to what they would not take.")
            }
        }
    }
}
