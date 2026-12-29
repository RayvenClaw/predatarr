package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

// What belongs to videos: moments, how much room they take, and what is playing.

@Composable
fun MomentsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    TopBar("Moments", { shell.back() })
    MomentList(Modifier.weight(1f))
}

/** Every moment somebody saved, the newest first. */
@Composable
fun MomentList(modifier: Modifier = Modifier) = Column(modifier.fillMaxWidth()) {
    val shell = shell
    val now = now
    var q by rememberSaveable { mutableStateOf("") }
    var one by remember { mutableStateOf<ListedMoment?>(null) }
    var noting by remember { mutableStateOf<ListedMoment?>(null) }
    val loaded = rememberLoaded<List<ListedMoment>>("moments", Topic.NZBS) { get("moments") }
    SearchBar(q, "Search notes and names") { q = it }
    Await(loaded, Modifier.weight(1f)) { all ->
        val words = q.lowercase().split(' ').filter(String::isNotBlank)
        val found = all.filter { m -> "${m.note} ${m.name} ${m.video.orEmpty()}".lowercase().let { text -> words.all { it in text } } }
        if (all.isEmpty()) return@Await Empty(Icons.Pin, "No moments yet", "While you watch, tap the pin of the player to save the spot with a note. Only you see your moments.")
        if (found.isEmpty()) return@Await Empty(Icons.Search, "Nothing found", "No note and no name has these words.")
        LazyColumn(contentPadding = PaddingValues(top = 8.dp, bottom = 24.dp)) {
            itemsIndexed(found, { _, m -> m.id }) { at, m ->
                CardRow(at == 0, at == found.lastIndex, onHold = { one = m }, onClick = { shell.go(Page.Watch(Start.Moment(m.id))) }) {
                    Poster(m.posterVersion?.let { shell.api.url("nzb-library/${m.libraryId}/poster", "v" to it) }, 44.dp, posterSize, Icons.Pin)
                    Lines(m.note.ifEmpty { "No note" }, m.video?.substringAfterLast('/') ?: m.name, "${clock(m.atMs / 1000)} · ${ago(m.createdAt, now)}")
                    IconButton(Icons.More, "More about the moment at ${clock(m.atMs / 1000)}", tint = look.muted) { one = m }
                }
            }
        }
    }
    DeedSheet(
        one?.let { it.note.ifEmpty { "Moment at ${clock(it.atMs / 1000)}" } }, { one = null },
        one?.let { m ->
            listOf(
                Deed(Icons.Play, "Watch from here") { shell.go(Page.Watch(Start.Moment(m.id))) },
                Deed(Icons.Pencil, "Change the note") { noting = m },
                Deed(Icons.Trash, "Delete", danger = true) { shell.question = Question("Delete this moment?", "${clock(m.atMs / 1000)} in ${m.video?.substringAfterLast('/') ?: m.name}. The video stays in the library.", "Delete", danger = true) { shell.nzbs("Deleted.") { delete("moments/${m.id}") } } },
            )
        }.orEmpty(),
    )
    AskText(noting != null, "Change the note", "Note", noting?.note.orEmpty(), may = { it.length <= 200 }, onClose = { noting = null }) { note -> noting?.let { m -> shell.nzbs("Saved.") { change("PATCH", "moments/${m.id}", MomentNote(note)) } } }
}

// ---- what fills the disks ----

@Serializable private data class StorageView(val instance: Long? = null, val target: Long? = null, val quality: String? = null, val media: String? = null, val q: String = "", val sort: String = "size")

@Composable
fun StoragePage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    var view by rememberDraft { StorageView() }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { delay(300); q = view.q } }
    var head by remember { mutableStateOf<StorageOut?>(null) }
    var picking by remember { mutableStateOf<String?>(null) }
    val asked = view.copy(q = q)
    TopBar("Storage", { shell.back() })
    SearchBar(view.q, "Search titles") { view = view.copy(q = it) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        val sorts = listOf("size" to "Largest first", "rate" to "Most per hour", "extra" to "Furthest above usual")
        Chip(sorts.first { it.first == view.sort }.second, view.sort != "size", Icons.Sort) { view = view.copy(sort = sorts[(sorts.indexOfFirst { it.first == view.sort } + 1) % sorts.size].first) }
        Chip("Movies", view.media == "movie", Icons.Film) { view = view.copy(media = if (view.media == "movie") null else "movie") }
        Chip("Series", view.media == "series", Icons.Tv) { view = view.copy(media = if (view.media == "series") null else "series") }
        val named = head
        Chip(view.quality ?: "Quality", view.quality != null, more = true) { picking = "quality" }
        Chip(view.target?.let { t -> named?.targets?.firstOrNull { it.id == t }?.name } ?: "Target", view.target != null, more = true) { picking = "target" }
        if ((named?.instances?.size ?: 0) > 1 || view.instance != null) Chip(view.instance?.let { t -> named?.instances?.firstOrNull { it.id == t }?.name } ?: "Instance", view.instance != null, more = true) { picking = "instance" }
    }
    val list = rememberPaged<StorageTitle>("storage $asked", Topic.LIBRARY, id = { it.id }) { after ->
        val page = get<StorageOut>("library/storage", "instance" to asked.instance, "media" to asked.media, "quality" to asked.quality, "target" to asked.target, "q" to asked.q.trim(), "sort" to asked.sort, "offset" to after)
        if (after == null) head = page
        Chunk(page.titles, page.nextOffset?.toString(), page.total.toInt())
    }
    LongList(
        list, { it.id }, { Empty(Icons.Disk, "Nothing here", if (asked == StorageView()) "The files of your movies and series show here after the first sync." else "No file matches. Change the search or the filters.") }, Modifier.weight(1f),
        head = {
            item("head") {
                Column(Modifier.padding(horizontal = Sizes.edge).padding(bottom = 12.dp), Arrangement.spacedBy(12.dp)) {
                    head?.let { h ->
                        Card {
                            Text("${size(h.bytes)} in ${count(h.files, "file")}", style = Type.title)
                            h.bytesPerHour?.let { Muted("${size(it)} for each hour of video") }
                            val most = h.qualities.maxOfOrNull { it.bytes } ?: 1
                            for (one in h.qualities.take(6)) Groups(one, most, view.quality == one.name) { view = view.copy(quality = if (view.quality == one.name) null else one.name) }
                            if (h.qualities.size > 6) TextButton("All ${h.qualities.size} qualities") { picking = "quality" }
                        }
                        Muted("“Usual” is the middle of all your files of the same type, quality and length. A title far above it can often be replaced by a smaller release.", Modifier.padding(horizontal = 6.dp))
                        CardTitle(count(h.total, "title"))
                    }
                }
            }
        },
    ) { t, first, last ->
        CardRow(first, last, onClick = { shell.go(Page.OneTitle(t.id)) }) {
            Sign(mediaIcon(t.media))
            Lines(t.title + (t.year?.let { " ($it)" } ?: ""), parts(t.instanceName, if (t.media == "series") count(t.files, "file") else null, t.qualities.firstOrNull()?.let { if (t.qualities.size > 1) "$it and ${t.qualities.size - 1} more" else it }), parts(t.bytesPerHour?.let { "${size(it)} an hour" }, t.timesUsual?.takeIf { it >= 1.5 }?.let { "${plain(it)} times the usual, ${size(t.extraBytes)} more" }))
            Bubble(size(t.bytes), style = Type.small)
        }
    }
    BottomSheet(picking, { "By $it" }, { picking = null }) { by ->
        val groups = when (by) { "quality" -> head?.qualities; "target" -> head?.targets; else -> head?.instances }.orEmpty()
        val most = groups.maxOfOrNull { it.bytes } ?: 1
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(4.dp)) {
            for (g in groups) {
                val on = when (by) { "quality" -> view.quality == g.name; "target" -> view.target == (g.id ?: 0); else -> view.instance == g.id }
                Groups(g, most, on) {
                    picking = null
                    view = when (by) { "quality" -> view.copy(quality = if (on) null else g.name); "target" -> view.copy(target = if (on) null else g.id ?: 0); else -> view.copy(instance = if (on) null else g.id) }
                }
            }
        }
    }
}

@Composable
private fun Groups(g: StorageGroup, most: Long, on: Boolean, onClick: () -> Unit) = Column(Modifier.reach(8.dp).fillMaxWidth().tap(Shapes.small, if (on) look.accentSoft else null, onTap = onClick).padding(8.dp), Arrangement.spacedBy(6.dp)) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(g.name, Modifier.weight(1f), if (on) look.accentText else look.text)
        Text(size(g.bytes), color = look.muted, style = Type.muted)
    }
    Bar(g.bytes.toFloat() / most.coerceAtLeast(1))
    Text(parts(count(g.files, "file"), g.bytesPerHour?.let { "${size(it)} an hour" }), color = look.muted, style = Type.small)
}

// ---- what is playing ----

private val phases = mapOf(
    "fetching_nzb" to "Getting the release file", "probing" to "Reading the release", "checking" to "Checking the articles", "opening" to "Opening the video", "ready" to "Playing", "browse" to "Showing its files", "failed" to "Failed",
)
private val ends = mapOf(
    "stopped" to "Stopped", "idle" to "Left idle", "settings_changed" to "Provider settings changed", "access_ended" to "Its user or API key lost access", "retried" to "Started again", "left" to "Page closed", "replaced" to "Page closed, another stream started",
)
private val packings = mapOf("file" to "plain file", "split" to "split file", "rar" to "RAR", "7z" to "7z", "zip" to "ZIP")
private val sources = mapOf("all" to "from this server", "part" to "from this server and Usenet", "none" to "from Usenet")

@Composable
fun StreamsPage() {
    val loaded = rememberLoaded<UsenetStatus>("usenet status") { get("usenet/status") }
    LaunchedEffect(loaded) { while (true) { delay(5000); loaded.again() } }
    val shell = shell
    val now = now
    SubPage("Streams") {
        Await(loaded) { d ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Card(spacing = 0.dp, title = "Running") {
                    if (d.running.isEmpty()) Muted("Nothing is playing.")
                    for (r in d.running) NavRow(phases.of(r.phase), about(r) + " · started ${ago(r.createdAt, now)}", Icons.Play, arrow = r.mine) { if (r.mine) shell.go(Page.Watch(Start.Running(r.id))) else shell.say("Another user watches this.") }
                }
                CardTitle("Usenet providers")
                if (!d.built) Muted("There are no connections yet. The first stream makes them. Your providers are under Connections.", Modifier.padding(horizontal = 6.dp))
                if (d.built && !d.matchesSettings) Notice("The provider settings have changed since these connections were made. The next stream uses the new ones.", Icons.Info)
                for (p in d.providers) Card(spacing = 4.dp) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(p.name, Modifier.weight(1f), style = Type.title)
                        if (p.backup) Tag("Backup")
                        when {
                            p.breaker == "open" -> MoodTag("Not answering", Mood.BAD)
                            p.breaker == "half_open" -> MoodTag("Trying again", Mood.WARN)
                            p.holdMs != null -> MoodTag("Asked to wait", Mood.WARN)
                            else -> MoodTag("Working", Mood.GOOD)
                        }
                    }
                    if (p.breaker == "open" && p.retryInMs != null) Muted("Next try in ${millis(p.retryInMs)}.")
                    if (p.holdMs != null) Muted("It asked to try later: ${millis(p.holdMs)} left.")
                    Meter("Connections in use", p.inUse, p.maxConnections)
                    p.quota?.let { Meter("Data this period", it.usedBytes, it.limitBytes, detail = when (it.standing) { "near" -> "Asked only as a last resort"; "spent" -> "Used up"; else -> null }, text = "${size(it.usedBytes)} of ${size(it.limitBytes)}") }
                    Fact("Idle connections", number(p.idle))
                    Fact("Connections opened", number(p.dialsOk))
                    Fact("Failed to open", number(p.dialsFailed))
                    Fact("Broke in use", number(p.brokenReturns))
                    Fact("Asked to try later", number(p.throttled))
                    Fact("Last problem", ago(p.lastErrorAt, now))
                }
                d.fetch?.let { f ->
                    Card(spacing = 2.dp, title = "Articles since the connections were made") {
                        Fact("Fetched", "${number(f.fetched)}, ${number(f.inFlight)} right now")
                        Fact("From memory", "${number(f.cacheHits)}, ${size(f.cacheBytes)} of ${size(f.cacheCapacityBytes)} held")
                        Fact("Could not be read", "${number(f.missing)} missing, ${number(f.unavailable)} unavailable")
                        Fact("Waited for a provider", "${number(f.waits)}, ${count(f.retries, "retry", "retries")}")
                    }
                }
                Card(spacing = 0.dp, title = "Ended") {
                    Muted("The last ones since predatarr started. Names stay out of it on purpose.")
                    if (d.ended.isEmpty()) Muted("No stream has ended yet.", Modifier.padding(top = 8.dp))
                    for (r in d.ended) Fact("${r.failureMessage ?: ends.of(r.endedBy)}, ${ago(r.endedAt, now)}", about(r))
                }
            }
        }
    }
}

private fun about(r: StreamRow) = parts(r.packing?.let { packings.of(it) }, r.onDisk?.let { sources.of(it) }, when (r.health) { "ok" -> "complete"; "degraded" -> "has gaps"; "failed" -> "too much missing"; else -> null }, "${size(r.bytesRead)} read")
