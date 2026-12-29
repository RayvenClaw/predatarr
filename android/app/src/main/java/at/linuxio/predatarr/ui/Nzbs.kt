package at.linuxio.predatarr.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.*
import at.linuxio.predatarr.data.gen.*
import java.io.ByteArrayOutputStream
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray

// The releases somebody has saved, in folders.

/** All of it. The server has no pages for it, and names are looked through here: they are nobody else's business. */
class Nzbs(val entries: List<NzbEntry>, val folders: List<NzbFolder>, val seen: Map<Long, EntryProgress>) {
    val unsorted = folders.firstOrNull { it.isDefault }
    fun inside(folder: Long?) = folders.filter { it.parentId == folder }.sortedBy { it.name.lowercase() }
    fun path(id: Long?): List<NzbFolder> = generateSequence(folders.firstOrNull { it.id == id }) { one -> folders.firstOrNull { it.id == one.parentId } }.take(8).toList().reversed()
    fun all(id: Long): List<Long> = listOf(id) + inside(id).flatMap { all(it.id) }
    fun name(id: Long?) = path(id).joinToString(" / ") { it.name }.ifEmpty { "the top level" }
    private fun height(id: Long): Int = 1 + (inside(id).maxOfOrNull { height(it.id) } ?: 0)

    /** Whether all of [ids] can go to [to], which is the top level if it is null. */
    fun takes(entries: List<Long>, ids: List<Long>, to: Long?): Boolean {
        if (to == null && entries.isNotEmpty()) return false
        return ids.all { id -> folders.none { it.id == id && it.isDefault } && (to == null || to !in all(id) && path(to).size + height(id) <= DEPTH) }
    }

    companion object { const val DEPTH = 4 }
}

@Composable
fun rememberNzbs(): Loaded<Nzbs> {
    val loaded = rememberLoaded("nzbs", Topic.NZBS) { Nzbs(get("nzb-library"), get("nzb-library/folders"), get<List<EntryProgress>>("watch/progress").associateBy { it.libraryId }) }
    val busy = loaded.value?.entries?.any { it.offline?.state == "queued" || it.offline?.state == "downloading" } == true
    LaunchedEffect(busy) { while (busy) { delay(2500); loaded.again() } }
    return loaded
}

private val sorts = listOf("new" to "Newest first", "played" to "Last watched", "name" to "Name", "size" to "Largest first")

private fun List<NzbEntry>.by(sort: String) = when (sort) {
    "played" -> sortedByDescending { it.lastPlayedAt ?: 0 }
    "name" -> sortedBy { it.name.lowercase() }
    "size" -> sortedByDescending { it.postedBytes }
    else -> sortedByDescending { it.savedAt }
}

/** Something chosen in the list. */
private data class Mark(val folder: Boolean, val id: Long)

/** What is looked for in everything that is stored. */
private data class Find(val words: String = "", val source: String = "all", val pictures: Boolean = false, val indexer: String = "", val resolution: String = "", val origin: String = "", val codec: String = "", val size: Int = 0) {
    val set get() = listOf(source != "all", pictures, indexer.isNotEmpty(), resolution.isNotEmpty(), origin.isNotEmpty(), codec.isNotEmpty(), size > 0).count { it }
    val on get() = words.isNotBlank() || set > 0
}

/** What a name says about its release. */
private val resolutions = listOf("2160p" to "2160p|4k|uhd", "1080p" to "1080[pi]", "720p" to "720p", "SD" to "(576|480)[pi]")
private val origins = listOf("Remux" to "remux", "BluRay" to "blu-?ray|bdrip|brrip|bd", "WEB-DL" to "web[ .-]?dl", "WEBRip" to "web[ .-]?rip", "WEB-DL" to "web", "HDTV" to "hdtv|pdtv|dsr", "DVD" to "dvd(rip|r)?")
private val codecs = listOf("HEVC" to "x265|h[ .]?265|hevc", "H.264" to "x264|h[ .]?264|avc", "AV1" to "av1", "XviD" to "xvid|divx")
private val known = (resolutions + origins + codecs).associate { it.second to Regex("(?:^|[^a-z0-9])(?:${it.second})(?![a-z0-9])", RegexOption.IGNORE_CASE) }
private fun fact(name: String, rules: List<Pair<String, String>>) = rules.firstOrNull { known.getValue(it.second).containsMatchIn(name) }?.first
private val sizes = listOf("Any size" to 0L..Long.MAX_VALUE, "Under 1 GB" to 0L..999_999_999L, "1 to 5 GB" to 1_000_000_000L..4_999_999_999L, "5 to 20 GB" to 5_000_000_000L..19_999_999_999L, "20 to 50 GB" to 20_000_000_000L..49_999_999_999L, "Over 50 GB" to 50_000_000_000L..Long.MAX_VALUE)

/** An entry of the library, or a file a manual search has left. */
private class Stored(val entry: NzbEntry?, val kept: KeptNzb?, val images: List<ReleaseImage>) {
    val name = entry?.name ?: kept!!.name
    val at = entry?.savedAt ?: kept!!.keptAt
    val bytes = entry?.postedBytes ?: kept!!.postedBytes
    val indexer = entry?.indexer ?: kept?.indexer.orEmpty()
    val id = entry?.id?.toString() ?: kept!!.key
}

/** Its copy is on the server: only then can it be watched. */
val NzbEntry.here get() = offline?.state == "done"
private val NzbEntry.coming get() = offline?.state == "queued" || offline?.state == "downloading"

/** Has the server download it, unless it is there or on its way. */
suspend fun Api.keep(e: NzbEntry) { if (!e.here && !e.coming) make<NzbEntry>("PUT", "nzb-library/${e.id}/offline") }

private const val COMING = "The server downloads it. It can be watched once it is there."

@Composable
fun NzbFolderPage(folder: Long) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val all = rememberNzbs()
    val it = all.value?.folders?.firstOrNull { it.id == folder }
    TopBar(it?.name ?: "Folder", { shell.back() })
    // it was deleted meanwhile
    if (all.value != null && it == null) return@Column Empty(Icons.Folder, "Not there any more", "This folder has been deleted.")
    NzbList(folder, Modifier.weight(1f))
}

/** What lies in [folder], or on top if it is null. */
@Composable
fun NzbList(folder: Long?, modifier: Modifier = Modifier) = Column(modifier.fillMaxWidth()) {
    val shell = shell
    val now = now
    val loaded = rememberNzbs()
    val nzbs = loaded.value ?: return@Column Await(loaded) { }
    var find by remember { mutableStateOf(Find()) }
    var sort by rememberSaveable { mutableStateOf("new") }
    var chosen by remember { mutableStateOf(emptySet<Mark>()) }
    var one by remember { mutableStateOf<NzbEntry?>(null) }
    var filtering by remember { mutableStateOf(false) }
    var pictures by remember { mutableStateOf<Stored?>(null) }
    var left by remember { mutableStateOf<KeptNzb?>(null) }
    var gallery by rememberSaveable { mutableStateOf(false) }
    var asking by remember { mutableStateOf<String?>(null) }
    var moving by remember { mutableStateOf<Set<Mark>?>(null) }
    var suggesting by remember { mutableStateOf<List<Long>?>(null) }
    val here = nzbs.folders.firstOrNull { it.id == folder }
    // what is in the folder for all that is in none lies on top, as files beside the folders do
    val base = folder ?: nzbs.unsorted?.id

    SearchBar(find.words, "Search all saved NZBs") { find = find.copy(words = it) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        if (!find.on) Chip("New folder", icon = Icons.FolderPlus) { if (nzbs.path(folder).size >= Nzbs.DEPTH) shell.say("Folders go ${Nzbs.DEPTH} levels deep at most.") else asking = "new" }
        Chip(sorts.first { it.first == sort }.second, sort != "new", Icons.Sort) { asking = "sort" }
        Chip(if (find.set > 0) "Filter · ${find.set}" else "Filter", find.set > 0, Icons.Filter) { filtering = true }
        Chip("Own NZB", icon = Icons.Plus) { asking = "own" }
        Chip("Posters", gallery, Icons.Image) { gallery = !gallery }
        if (nzbs.entries.isNotEmpty()) Chip("Suggest names", icon = Icons.Wand) { suggesting = emptyList() }
        if (here != null || nzbs.unsorted != null) Chip(if (here != null) "Folder" else nzbs.unsorted!!.name, icon = Icons.More) { asking = "folder" }
    }

    if (find.on) {
        val kept = rememberLoaded<List<KeptNzb>>("kept nzbs", Topic.NZBS) { get("kept-nzbs") }
        val stored = remember(nzbs, kept.value) {
            val ids = nzbs.entries.map { it.id }.toSet()
            val images = kept.value.orEmpty().filter { it.libraryId != null }.associate { it.libraryId!! to it.images }
            (nzbs.entries.map { Stored(it, null, images[it.id].orEmpty()) } + kept.value.orEmpty().filter { it.libraryId !in ids }.map { Stored(null, it, it.images) }).sortedByDescending { it.at }
        }
        val words = find.words.lowercase().split(' ').filter(String::isNotBlank)
        val found = stored.filter { s ->
            val name = s.name.lowercase()
            words.all { it in name } && (find.source == "all" || (find.source == "library") == (s.entry != null)) && (!find.pictures || s.images.isNotEmpty()) && (find.indexer.isEmpty() || s.indexer == find.indexer) &&
                (find.resolution.isEmpty() || fact(s.name, resolutions) == find.resolution) && (find.origin.isEmpty() || fact(s.name, origins) == find.origin) && (find.codec.isEmpty() || fact(s.name, codecs) == find.codec) && s.bytes in sizes[find.size].second
        }
        FindSheet(filtering, find, stored.map { it.indexer }.filter { it.isNotEmpty() }.distinct().sorted(), { filtering = false }) { find = it }
        if (found.isEmpty()) Empty(Icons.Search, "Nothing found", kept.trouble ?: "No stored NZB fits these words and filters.", if (find.set > 0) "Clear the filters" else null) { find = Find(find.words) }
        else if (gallery) PosterGrid(Modifier.weight(1f), found, { it.id }, { it.name }, { s -> s.entry?.let { shell.api.poster(it) } ?: s.images.firstOrNull()?.let { shell.api.image(it) } }, { null }) { s -> if (s.images.isNotEmpty()) pictures = s else if (s.entry != null) one = s.entry else left = s.kept }
        else LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(top = 4.dp, bottom = 24.dp)) {
            item { Muted("${number(found.size)} of ${number(stored.size)} NZBs", Modifier.padding(horizontal = 18.dp, vertical = 6.dp)) }
            itemsIndexed(found, { _, s -> s.id }) { at, s ->
                CardRow(at == 0, at == found.lastIndex, onClick = { if (s.entry != null) one = s.entry else left = s.kept }) {
                    Box(if (s.images.isNotEmpty()) Modifier.tap { pictures = s } else Modifier) { Poster(s.entry?.let { shell.api.poster(it) } ?: s.images.firstOrNull()?.let { shell.api.image(it) }, 44.dp, posterSize) }
                    Lines(s.name, if (s.entry != null) nzbs.name(s.entry.folderId) else "From a search", parts(s.indexer, size(s.bytes), ago(s.at, now)))
                    if (s.kept != null) IconButton(Icons.More, "More about ${s.name}", tint = look.muted) { left = s.kept }
                }
            }
        }
    } else {
        val folders = nzbs.inside(folder).filter { !it.isDefault }
        val entries = nzbs.entries.filter { it.folderId == base }.by(sort)
        FindSheet(filtering, find, emptyList(), { filtering = false }) { find = it }
        fun toggle(mark: Mark) { chosen = if (mark in chosen) chosen - mark else chosen + mark }
        if (folders.isEmpty() && entries.isEmpty()) Empty(Icons.Bookmark, if (folder == null) "Nothing saved yet" else "Empty", if (folder == null) "Download a release from the manual search to the server. Then it is here to watch." else "Hold an NZB to choose it, and move it here.", if (folder == null) "Search for a release" else null, Modifier.weight(1f)) { shell.go(Page.FindRelease()) }
        else if (gallery && chosen.isEmpty()) Column(Modifier.weight(1f)) {
            if (folders.isNotEmpty()) ChipLine(Modifier.padding(bottom = 8.dp)) { for (f in folders) Chip(f.name, icon = Icons.Folder) { shell.go(Page.Nzbs(f.id)) } }
            PosterGrid(Modifier.weight(1f), entries, { it.id }, { it.name }, { shell.api.poster(it) }, { nzbs.seen[it.id] }) { one = it }
        }
        else LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(top = 4.dp, bottom = 24.dp)) {
            itemsIndexed(folders, { _, f -> "f${f.id}" }) { at, f ->
                val mark = Mark(true, f.id)
                CardRow(at == 0, at == folders.lastIndex, chosen = if (chosen.isEmpty()) null else mark in chosen, onHold = { toggle(mark) }, onClick = { if (chosen.isEmpty()) shell.go(Page.Nzbs(f.id)) else toggle(mark) }) {
                    FolderSign(f, 40.dp)
                    val within = nzbs.all(f.id)
                    val held = nzbs.entries.filter { it.folderId in within }
                    Lines(f.name, parts(count(held.size, "NZB"), if (within.size > 1) count(within.size - 1, "folder") else null, if (held.isNotEmpty()) size(held.sumOf { it.postedBytes }) else null))
                    Pic(if (mark in chosen) Icons.Check else Icons.Next, look.muted, 18.dp)
                }
            }
            if (folders.isNotEmpty() && entries.isNotEmpty()) item("between") { Spacer(Modifier.height(12.dp)) }
            itemsIndexed(entries, { _, e -> "e${e.id}" }) { at, e ->
                val mark = Mark(false, e.id)
                CardRow(at == 0, at == entries.lastIndex, chosen = if (chosen.isEmpty()) null else mark in chosen, onHold = { toggle(mark) }, onClick = { if (chosen.isEmpty()) one = e else toggle(mark) }) {
                    Poster(shell.api.poster(e), 44.dp, posterSize)
                    val seen = nzbs.seen[e.id]
                    Lines(e.name, parts(size(e.postedBytes), e.indexer, "saved ${ago(e.savedAt, now)}")) {
                        States(e, seen)
                        if (seen != null && !seen.watched && seen.seconds > 0 && seen.duration > 0) Bar(seen.seconds.toFloat() / seen.duration)
                    }
                    if (mark in chosen) Pic(Icons.Check, look.accentText) else if (chosen.isEmpty()) {
                        if (e.here) IconButton(Icons.Play, "Watch ${e.name}", tint = look.accentText) { shell.go(Page.Watch(Start.Entry(e.id))) }
                        else if (!e.coming) IconButton(Icons.Disk, "Download ${e.name} to the server", tint = look.accentText) { shell.nzbs(COMING) { keep(e) } }
                    }
                }
            }
        }
    }

    if (chosen.isNotEmpty()) {
        BackHandler { chosen = emptySet() }
        ToolBar(
            listOfNotNull(
                Tool(Icons.FolderMove, "Move", "Move the ${chosen.size} chosen") { moving = chosen },
                Tool(Icons.Wand, "Names", "Suggest names for the chosen") { suggesting = chosen.filter { !it.folder }.map { it.id } }.takeIf { chosen.any { !it.folder } },
                Tool(Icons.Trash, "Delete", "Delete the ${chosen.size} chosen") { shell.deleteNzbs(nzbs, chosen.filter { !it.folder }.map { it.id }, chosen.filter { it.folder }.map { it.id }) { chosen = emptySet() } },
                Tool(Icons.Close, "Cancel") { chosen = emptySet() },
            ),
        )
    }

    EntrySheet(nzbs, one, { one = null }, { moving = setOf(Mark(false, it)) }) { suggesting = listOf(it) }
    MoveSheet(nzbs, moving, { moving = null }) { chosen = emptySet() }
    SuggestSheet(suggesting) { suggesting = null }
    val pictured = pictures
    PictureViewer(
        pictured?.name, pictured?.images.orEmpty(), { pictures = null }, { pictured?.entry?.let { shell.go(Page.Watch(Start.Entry(it.id))) }; Unit }.takeIf { pictured?.entry?.here == true },
        { shell.nzbs(COMING) { pictured?.let { keep(it.entry ?: saved(it.kept!!)) } }; Unit }.takeIf { pictured != null && pictured.entry?.let { it.here || it.coming } != true },
    )
    KeptSheet(left) { left = null }
    if (asking != null) {
        val target = here ?: nzbs.unsorted
        var icon by remember { mutableStateOf(false) }
        AskText(asking == "new", "New folder", "Name", yes = "Create", onClose = { asking = null }) { name -> shell.nzbs("Folder created.") { change("POST", "nzb-library/folders", NzbFolderCreate(name, folder)) } }
        AskText(asking == "rename", "Rename folder", "Name", target?.name.orEmpty(), onClose = { asking = null }) { name -> target?.let { shell.nzbs("Renamed.") { change("PATCH", "nzb-library/folders/${it.id}", NzbRename(name)) } } }
        BottomSheet("Order".takeIf { asking == "sort" }, { it }, { asking = null }) { Column(Modifier.padding(horizontal = Sizes.pad)) { Choice("Order", sorts, sort) { sort = it; asking = null } } }
        OwnNzbSheet(asking == "own") { asking = null }
        IconSheet(target?.takeIf { asking == "icon" }) { asking = null }
        DeedSheet(
            target?.name?.takeIf { asking == "folder" }, { if (asking == "folder") asking = null },
            listOfNotNull(
                Deed(Icons.Pencil, "Rename") { asking = "rename" }, Deed(Icons.Image, "Change its icon") { asking = "icon" },
                Deed(Icons.FolderMove, "Move it") { moving = setOf(Mark(true, target!!.id)) }.takeIf { here != null && !here.isDefault },
                Deed(Icons.Trash, "Delete it", danger = true) { shell.deleteNzbs(nzbs, emptyList(), listOf(target!!.id)) { shell.back() } }.takeIf { here != null && !here.isDefault },
            ),
        )
    }
}

/** Changes something in the library, and says so. */
fun Shell.nzbs(said: String?, work: suspend Api.() -> Unit) = run {
    // part of it may have been done even if it fails
    try { api.work() } finally { app.live.bump(Topic.NZBS) }
    if (said != null) say(said)
}

private fun Shell.deleteNzbs(nzbs: Nzbs, entries: List<Long>, folders: List<Long>, onDone: () -> Unit) {
    val within = folders.flatMap { nzbs.all(it) }.toSet()
    val left = nzbs.entries.count { it.folderId in within && it.id !in entries }
    val text = listOfNotNull(
        if (entries.isNotEmpty()) "${count(entries.size, "NZB leaves", "NZBs leave")} the library, and the moments saved in ${if (entries.size == 1) "it" else "them"} go too. You would have to find ${if (entries.size == 1) "it" else "them"} on an indexer again." else null,
        if (folders.isNotEmpty()) "${count(within.size, "folder")} will be gone." else null,
        if (left > 0) "The ${count(left, "NZB")} in there will move to ${nzbs.unsorted?.name ?: "the default folder"}." else null,
    ).joinToString(" ")
    question = Question("Delete ${parts(if (folders.isNotEmpty()) count(folders.size, "folder") else null, if (entries.isNotEmpty()) count(entries.size, "NZB") else null).replace(" · ", " and ")}?", text, "Delete", danger = true) {
        nzbs("Deleted.") { change("POST", "nzb-library/delete", NzbDeleteMany(entries, folders)) }
        onDone()
    }
}

fun Api.poster(entry: NzbEntry) = entry.posterVersion?.let { url("nzb-library/${entry.id}/poster", "v" to it) }
fun Api.image(image: ReleaseImage) = url("search/images/${image.id}")

private val offlineErrors = mapOf(
    "disk_full" to "the disk is full", "write_failed" to "the folder is not writable", "no_provider" to "no Usenet provider can be used", "providers_unavailable" to "the providers could not be asked",
    "unreadable" to "the NZB cannot be read", "files_missing" to "the files are gone",
)

@Composable
private fun States(e: NzbEntry, seen: EntryProgress?) {
    val copy = e.offline
    val tags = listOfNotNull(
        if (seen?.watched == true) "Watched" to Mood.GOOD else null,
        when (e.availability) { "ok" -> "All there" to Mood.GOOD; "partial" -> "Partly gone" to Mood.WARN; "expired" -> "Gone from Usenet" to Mood.WARN; else -> if (e.beyondRetention) "Older than kept" to Mood.WARN else null },
        when (copy?.state) { "queued" -> "Waiting" to Mood.BUSY; "downloading" -> "Downloading ${if (copy.total > 0) 100 * copy.done / copy.total else 0}%" to Mood.BUSY; "failed" -> "Download failed" to Mood.BAD; "done" -> if (copy.missing > 0) "On server, incomplete" to Mood.WARN else "On this server" to Mood.GOOD; else -> null },
    )
    if (tags.isNotEmpty()) Chips(Modifier.padding(top = 4.dp)) { for ((text, mood) in tags) MoodTag(text, mood) }
}

@Composable
private fun EntrySheet(nzbs: Nzbs, shown: NzbEntry?, onClose: () -> Unit, onMove: (Long) -> Unit, onSuggest: (Long) -> Unit) {
    val shell = shell
    val now = now
    val save = rememberSaver("application/x-nzb")
    var asking by remember { mutableStateOf<Pair<String, NzbEntry>?>(null) }
    BottomSheet(shown, { "Saved NZB" }, onClose) { old ->
        val e = nzbs.entries.firstOrNull { it.id == old.id } ?: old
        val seen = nzbs.seen[e.id]
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.tap(label = "Change the poster") { onClose(); asking = "poster" to e }) { Poster(shell.api.poster(e), 72.dp, Modifier.size(72.dp, 106.dp)) }
                Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                    Text(e.name, style = Type.row)
                    Muted(parts(size(e.postedBytes), e.indexer, nzbs.name(e.folderId)))
                    Muted(parts("saved ${ago(e.savedAt, now)}", e.lastPlayedAt?.let { "watched ${ago(it, now)}" }))
                    if (seen != null && seen.seconds > 0 && !seen.watched) Muted("At ${clock(seen.seconds)}${if (seen.duration > 0) " of ${clock(seen.duration)}" else ""}")
                    States(e, seen)
                    if (e.offline?.state == "failed") Muted("The download to the server failed: ${offlineErrors.of(e.offline.error)}.", color = look.danger)
                    if (e.availability == "partial") Muted("${number(e.missingArticles)} of ${number(e.checkedArticles)} articles asked about are gone.")
                }
            }
            if (e.here) Button("Watch", Modifier.fillMaxWidth(), Icons.Play, primary = true) { onClose(); shell.go(Page.Watch(Start.Entry(e.id))) }
            else Button(if (e.coming) "On its way to the server" else "Download to the server", Modifier.fillMaxWidth(), Icons.Disk, primary = true, enabled = !e.coming && !shell.busy) { shell.nzbs(COMING) { keep(e) } }
            Column {
                @Composable fun Do(icon: ImageVector, text: String, hint: String? = null, danger: Boolean = false, act: () -> Unit) = NavRow(text, hint, icon, if (danger) look.danger else look.accent, arrow = false) { onClose(); act() }
                if (e.availability == "partial" || e.availability == "expired") Do(Icons.Replace, "Find a replacement", "Searches your indexers for the same film or episode") { asking = "replace" to e }
                Do(Icons.Check, "Check it is still there", "Asks your Usenet providers") { shell.nzbs(null) { val next = make<NzbEntry>("POST", "nzb-library/${e.id}/check"); shell.say(when (next.availability) { "ok" -> "It is all there."; "partial" -> "Parts of it are gone."; "expired" -> "It is gone from Usenet."; else -> "The providers could not say." }) } }
                Do(Icons.Hidden, if (seen?.watched == true) "Mark as not watched" else "Mark as watched") { shell.nzbs(null) { change("PUT", "nzb-library/${e.id}/watched", WatchedIn(seen?.watched != true)) } }
                val again = e.here && (e.offline?.missing ?: 0) > 0
                if (again) Do(Icons.Disk, "Try the download again", "For the articles it lacks") { shell.nzbs("The server downloads it.") { make<NzbEntry>("PUT", "nzb-library/${e.id}/offline") } }
                if (e.offline != null) Do(Icons.Disk, "Remove from this server") { shell.nzbs("Its copy on the server is gone.") { delete("nzb-library/${e.id}/offline") } }
                Do(Icons.FolderMove, "Move to a folder") { onMove(e.id) }
                Do(Icons.Pencil, "Rename") { asking = "rename" to e }
                Do(Icons.Wand, "Suggest a name") { onSuggest(e.id) }
                Do(Icons.Image, "Poster") { asking = "poster" to e }
                Do(Icons.Send, "Send on", "To a download client, Sonarr or Radarr") { asking = "send" to e }
                Do(Icons.Download, "Save the NZB on this phone") { save("${e.name}.nzb", shell.api.url("nzb-library/${e.id}/download")) }
                Do(Icons.Trash, "Delete", danger = true) { shell.deleteNzbs(nzbs, listOf(e.id), emptyList()) { } }
            }
        }
    }
    val (what, e) = asking ?: return
    AskText(what == "rename", "Rename", "Name", e.name, onClose = { asking = null }) { name -> shell.nzbs("Renamed.") { change("PATCH", "nzb-library/${e.id}", NzbRename(name)) } }
    SendSheet(e.name.takeIf { what == "send" }, { asking = null }) { target -> send("POST", "nzb-library/${e.id}/send", buildJsonObject { put("target", target) }) }
    PosterSheet(nzbs.entries.firstOrNull { it.id == e.id }?.takeIf { what == "poster" }) { asking = null }
    ReplaceSheet(e.takeIf { what == "replace" }) { asking = null }
}

/** The library's entry of what a search has left. */
private suspend fun Api.saved(kept: KeptNzb): NzbEntry = make("POST", "kept-nzbs/${kept.key}/save")

@Composable
private fun KeptSheet(kept: KeptNzb?, onClose: () -> Unit) {
    val shell = shell
    val save = rememberSaver("application/x-nzb")
    DeedSheet(
        kept?.name, onClose,
        if (kept == null) emptyList() else listOf(
            Deed(Icons.Disk, "Download to the server") { shell.nzbs(COMING) { keep(saved(kept)) } },
            Deed(Icons.Bookmark, "Save to the library") { shell.nzbs("Saved to the library.") { saved(kept) } },
            Deed(Icons.Download, "Save the NZB on this phone") { save("${kept.name}.nzb", shell.api.url("kept-nzbs/${kept.key}/download")) },
        ),
    )
}

@Composable
private fun <T : Any> PosterGrid(modifier: Modifier, all: List<T>, key: (T) -> Any, name: (T) -> String, poster: (T) -> okhttp3.HttpUrl?, seen: (T) -> EntryProgress?, onClick: (T) -> Unit) = LazyVerticalGrid(
    GridCells.Adaptive(104.dp), modifier.fillMaxWidth(), contentPadding = PaddingValues(start = Sizes.edge, end = Sizes.edge, top = 4.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(14.dp), horizontalArrangement = Arrangement.spacedBy(10.dp),
) {
    items(all, key) { one ->
        Column(Modifier.tap { onClick(one) }.padding(4.dp), Arrangement.spacedBy(4.dp)) {
            Poster(poster(one), 130.dp, Modifier.fillMaxWidth().aspectRatio(2f / 3))
            seen(one)?.let { if (!it.watched && it.duration > 0 && it.seconds > 0) Bar(it.seconds.toFloat() / it.duration) }
            Text(name(one), style = Type.small.strong(), maxLines = 3, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun FindSheet(open: Boolean, find: Find, indexers: List<String>, onClose: () -> Unit, onChange: (Find) -> Unit) = BottomSheet(find.takeIf { open }, { "Filter all saved NZBs" }, onClose) { set ->
    fun any(text: String, values: List<String>) = listOf("" to text) + values.distinct().map { it to it }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(14.dp)) {
        Choice("Where from", listOf("all" to "Everything", "library" to "The library", "kept" to "Searches"), set.source) { onChange(set.copy(source = it)) }
        Toggle("Only those with pictures", set.pictures) { onChange(set.copy(pictures = it)) }
        Choice("Resolution", any("Any", resolutions.map { it.first }), set.resolution) { onChange(set.copy(resolution = it)) }
        Choice("Source", any("Any", origins.map { it.first }), set.origin) { onChange(set.copy(origin = it)) }
        Choice("Codec", any("Any", codecs.map { it.first }), set.codec) { onChange(set.copy(codec = it)) }
        Choice("Size", sizes.mapIndexed { i, s -> i to s.first }, set.size) { onChange(set.copy(size = it)) }
        if (indexers.isNotEmpty()) Choice("Indexer", any("Any", indexers), set.indexer) { onChange(set.copy(indexer = it)) }
        Button("Show", Modifier.fillMaxWidth(), primary = true, onClick = onClose)
    }
}

@Composable
private fun MoveSheet(nzbs: Nzbs, marks: Set<Mark>?, onClose: () -> Unit, onDone: () -> Unit) {
    val shell = shell
    BottomSheet(marks, { "Move ${it.size} to" }, onClose) { what ->
        val entries = what.filter { !it.folder }.map { it.id }
        val folders = what.filter { it.folder }.map { it.id }
        fun move(to: Long?) {
            onClose()
            onDone()
            // where each of them came from, to put it back
            val from = nzbs.entries.filter { it.id in entries }.groupBy({ it.folderId as Long? }, { Mark(false, it.id) }).toMutableMap()
            nzbs.folders.filter { it.id in folders }.forEach { from[it.parentId] = from[it.parentId].orEmpty() + Mark(true, it.id) }
            shell.nzbs(null) {
                shift(entries, folders, to)
                shell.toast = Toast("Moved to ${nzbs.name(to)}.", "Undo") {
                    shell.nzbs("Moved back.") { for ((place, marks) in from) shift(marks.filter { !it.folder }.map { it.id }, marks.filter { it.folder }.map { it.id }, place) }
                }
            }
        }
        Column(Modifier.padding(horizontal = Sizes.pad)) {
            if (entries.isEmpty()) NavRow("The top level", null, Icons.Library, arrow = false) { move(null) }
            @Composable fun Tree(parent: Long?, depth: Int) {
                for (f in nzbs.inside(parent)) {
                    if (nzbs.takes(entries, folders, f.id)) Box(Modifier.padding(start = 18.dp * depth)) { NavRow(f.name, null, leading = { FolderSign(f, 36.dp) }, arrow = false) { move(f.id) } }
                    if (f.id !in folders) Tree(f.id, depth + 1)
                }
            }
            Tree(null, 0)
        }
    }
}

private suspend fun Api.shift(entries: List<Long>, folders: List<Long>, to: Long?) = change("POST", "nzb-library/move", buildJsonObject {
    putJsonArray("entries") { entries.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } }
    putJsonArray("folders") { folders.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } }
    if (to == null) put("target", JsonNull) else put("target", to)
})

/** Names, folders and posters as the server reads them from the names of the releases. [ids] is empty for all of them. */
@Composable
private fun SuggestSheet(ids: List<Long>?, onClose: () -> Unit) {
    val shell = shell
    BottomSheet(ids, { "Suggested names and folders" }, onClose) { which ->
        var years by remember { mutableStateOf(false) }
        var rename by remember { mutableStateOf(true) }
        var folders by remember { mutableStateOf(true) }
        var posters by remember { mutableStateOf(true) }
        var off by remember { mutableStateOf(emptySet<Long>()) }
        val rule = if (years) "year" else "none"
        val loaded = remember(which, years) { Loaded<NzbSuggestPreview>() }
        LaunchedEffect(loaded) { loaded.load(shell) { shell.api.send("POST", "nzb-library/suggest", NzbSuggestRequest(which.ifEmpty { null }, rule)) } }
        fun acts(one: NzbSuggestion) = rename && one.suggestedName != null || folders && one.folderName != null || posters && one.posterTitleId != null
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(8.dp)) {
            Muted("Read from the names of the releases. Nothing changes until you apply it.")
            Toggle("Clean names", rename) { rename = it }
            Toggle("File into folders", folders, hint = "One folder for each series, for what is still unsorted") { folders = it }
            Toggle("One folder for the movies of each year", years) { years = it }
            Toggle("Posters from the library", posters, hint = "For those without one, if a title of the library fits") { posters = it }
            Await(loaded.value, loaded.trouble, {}) { found ->
                val able = found.items.filter(::acts)
                if (able.isEmpty()) return@Await Muted("There is nothing to suggest: the names are clean and filed already.")
                Column {
                    for (one in able.take(100)) Toggle(one.suggestedName?.takeIf { rename } ?: one.name, one.id !in off, hint = parts(one.name.takeIf { one.suggestedName != null && rename }, one.folderName?.takeIf { folders }?.let { if (one.folderId == null) "new folder: $it" else "folder: $it" }, "with a poster".takeIf { posters && one.posterTitleId != null })) { on -> off = if (on) off - one.id else off + one.id }
                    if (able.size > 100) Muted("And ${number(able.size - 100)} more.")
                    val chosen = able.filter { it.id !in off }.map { it.id }
                    Button("Apply to ${count(chosen.size, "NZB")}", Modifier.fillMaxWidth().padding(top = 8.dp), primary = true, enabled = chosen.isNotEmpty() && !shell.busy) {
                        shell.nzbs(null) {
                            val done = send<NzbSuggestApply, NzbSuggestResult>("POST", "nzb-library/suggest/apply", NzbSuggestApply(folders, chosen, rule, posters, rename))
                            onClose()
                            shell.say(parts("${number(done.renamed)} renamed", "${number(done.moved)} filed", if (done.foldersCreated > 0) count(done.foldersCreated, "new folder") else null, if (done.posters > 0) count(done.posters, "poster") else null, if (done.skipped > 0) "${number(done.skipped)} could not be done" else null).replace(" · ", ", ") + ".")
                        }
                    }
                }
            }
        }
    }
}

/** Another copy for one whose articles are gone. */
@Composable
private fun ReplaceSheet(entry: NzbEntry?, onClose: () -> Unit) {
    val shell = shell
    BottomSheet(entry, { "Find a replacement" }, onClose) { e ->
        var search by remember { mutableStateOf<String?>(null) }
        var found by remember { mutableStateOf<List<ReplacementCandidate>?>(null) }
        var trouble by remember { mutableStateOf<String?>(null) }
        val now = now
        LaunchedEffect(e.id) {
            try {
                val id = shell.api.make<SearchStarted>("POST", "nzb-library/${e.id}/replacement-search").id
                search = id
                while (shell.api.get<SearchState>("search/$id").state == "running") delay(1000)
                found = shell.api.send("POST", "nzb-library/${e.id}/replacements", ReplacementsIn(id))
            } catch (error: IOException) { trouble = error.message }
        }
        fun take(rows: List<Long>) = shell.nzbs(null) {
            var last: IOException? = null
            for (row in rows) try {
                send<ReplaceIn, NzbEntry>("POST", "nzb-library/${e.id}/replace", ReplaceIn(row, search.orEmpty()))
                onClose()
                shell.say("Replaced. It plays from the new NZB now.")
                return@nzbs
            } catch (error: IOException) { last = error }
            throw last ?: IOException("There is nothing to try.")
        }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(10.dp)) {
            Label(e.name)
            Muted("Your indexers are searched for this film or episode. A release you pick is checked against your providers first. The entry keeps its name, folder, poster and place.")
            val all = found
            if (trouble != null) Notice(trouble!!, danger = true)
            else if (all == null) Muted("Searching your indexers…")
            else if (all.isEmpty()) Muted("No other release of it was found.")
            else {
                Button("Take the best", Modifier.fillMaxWidth(), primary = true, enabled = !shell.busy) { take(all.take(3).map { it.row }) }
                Column { for (one in all) NavRow(one.title, parts(one.indexer, size(one.size), one.published?.let { ago(it, now) }), Icons.Doc, arrow = false) { if (!shell.busy) take(listOf(one.row)) } }
            }
        }
    }
}

@kotlinx.serialization.Serializable class SearchState(val state: String = "")

/** Sends a release to a download client, or pushes it to Sonarr or Radarr. */
@Composable
fun SendSheet(name: String?, onClose: () -> Unit, send: suspend Api.(kotlinx.serialization.json.JsonObject) -> SendResult) {
    val shell = shell
    BottomSheet(name, { "Send on" }, onClose) { title ->
        val targets = rememberLoaded<SendTargets>("send targets", Topic.SETUP, Topic.INSTANCES) { get("send-targets") }
        var origin by remember(targets.value?.origin) { mutableStateOf(targets.value?.origin ?: shell.home.link.server.trimEnd('/')) }
        var said by remember { mutableStateOf<SendResult?>(null) }
        fun go(target: kotlinx.serialization.json.JsonObject) = shell.run {
            val answer = shell.api.send(target)
            said = answer
            if (answer.ok && answer.approved != false) { onClose(); shell.say(answer.message.ifEmpty { "Sent." }) }
        }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Label(title)
            said?.let { Notice(parts(it.message, it.rejections.joinToString(", ")), danger = !it.ok) }
            Await(targets) { all ->
                if (all.clients.isEmpty() && all.arrs.isEmpty()) return@Await Muted("There is nothing to send to. Add a download client under Connections, or allow release pushes in the settings of an instance.")
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (one in all.clients) NavRow(one.name, if (one.kind == "nzbget") "NZBGet" else "SABnzbd", Icons.Download) { go(buildJsonObject { put("kind", "client"); put("id", one.id) }) }
                    if (all.arrs.isNotEmpty()) {
                        for (one in all.arrs) NavRow(one.name, "${app(one.kind)}, release push", Icons.Server) { go(buildJsonObject { put("kind", "arr"); put("id", one.id); if (origin.isNotBlank() && origin != all.origin) put("origin", origin.trim()) }) }
                        Field(origin, { origin = it }, "Address at which Sonarr and Radarr reach Predatarr", typed = Typed.ADDRESS, last = true)
                        Muted("A push skips the search of Sonarr or Radarr: you pick the release. They still check it against their profile, and say why if they refuse it.")
                    }
                }
            }
        }
    }
}

/** Adds an NZB somebody has to the library. */
@Composable
fun OwnNzbSheet(open: Boolean, onClose: () -> Unit) {
    val shell = shell
    BottomSheet("Add your own NZB".takeIf { open }, { it }, onClose) {
        var from by remember { mutableIntStateOf(0) }
        var text by remember { mutableStateOf("") }
        var address by remember { mutableStateOf("") }
        var name by remember { mutableStateOf("") }
        var file by remember { mutableStateOf<String?>(null) }
        var proxy by remember { mutableStateOf<Long?>(null) }
        var download by remember { mutableStateOf(true) }
        val proxies = rememberLoaded<List<Named>>("proxy names", Topic.SETUP) { get("proxies") }.value.orEmpty()
        val choose = rememberChooser("*/*", most = 16 * 1024 * 1024) { chosen ->
            val read = chosen.bytes.decodeToString()
            if ("<nzb" !in read) throw IOException("That file is not an NZB.")
            text = read
            file = chosen.name
            if (name.isBlank()) name = chosen.name.removeSuffix(".nzb").take(255)
        }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Segments(listOf("File", "Address", "Text"), from) { from = it }
            when (from) {
                0 -> Button(file ?: "Choose a file", Modifier.fillMaxWidth(), Icons.File) { choose() }
                1 -> {
                    Field(address, { address = it }, "Address", placeholder = "https://", hint = "It has to be public, and https.", typed = Typed.ADDRESS)
                    if (proxies.isNotEmpty()) Pick("Proxy", listOf<Pair<Long?, String>>(null to "None") + proxies.map { it.id to it.name }, proxy) { proxy = it }
                }
                else -> Field(text, { text = it; file = null }, "The text of the NZB", lines = 5)
            }
            Field(name, { name = it.take(255) }, "Name", hint = "Without one, that of the first file is taken.", last = true)
            Toggle("Download it to the server", download, hint = "Everything it lists, from your Usenet providers. Only then can it be watched.") { download = it }
            Button("Add", Modifier.fillMaxWidth(), Icons.Plus, primary = true, enabled = !shell.busy && if (from == 1) address.isNotBlank() else text.isNotBlank()) {
                shell.nzbs("It is in the NZB library.") {
                    val body = if (from == 1) AddOwnIn(name = name.ifBlank { null }, url = address.trim(), proxy = proxy) else AddOwnIn(name = name.ifBlank { null }, text = text)
                    val entry = send<AddOwnIn, NzbEntry>("POST", "nzb-library/own", body)
                    if (download) keep(entry)
                    onClose()
                }
            }
        }
    }
}

// ---- pictures ----

@Composable
private fun PosterSheet(entry: NzbEntry?, onClose: () -> Unit) {
    val shell = shell
    val latest by rememberUpdatedState(entry)
    val choose = rememberChooser("image/*") { file ->
        val id = latest?.id ?: return@rememberChooser
        shell.api.send<NzbImageUpload, NzbEntry>("PUT", "nzb-library/$id/poster", NzbImageUpload(hex(shrunk(file.bytes, 720))))
        shell.app.live.bump(Topic.NZBS)
        shell.say("The poster is set.")
    }
    BottomSheet(entry, { "Poster" }, onClose) { e ->
        Column(Modifier.fillMaxWidth().padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
            Poster(shell.api.poster(e), 200.dp, Modifier.size(200.dp, 300.dp))
            Muted("While a stream plays, you can also take its picture as the poster.")
            Button(if (e.posterVersion == null) "Choose an image" else "Choose another image", Modifier.fillMaxWidth(), Icons.Image, primary = true) { choose() }
            if (e.posterVersion != null) Button("Remove it", Modifier.fillMaxWidth(), Icons.Trash, danger = true) { shell.nzbs("The poster is gone.") { make<NzbEntry>("DELETE", "nzb-library/${e.id}/poster") } }
        }
    }
}

/** An image as the server takes it: no larger than [side] on its longer side. */
suspend fun shrunk(bytes: ByteArray, side: Int): ByteArray = withContext(Dispatchers.Default) {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth <= 0) throw IOException("This file cannot be read as an image.")
    val rough = Integer.highestOneBit((maxOf(bounds.outWidth, bounds.outHeight) / side).coerceAtLeast(1))
    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = rough }) ?: throw IOException("This file cannot be read as an image.")
    small(bitmap, side)
}

fun small(bitmap: Bitmap, side: Int): ByteArray {
    val scale = (side.toFloat() / maxOf(bitmap.width, bitmap.height)).coerceAtMost(1f)
    val fit = Bitmap.createScaledBitmap(bitmap, (bitmap.width * scale).toInt().coerceAtLeast(1), (bitmap.height * scale).toInt().coerceAtLeast(1), true)
    @Suppress("DEPRECATION") val form = if (android.os.Build.VERSION.SDK_INT >= 30) Bitmap.CompressFormat.WEBP_LOSSY else Bitmap.CompressFormat.WEBP
    return ByteArrayOutputStream().also { fit.compress(form, 82, it) }.toByteArray()
}

fun hex(bytes: ByteArray): String = buildString(bytes.size * 2) { for (b in bytes) { append("0123456789abcdef"[b.toInt() shr 4 and 15]); append("0123456789abcdef"[b.toInt() and 15]) } }

/** The icons somebody can choose for a folder: all of Lucide, by the names the web interface knows them by. */
object FolderIcons {
    private var lines: Map<String, List<String>>? = null
    private val made = mutableMapOf<String, ImageVector>()

    @Synchronized fun names(context: android.content.Context): Map<String, List<String>> = lines ?: context.assets.open("folder-icons.txt").bufferedReader().useLines { all -> all.associate { line -> line.split('|').let { it[0] to it.drop(1) } } }.also { lines = it }
    @Synchronized fun icon(context: android.content.Context, name: String): ImageVector? = made[name] ?: names(context)[name]?.let { Icons.of(name, it) }?.also { made[name] = it }
}

@Composable
fun FolderSign(folder: NzbFolder, side: Dp) {
    val context = LocalContext.current
    val shell = shell
    if (folder.imageVersion != null) return Poster(shell.api.url("nzb-library/folders/${folder.id}/image", "v" to folder.imageVersion), side, Modifier.size(side), Icons.Folder)
    IconTile(folder.icon?.let { FolderIcons.icon(context, it) } ?: Icons.Folder, side)
}

@Composable
private fun IconSheet(folder: NzbFolder?, onClose: () -> Unit) {
    val shell = shell
    val context = LocalContext.current
    val latest by rememberUpdatedState(folder)
    val choose = rememberChooser("image/*") { file ->
        val id = latest?.id ?: return@rememberChooser
        shell.api.send<NzbImageUpload, NzbFolder>("PUT", "nzb-library/folders/$id/image", NzbImageUpload(hex(shrunk(file.bytes, 256))))
        shell.app.live.bump(Topic.NZBS)
        onClose()
    }
    BottomSheet(folder, { "Icon of ${it.name}" }, onClose) { f ->
        var q by remember { mutableStateOf("") }
        val names = remember { FolderIcons.names(context).keys.map { it to it.replace(Regex("([a-z])([A-Z0-9])"), "$1 $2").lowercase() } }
        val words = q.lowercase().split(' ').filter(String::isNotBlank)
        val found = names.filter { (_, name) -> words.all { it in name } }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Own image", Modifier.weight(1f), Icons.Image) { choose() }
                Button("Plain", Modifier.weight(1f), Icons.Folder, enabled = f.icon != null || f.imageVersion != null) { onClose(); shell.nzbs(null) { make<NzbFolder>("DELETE", "nzb-library/folders/${f.id}/icon") } }
            }
            Field(q, { q = it }, "Search ${number(names.size)} icons", placeholder = "film, star, heart", last = true)
            Chips { for ((name, said) in found.take(72)) FolderIcons.icon(context, name)?.let { icon -> IconButton(icon, said, ground = if (f.icon == name) look.accentSoft else look.surface) { onClose(); shell.nzbs(null) { send<NzbFolderIcon, NzbFolder>("PUT", "nzb-library/folders/${f.id}/icon", NzbFolderIcon(name)) } } } }
            if (found.size > 72) Muted("Search to see the other ${number(found.size - 72)}.")
        }
    }
}

/** The pictures of a release, one after the other, over the whole screen. */
@Composable
fun PictureViewer(name: String?, images: List<ReleaseImage>, onClose: () -> Unit, onWatch: (() -> Unit)? = null, onKeep: (() -> Unit)? = null) {
    val shell = shell
    Layer(name?.let { it to images }, onClose) { (title, all), way ->
        Column(Modifier.fillMaxSize().background(Color.Black.copy(alpha = way.at)).windowInsetsPadding(WindowInsets.safeDrawing)) {
            val pager = rememberPagerState { all.size }
            Row(Modifier.padding(Sizes.edge), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Text(title, Modifier.weight(1f), Color.White, Type.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (onWatch != null) IconButton(Icons.Play, "Watch", tint = Color.White) { onClose(); onWatch() }
                if (onKeep != null) IconButton(Icons.Disk, "Download to the server", tint = Color.White) { onClose(); onKeep() }
                IconButton(Icons.Close, "Close", tint = Color.White, onClick = onClose)
            }
            HorizontalPager(pager, Modifier.weight(1f)) { at -> WholePicture(shell.api.image(all[at])) }
            if (all.size > 1) Text("${pager.currentPage + 1} of ${all.size}", Modifier.align(Alignment.CenterHorizontally).padding(12.dp), Color.White, Type.muted)
        }
    }
}

/** A picture as large as there is room, not cut. */
@Composable
fun WholePicture(url: okhttp3.HttpUrl) {
    val shell = shell
    var picture by remember(url) { mutableStateOf(shell.app.pictures.known(url, 1600)) }
    LaunchedEffect(url) { if (picture == null) picture = shell.app.pictures.load(shell.api, url, 1600) }
    Box(Modifier.fillMaxSize(), Alignment.Center) { picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) } ?: Text("Loading…", color = Color.White) }
}
