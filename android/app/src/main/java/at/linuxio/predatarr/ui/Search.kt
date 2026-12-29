package at.linuxio.predatarr.ui

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

// A search of every indexer by hand. It runs on the server, which also sorts and filters what has come.

/** What a search is narrowed to. Everything is a word of the server's own. */
@Serializable
data class Sieve(
    val text: String = "", val lists: Map<String, Set<String>> = emptyMap(), val from: Double? = null, val to: Double? = null, val days: Long = 0,
    val seeders: Long? = null, val grabs: Long? = null, val password: String = "any", val playable: Boolean = false, val freeleech: Boolean = false,
) {
    val count get() = lists.values.sumOf { it.size } + listOfNotNull(from, to, seeders, grabs, days.takeIf { it > 0 }, password.takeIf { it != "any" }, true.takeIf { playable }, true.takeIf { freeleech }).size
}

/** The form, the search it began and how it is looked at: kept while the app runs, so that coming back from a stream finds it as it was. */
@Serializable
data class Finding(
    val q: String = "", val kind: String = "search", val season: Long? = null, val episode: Long? = null, val indexers: Set<Long> = emptySet(), val categories: Set<Long> = emptySet(), val cached: Boolean = false,
    val asked: SearchIn? = null, val id: String? = null, val sieve: Sieve = Sieve(), val sort: String = "published", val up: Boolean = false, val pages: Int = 0,
) {
    fun ask() = SearchIn(
        cacheOnly = cached.takeIf { it }, categories = categories.toList(), ep = episode.takeIf { kind == "tv" && season != null }, indexers = indexers.toList(), kind = kind, q = q.trim().take(256), season = season.takeIf { kind == "tv" },
    )
    fun query(offset: Long) = with(sieve) {
        fun list(key: String) = lists[key]?.takeIf { it.isNotEmpty() }?.joinToString(",")
        fun bytes(gb: Double?) = gb?.let { (it.coerceAtMost(1e6) * (1L shl 30)).toLong() }
        ReleasesQuery(
            audio = list("audio"), category = list("category"), codec = list("codec"), dir = if (up) "asc" else "desc", freeleech = freeleech.takeIf { it }, group = list("group"), hdr = list("hdr"), indexer = list("indexer"), language = list("language"), limit = 50,
            maxAge = days.takeIf { it > 0 }, maxSize = bytes(to), merge = true, minGrabs = grabs, minSeeders = seeders, minSize = bytes(from), offset = offset, password = password.takeIf { it != "any" }, playable = playable.takeIf { it }, protocol = list("protocol"),
            q = text.trim().takeIf { it.isNotEmpty() }, resolution = list("resolution"), sort = sort, source = list("source"), tag = list("tag"),
        )
    }
}

private val kinds = listOf("search" to "Anything", "movie" to "Movies", "tv" to "TV")
private val categories = listOf(2000L to "Movies", 5000L to "TV", 3000L to "Audio", 7000L to "Books", 4000L to "PC", 1000L to "Console", 6000L to "XXX", 8000L to "Other")
private val categoryNames = mapOf("movies" to "Movies", "tv" to "TV", "audio" to "Audio", "pc" to "PC", "console" to "Console", "xxx" to "XXX", "books" to "Books", "other" to "Other")
private val orders = listOf(
    "published" to "Age", "title" to "Title", "indexer" to "Indexer", "size" to "Size", "grabs" to "Downloads", "seeders" to "Seeders", "files" to "Files", "resolution" to "Resolution", "source" to "Source", "codec" to "Codec", "audio" to "Audio", "group" to "Group", "year" to "Year", "category" to "Category",
)
private val ages = listOf(0L to "Any", 1L to "A day", 7L to "7 days", 30L to "30 days", 365L to "A year")
private val sieves = listOf<Triple<String, String, (SearchFacets) -> List<FacetValue>>>(
    Triple("indexer", "Indexer") { it.indexers }, Triple("protocol", "Protocol") { it.protocols }, Triple("resolution", "Resolution") { it.resolutions }, Triple("source", "Source") { it.sources }, Triple("codec", "Codec") { it.codecs }, Triple("audio", "Audio") { it.audios },
    Triple("hdr", "HDR") { it.hdrs }, Triple("category", "Category") { it.categories }, Triple("language", "Language") { it.languages }, Triple("group", "Group") { it.groups }, Triple("tag", "Tag") { it.tags },
)
private val codecs = mapOf("h264" to "H.264", "h265" to "H.265", "xvid" to "XviD", "mpeg2" to "MPEG-2", "vc1" to "VC-1")
private val audios = mapOf("atmos" to "Atmos", "truehd" to "TrueHD", "ddp" to "DD+", "opus" to "Opus")
private val origins = mapOf("remux" to "Remux", "bluray" to "BluRay", "web-dl" to "WEB-DL", "webrip" to "WEBRip", "hdtv" to "HDTV", "dvd" to "DVD", "telesync" to "Telesync", "cam" to "CAM", "vhs" to "VHS")
private val pictureErrors = mapOf(
    "link_expired" to "The link of the release has expired. Search again.", "not_usenet" to "Only Usenet releases have pictures to load.", "grab_limit" to "The download limit of the indexer for today is spent.", "nzb_unreachable" to "The indexer did not hand out the NZB.",
    "bad_nzb" to "The NZB of the indexer is not usable.", "no_provider" to "Set up a Usenet provider first.", "providers_unavailable" to "Your Usenet providers could not be reached.", "needs_password" to "The archive is encrypted, and the indexer gave no password.",
    "wrong_password" to "No password of the indexer opens the archive.", "archive_unsupported" to "The archive is packed in a way Predatarr cannot read.", "incomplete" to "Parts of the archive are missing on your Usenet providers.", "too_slow" to "Opening the archive took too long. Try again later.",
)

private fun Map<String, String>.shout(code: String?) = code?.let { this[it] ?: it.uppercase() }
internal fun searchError(code: String?) = when (code) { "not_supported" -> "cannot search this way"; "timeout" -> "did not answer in time"; null -> "failed"; else -> INDEXER_ERROR.of(code).replaceFirstChar(Char::lowercase) }

/** The last part of a download link is what names the release to the server. */
private val String?.token get() = this?.substringAfterLast('/')?.takeIf { it.isNotEmpty() }
private val SearchRelease.ask get() = download.token?.takeIf { protocol == "usenet" }?.let { ImageRelease(indexerId, it) }
private fun SearchRelease.start(search: String?) = Start.Result(indexerId, download.token.orEmpty(), copies.mapNotNull { c -> c.download.token?.let { Start.Copy(c.indexerId, it) } }.take(4), search, id)

/** The pictures of the releases that are shown: what the search said, then what loading them says. */
private class Pictures {
    private val states = mutableStateMapOf<String, ReleaseImages>()
    private val keys = mutableStateMapOf<String, String>()
    fun of(r: SearchRelease): ReleaseImages? { val key = r.download.token?.let { keys[it] } ?: r.images?.key; return key?.let { states[it] } ?: r.images }
    fun loadable(r: SearchRelease) = r.ask != null && of(r)?.state.let { it == null || it == "none" || it == "failed" }
    fun took(asks: List<ImageRelease>, out: ImagesOut) = asks.zip(out.releases) { a, r -> val key = r.key.ifEmpty { "token:${a.token}" }; keys[a.token] = key; states[key] = r }
    fun took(out: ImagesOut) = out.releases.forEach { if (it.key.isNotEmpty()) states[it.key] = it }
    val waiting get() = states.values.filter { it.key.isNotEmpty() && it.state in listOf("queued", "loading") }.map { it.key }.sorted().take(200)
}

@Composable
fun FindReleasePage(q: String, kind: String) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val focus = LocalFocusManager.current
    var linked by rememberDraft { q.isNotBlank() }
    val find = shell.finding
    fun set(next: Finding) { shell.finding = next }
    var status by remember { mutableStateOf<SearchStatus?>(null) }
    var facets by remember { mutableStateOf<SearchFacets?>(null) }
    var matched by remember { mutableStateOf<Long?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var form by remember { mutableStateOf(false) }
    var sieving by remember { mutableStateOf(false) }
    var own by remember { mutableStateOf(false) }
    var progress by remember { mutableStateOf(false) }
    var one by remember { mutableStateOf<SearchRelease?>(null) }
    var sending by remember { mutableStateOf<SearchRelease?>(null) }
    var shown by remember { mutableStateOf<Pair<SearchRelease, List<ReleaseImage>>?>(null) }
    var chosen by remember(find.id) { mutableStateOf<Set<Long>>(emptySet()) }
    val pictures = remember(find.id) { Pictures() }
    val enabled = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty().filter { it.enabled }

    suspend fun begin(ask: SearchIn, fresh: Boolean) {
        val before = shell.finding.id
        val started: SearchStarted = shell.api.send("POST", "search", ask)
        if (before != null && before != started.id) try { shell.api.delete("search/$before") } catch (_: IOException) { }
        status = null; facets = null; matched = null; trouble = null
        shell.finding = shell.finding.let { it.copy(asked = ask, id = started.id, sieve = if (fresh) Sieve() else it.sieve) }
    }
    fun search() { focus.clearFocus(); val now = shell.finding; shell.run { begin(now.ask(), true) } }
    LaunchedEffect(Unit) {
        if (!linked) return@LaunchedEffect
        linked = false
        shell.finding = Finding(q.trim().take(256), kind)
        search()
    }
    val list = rememberPaged<SearchRelease>("search ${find.id} ${find.sieve} ${find.sort} ${find.up}", id = { it.id }) { after ->
        val id = find.id ?: return@rememberPaged Chunk(emptyList(), null)
        val from = after?.toLong() ?: 0
        val page: SearchPage = send("POST", "search/$id/releases", find.query(from))
        facets = page.facets; matched = page.matched
        Chunk(page.releases, (from + page.releases.size).takeIf { page.releases.isNotEmpty() && it < page.matched }?.toString(), page.matched.toInt())
    }
    // follows the search while it runs, and reads the rows again as answers arrive
    LaunchedEffect(find.id) {
        val id = find.id ?: return@LaunchedEffect
        var total = -1L
        var lately = 0L
        while (true) {
            try {
                val now: SearchStatus = shell.api.get("search/$id")
                status = now
                val at = System.currentTimeMillis()
                if (now.total != total && total >= 0 && (at - lately > 1500 || now.state != "running")) { list.paged.again(); lately = at; total = now.total }
                if (total < 0) total = 0
                if (now.state != "running") { if (now.total > 0) list.paged.again(); break }
            } catch (e: Refused) {
                // the server forgets a search after a while: the same one is begun again
                if (e.status == 404) { try { shell.finding.asked?.let { begin(it, false) } } catch (again: IOException) { trouble = again.message } } else trouble = e.message
                break
            } catch (_: IOException) { }
            delay(700)
        }
    }
    LaunchedEffect(pictures, pictures.waiting) { while (pictures.waiting.isNotEmpty()) { delay(1500); try { pictures.took(shell.api.send<ImageStateIn, ImagesOut>("POST", "search/images/state", ImageStateIn(pictures.waiting))) } catch (_: IOException) { } } }
    fun load(rows: List<SearchRelease>) = shell.run { for (part in rows.mapNotNull { it.ask }.chunked(100)) pictures.took(part, shell.api.send<LoadImagesIn, ImagesOut>("POST", "search/images", LoadImagesIn(part))) }

    TopBar("Manual search", { shell.back() }) { IconButton(Icons.Upload, "Play your own NZB") { own = true } }
    SearchBar(find.q, "Search your indexers", onDone = { search() }) { set(find.copy(q = it.take(256))) }
    val said = listOfNotNull(
        kinds.first { it.first == find.kind }.second, find.season?.takeIf { find.kind == "tv" }?.let { s -> "S%02d".format(s) + (find.episode?.let { "E%02d".format(it) } ?: "") }, find.indexers.size.takeIf { it > 0 }?.let { count(it, "indexer") }, find.categories.size.takeIf { it > 0 }?.let { count(it, "category", "categories") }, "cached only".takeIf { find.cached },
    )
    Row(Modifier.padding(horizontal = Sizes.edge, vertical = 8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Button(said.joinToString(", "), Modifier.weight(1f), Icons.Sliders) { form = true }
        Button(if (find.q.isBlank()) "Show newest" else "Search", icon = Icons.Search, primary = true, enabled = !shell.busy) { search() }
    }
    if (find.id != null) {
        ChipLine(Modifier.padding(bottom = 8.dp)) {
            Chip("${orders.first { it.first == find.sort }.second} ${if (find.up) "up" else "down"}", find.sort != "published" || find.up, Icons.Sort) { sieving = true }
            Chip(if (find.sieve.count > 0) "Filters · ${find.sieve.count}" else "Filters", find.sieve.count > 0, Icons.Filter) { sieving = true }
            Chip("Playable", find.sieve.playable) { set(find.copy(sieve = find.sieve.copy(playable = !find.sieve.playable))) }
            for (one in facets?.resolutions.orEmpty().take(5)) { val on = one.value in find.sieve.lists["resolution"].orEmpty(); Chip(one.label, on) { set(find.copy(sieve = find.sieve.toggled("resolution", one.value))) } }
        }
        status?.let { s ->
            val asked = s.indexers.count { it.state != "skipped" }
            val failed = s.indexers.count { it.state == "failed" }
            Row(Modifier.fillMaxWidth().tap(label = "What each indexer did") { progress = true }.padding(horizontal = Sizes.pad, vertical = 6.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Lines(if (s.state == "running") "Searching ${if (s.cacheOnly) "the cache of " else ""}${count(asked, "indexer")}" else "${count(s.total, "release")} from ${if (s.cacheOnly) "the cache of " else ""}${count(asked, "indexer")}",
                    parts(if (s.state == "running") "${count(s.total, "release")} so far" else null, matched?.takeIf { it != s.total }?.let { "${number(it)} shown" }, if (failed > 0) "$failed failed" else null))
                if (s.state == "running") TextButton("Stop", ends = true) { shell.run { status = shell.api.make("POST", "search/${find.id}/stop") } } else Pic(Icons.Down, look.muted, 18.dp)
            }
        }
        trouble?.let { Notice(it, danger = true) }
        LongList(list, { it.id }, {
            if (status?.state == "running" || status == null && trouble == null) Empty(Icons.Search, "Searching", "Releases show up here as the indexers answer.")
            else if (find.sieve != Sieve()) Empty(Icons.Filter, "Nothing fits", "No release fits these filters.", "Clear the filters") { set(find.copy(sieve = Sieve())) }
            else Empty(Icons.Search, "Nothing found", if (find.cached) "Nothing stored fits. Search the indexers themselves." else "No indexer had a release for this.")
        }, Modifier.weight(1f)) { r, first, last ->
            CardRow(first, last, chosen = if (chosen.isEmpty()) null else r.id in chosen, onHold = { if (r.ask != null) chosen = chosen + r.id }, onClick = { if (chosen.isEmpty()) one = r else if (r.ask != null) chosen = if (r.id in chosen) chosen - r.id else chosen + r.id }) {
                Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
                    Text(r.title, style = Type.row, maxLines = 4)
                    Muted(parts(r.indexer + if (r.copies.isNotEmpty()) " and ${number(r.copies.size)} more" else "", size(r.size), r.published?.let { ago(it, now) }, r.seeders?.let { "${number(it)} seeding" } ?: r.grabs?.let { "${number(it)} times taken" }))
                    val marks = listOfNotNull("Watched".takeIf { r.watched }, "Password".takeIf { r.passworded == true }, "Freeleech".takeIf { r.freeleech })
                    if (marks.isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) { for (m in marks) MoodTag(m, if (m == "Password") Mood.WARN else Mood.GOOD) }
                    PictureStrip(pictures.of(r)) { shown = r to it }
                }
                if (r.ask != null && chosen.isEmpty()) IconButton(Icons.Play, "Watch ${r.title}", tint = look.accentText) { shell.go(Page.Watch(r.start(find.id))) }
            }
        }
        if (chosen.isNotEmpty()) {
            BackHandler { chosen = emptySet() }
            val rows = list.paged.items.orEmpty().filter { it.id in chosen }
            ToolBar(listOf(
                Tool(Icons.Image, "Load pictures of ${chosen.size}") { load(rows); chosen = emptySet() },
                Tool(Icons.Check, "All") { chosen = list.paged.items.orEmpty().filter { it.ask != null }.map { it.id }.toSet() },
                Tool(Icons.Close, "Cancel") { chosen = emptySet() },
            ))
        }
    } else Empty(Icons.Search, if (enabled.isEmpty()) "No indexer yet" else "Search every indexer at once", if (enabled.isEmpty()) "Add an indexer first, then this searches it." else "What you find can be watched, saved or sent on. Nothing goes to Radarr or Sonarr by itself.", "Add an indexer".takeIf { enabled.isEmpty() }) { shell.go(Page.Indexers) }

    BottomSheet(find.takeIf { form }, { "What to search" }, { form = false }) { f ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
            Choice("Search as", kinds, f.kind) { set(f.copy(kind = it)) }
            if (f.kind == "tv") {
                NumberField(f.season, "Season", most = 9999, empty = "Any") { set(f.copy(season = it, episode = f.episode.takeIf { _ -> it != null })) }
                if (f.season != null) NumberField(f.episode, "Episode", most = 9999, empty = "Any") { set(f.copy(episode = it)) }
            }
            if (enabled.size > 1) Some("Indexers", enabled.map { it.id to it.name }, f.indexers) { set(f.copy(indexers = it)) }
            Some("Categories", categories, f.categories) { set(f.copy(categories = it)) }
            Toggle("Only what is stored already", f.cached, hint = "Asks no indexer.") { set(f.copy(cached = it)) }
            Button("Search", Modifier.fillMaxWidth(), Icons.Search, primary = true, enabled = !shell.busy) { form = false; search() }
        }
    }
    BottomSheet(find.takeIf { sieving }, { "Order and filters" }, { sieving = false }) { f -> SieveSheet(f, facets, ::set) { sieving = false } }
    BottomSheet(status.takeIf { progress }, { "Indexers" }, { progress = false }) { s ->
        Column(Modifier.padding(horizontal = Sizes.pad)) { for (ix in s.indexers) Fact(ix.name, ix.said()) }
    }
    BottomSheet(one, { "Release" }, { one = null }) { r -> ReleaseSheet(r, pictures, { one = null }, find.id, { sending = r }, { load(listOf(r)) }, { shown = r to it }) }
    SendSheet(sending?.title, { sending = null }) { target -> val r = sending; send("POST", "search/send", mapOf("indexer" to kotlinx.serialization.json.JsonPrimitive(r?.indexerId), "target" to target, "token" to kotlinx.serialization.json.JsonPrimitive(r?.download.token))) }
    PictureViewer(shown?.first?.title, shown?.second.orEmpty(), { shown = null }) { shown?.let { shell.go(Page.Watch(it.first.start(find.id))) } }
    OwnNzbSheet(own) { own = false }
}

private fun Sieve.toggled(key: String, value: String) = lists[key].orEmpty().let { now -> copy(lists = lists + (key to if (value in now) now - value else now + value)) }

private fun IndexerProgress.said(): String {
    val found = count(releases, "release")
    val stored = origin == "cache"
    return when (state) {
        "waiting" -> "Waiting"
        "running" -> if (stored) "Reading what is stored, $found so far" else if (pages == 0L) "Asking" else "Reading page ${number(pages + 1)}, $found so far"
        "skipped" -> searchError(error ?: "not_supported").upper()
        "failed" -> "Stopped: ${searchError(error)}, $found so far"
        else -> parts(found, count(pages, if (stored) "stored answer" else "page"), if (more) (if (error == "cancelled") "stopped by you" else "stopped at the limit of a search, it has more") else if (stored || origin == "hit") "from the cache" else millis(ms))
    }
}

@Composable
private fun PictureStrip(state: ReleaseImages?, onShow: (List<ReleaseImage>) -> Unit) {
    when (state?.state) {
        null, "none" -> { }
        "queued" -> Muted("Pictures are queued")
        "loading" -> Muted("Loading pictures" + (state.total?.takeIf { it > 0 }?.let { ", ${state.done ?: 0} of $it" } ?: ""))
        "failed" -> Muted("No pictures: ${pictureErrors[state.error] ?: "something went wrong."}")
        else -> if (state.images.isEmpty()) Muted("There are no pictures in this NZB.") else Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(6.dp)) {
            for (p in state.images.take(12)) Poster(shell.api.image(p), 96.dp, Modifier.size(96.dp, 64.dp).tap(Shapes.small, label = "Show the pictures") { onShow(state.images) }, Icons.Image)
        }
    }
}

@Composable
private fun SieveSheet(f: Finding, facets: SearchFacets?, set: (Finding) -> Unit, onClose: () -> Unit) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
    val s = f.sieve
    fun sieve(next: Sieve) = set(f.copy(sieve = next))
    Pick("Order", orders, f.sort) { set(f.copy(sort = it, up = it in listOf("title", "indexer", "source", "codec", "audio", "group", "category"))) }
    Choice("Direction", listOf(false to "Largest or newest first", true to "Smallest or A first"), f.up) { set(f.copy(up = it)) }
    Field(s.text, { sieve(s.copy(text = it.take(200))) }, "Only names that contain")
    if (facets != null) for ((key, name, of) in sieves) {
        val on = s.lists[key].orEmpty()
        val known = of(facets)
        val options = known.map { it.value to "${it.label} · ${number(it.count)}" } + on.filter { v -> known.none { it.value == v } }.map { it to it }
        if (options.size > 8) PickMany(name, options, on.toList(), none = "Any") { sieve(s.copy(lists = s.lists + (key to it.toSet()))) }
        else if (options.size > 1 || on.isNotEmpty()) Some(name, options, on) { sieve(s.copy(lists = s.lists + (key to it))) }
    }
    NumberField(s.from, "From, in GB", empty = "Any size") { sieve(s.copy(from = it)) }
    NumberField(s.to, "Up to, in GB", empty = "Any size") { sieve(s.copy(to = it)) }
    Choice("Not older than", ages, s.days) { sieve(s.copy(days = it)) }
    NumberField(s.seeders, "Seeders, at least", empty = "Any") { sieve(s.copy(seeders = it)) }
    NumberField(s.grabs, "Downloads, at least", empty = "Any", last = true) { sieve(s.copy(grabs = it)) }
    Choice("Password", listOf("any" to "Any", "no" to "Without", "yes" to "With"), s.password) { sieve(s.copy(password = it)) }
    Toggle("Only what can be played", s.playable) { sieve(s.copy(playable = it)) }
    Toggle("Only freeleech", s.freeleech) { sieve(s.copy(freeleech = it)) }
    if (s != Sieve()) TextButton("Clear the filters") { sieve(Sieve()) }
    Button("Show", Modifier.fillMaxWidth(), primary = true, onClick = onClose)
}

/** How long a tracker wants one to seed, in the largest unit that fits. */
private fun seeding(sec: Long) = if (sec >= 86_400 && sec % 86_400 == 0L) count(sec / 86_400, "day") else if (sec >= 3600) count(sec / 3600, "hour") else count((sec / 60).coerceAtLeast(1), "minute")
private fun factor(n: Double) = if (n < 1) "${(n * 100).toInt()} %" else "$n times"

@Composable
private fun ReleaseSheet(r: SearchRelease, pictures: Pictures, onClose: () -> Unit, search: String?, onSend: () -> Unit, onLoad: () -> Unit, onShow: (List<ReleaseImage>) -> Unit) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val context = LocalContext.current
    val copy = rememberCopy()
    val save = rememberSaver()
    Text(r.title, style = Type.title)
    PictureStrip(pictures.of(r), onShow)
    if (r.ask != null) Button("Watch", Modifier.fillMaxWidth(), Icons.Play, primary = true) { onClose(); shell.go(Page.Watch(r.start(search))) }
    Column {
        if (r.ask != null) NavRow("Send on", "To a download client, Radarr or Sonarr", Icons.Send, arrow = false) { onClose(); onSend() }
        if (pictures.loadable(r)) NavRow("Load pictures", "Those that are posted in the NZB", Icons.Image, arrow = false) { onLoad() }
        r.download?.let { d -> NavRow(if (r.protocol == "usenet") "Save the NZB" else "Save the torrent", null, Icons.Download, arrow = false) { save(r.title.replace(Regex("[\\\\/:*?\"<>|]"), "_").take(180) + if (r.protocol == "usenet") ".nzb" else ".torrent", shell.api.url(d.removePrefix("/").removePrefix("api/v1/"))) } }
        r.magnetUrl?.takeIf { it.startsWith("magnet:") }?.let { m -> NavRow("Open the magnet link", null, Icons.Link, arrow = false) { try { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(m))) } catch (_: ActivityNotFoundException) { shell.say("No app on this phone opens magnet links.") } } }
        r.infoUrl?.takeIf { it.startsWith("http") }?.let { u -> NavRow("Its page at the indexer", null, Icons.Outside, arrow = false) { shell.web(context, u) } }
        NavRow("Copy the name", null, Icons.Copy, arrow = false) { copy(r.title, "Name copied.") }
    }
    val p = r.parsed
    Card(spacing = 2.dp) {
        Fact("Indexer", (listOf(r.indexer) + r.copies.map { it.indexer }).joinToString(", "))
        Fact("Size", size(r.size))
        FactIf("Posted", r.published?.let(::moment))
        FactIf("Category", r.category?.let { categoryNames.of(it) })
        FactIf("Episode", p.season?.let { s -> "S%02d".format(s) + (p.episode?.let { "E%02d".format(it) } ?: "") })
        FactIf("Quality", parts(p.resolution?.let { "${it}p" }, origins.shout(p.source), codecs.shout(p.codec), p.hdr?.uppercase()))
        FactIf("Audio", audios.shout(p.audio)); FactIf("Languages", p.languages.joinToString(", ")); FactIf("Group", p.group); FactIf("Year", p.year?.toString())
        FactIf("Marks", (p.flags.map { it.uppercase() } + r.tags).distinct().joinToString(", "))
        FactIf("Files", r.files?.let { number(it) }); FactIf("Downloads", r.grabs?.let { number(it) })
        FactIf("Seeders", r.seeders?.let { s -> number(s) + (r.peers?.let { " of ${count(it, "peer")}" } ?: "") })
        if (r.freeleech) Fact("Freeleech", "The download does not count against your ratio")
        else FactIf("Download counts", r.downloadFactor?.takeIf { it != 1.0 }?.let(::factor))
        FactIf("Upload counts", r.uploadFactor?.takeIf { it != 1.0 }?.let(::factor))
        FactIf("Ratio to reach", r.minRatio?.takeIf { it > 0 }?.toString()); FactIf("Seed for", r.minSeedTime?.takeIf { it > 0 }?.let(::seeding))
    }
}
