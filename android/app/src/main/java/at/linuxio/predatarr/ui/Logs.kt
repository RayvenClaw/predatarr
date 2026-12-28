package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.gen.LogEntry
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

// The log of the server: what it writes now, and the warnings and errors that survive a restart.

private const val MOST = 2000
private const val FIRST = 300
private val from = listOf("error" to "Errors", "warn" to "Warnings and up", "info" to "Info and up", "debug" to "Debug and up")

/** Adds what came to what is shown, newest first. A server that has restarted counts from 1 again, and then only what came counts. */
internal fun joined(shown: List<LogEntry>, came: List<LogEntry>, restarted: Boolean): List<LogEntry> {
    val top = if (restarted) -1 else shown.firstOrNull()?.seq ?: -1
    val fresh = came.filter { it.seq > top }.sortedByDescending { it.seq }
    return if (restarted) fresh else if (fresh.isEmpty()) shown else (fresh + shown).take(MOST)
}

private fun LogEntry.mood() = when (level) { "error" -> Mood.BAD; "warn" -> Mood.WARN; "info" -> Mood.BUSY; else -> Mood.QUIET }
private fun LogEntry.fields() = (fields as? JsonObject).orEmpty().map { (name, value) -> name to ((value as? JsonPrimitive)?.contentOrNull ?: value.toString()) }

@Composable
fun LogsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    var kept by rememberSaveable { mutableStateOf(false) }
    var level by rememberSaveable { mutableStateOf("info") }
    var typed by rememberSaveable { mutableStateOf("") }
    var q by rememberSaveable { mutableStateOf("") }
    var live by rememberSaveable { mutableStateOf(true) }
    var opened by remember { mutableStateOf<LogEntry?>(null) }
    val save = rememberSaver("application/x-ndjson")
    LaunchedEffect(typed) { if (typed.trim() != q) { delay(300); q = typed.trim().take(200) } }
    val least = if (kept && level != "error") "warn" else level
    TopBar("Logs", { shell.back() }) {
        if (!kept) IconButton(if (live) Icons.Pause else Icons.Play, if (live) "Hold the list still" else "Go on") { live = !live }
        IconButton(Icons.Download, "Save these lines") { save("predatarr-logs.ndjson", shell.api.url("logs/download", "level" to least, "q" to q, "source" to if (kept) "stored" else null)) }
    }
    Segments(listOf("Live", "Kept across restarts"), if (kept) 1 else 0, Modifier.padding(horizontal = Sizes.edge, vertical = 8.dp)) { kept = it == 1 }
    SearchBar(typed, "Messages, targets and fields") { typed = it }
    ChipLine(Modifier.padding(vertical = 8.dp)) { for ((code, name) in from) if (!kept || code == "error" || code == "warn") Chip(name, code == least) { level = code } }
    if (kept) {
        val list = rememberPaged<LogEntry>("logs $least $q", id = { it.seq }) { before ->
            val page = get<List<LogEntry>>("logs/stored", "level" to least, "limit" to 200, "q" to q, "before" to before)
            Chunk(page.sortedByDescending { it.seq }, page.minOfOrNull { it.seq }?.takeIf { page.size == 200 }?.toString())
        }
        LongList(list, { it.seq }, { Empty(Icons.Log, "No lines", if (q.isEmpty()) "No warning or error is kept." else "Nothing fits this search.") }, Modifier.weight(1f)) { e, first, last -> LogRow(e, first, last) { opened = e } }
    } else {
        var lines by remember(level, q) { mutableStateOf<List<LogEntry>?>(null) }
        var trouble by remember(level, q) { mutableStateOf<String?>(null) }
        val state = rememberLazyListState()
        val held = live
        LaunchedEffect(level, q, held) {
            while (lines == null || held) {
                try {
                    val shown = lines
                    val top = shown?.firstOrNull()?.seq
                    if (shown == null || top == null) lines = joined(emptyList(), shell.api.get("logs", "level" to level, "q" to q, "limit" to FIRST), true)
                    else {
                        val came: List<LogEntry> = shell.api.get("logs", "level" to level, "q" to q, "limit" to 1000, "after" to top)
                        // nothing new, or the server counts from 1 again
                        val newest = if (came.isEmpty()) shell.api.get<List<LogEntry>>("logs", "level" to level, "q" to q, "limit" to 1).lastOrNull() else null
                        val restarted = newest != null && (newest.seq < top || newest.seq == top && newest.ts != shown.first().ts)
                        val stays = state.firstVisibleItemIndex == 0 && state.firstVisibleItemScrollOffset == 0
                        lines = if (restarted) joined(shown, shell.api.get("logs", "level" to level, "q" to q, "limit" to FIRST), true) else joined(shown, came, false)
                        if (stays && came.isNotEmpty()) state.requestScrollToItem(0)
                    }
                    trouble = null
                } catch (e: IOException) { trouble = e.message }
                delay(3000)
            }
        }
        val all = lines
        if (all == null) Await(null, trouble, { live = true }, Modifier.weight(1f)) { _: List<LogEntry> -> }
        else if (all.isEmpty()) Column(Modifier.weight(1f)) { Empty(Icons.Log, "No lines", if (q.isEmpty()) "New lines appear here as they are written." else "Nothing fits this search.") }
        else LazyColumn(Modifier.weight(1f).fillMaxWidth(), state, PaddingValues(top = 8.dp, bottom = 24.dp)) {
            itemsIndexed(all, { _, e -> e.seq }) { at, e -> LogRow(e, at == 0, at == all.lastIndex) { opened = e } }
        }
        if (all != null && trouble != null) Notice(trouble.orEmpty(), title = "No new lines at the moment")
    }
    val copy = rememberCopy()
    BottomSheet(opened, { it.target }, { opened = null }) { e ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(8.dp)) {
            Text(e.message)
            Fact("When", moment(e.ts / 1000)); Fact("Level", e.level.upper())
            for ((name, value) in e.fields()) Fact(name, value)
            Button("Copy the line", Modifier.fillMaxWidth(), Icons.Copy) { copy("${java.time.Instant.ofEpochMilli(e.ts)} ${e.level.uppercase()} ${e.target} ${e.message} ${e.fields().joinToString(" ") { "${it.first}=${it.second}" }}", "Copied.") }
        }
    }
}

private val timeOfDay = java.time.format.DateTimeFormatter.ofPattern("HH:mm:ss")
private val dayAndTime = java.time.format.DateTimeFormatter.ofPattern("d MMM HH:mm:ss")

@Composable
private fun LogRow(e: LogEntry, first: Boolean, last: Boolean, onClick: () -> Unit) = CardRow(first, last, onClick = onClick) {
    Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
        val at = java.time.Instant.ofEpochMilli(e.ts).atZone(java.time.ZoneId.systemDefault())
        Muted(parts((if (at.toLocalDate() == java.time.LocalDate.now()) timeOfDay else dayAndTime).format(at), e.target))
        Text(e.message, style = Type.small, maxLines = 4)
        e.fields().takeIf { it.isNotEmpty() }?.let { f -> Muted(f.joinToString("  ") { "${it.first}=${it.second}" }.take(200)) }
    }
    if (e.level != "info") MoodTag(e.level.upper(), e.mood())
}
