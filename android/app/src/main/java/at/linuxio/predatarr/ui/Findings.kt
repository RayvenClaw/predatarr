package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.activity.compose.BackHandler
import at.linuxio.predatarr.data.Affected
import at.linuxio.predatarr.data.Check
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Item
import at.linuxio.predatarr.data.ItemActions
import at.linuxio.predatarr.data.ItemDetail
import at.linuxio.predatarr.data.Stats
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.Trace
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import at.linuxio.predatarr.data.Page as Answer

/** What the findings show. */
data class FindingsView(val status: Set<String> = setOf("violation", "missing"), val kind: String? = null, val instance: Long? = null, val q: String = "", val sort: String = "title")

private val sorts = listOf("title" to "Title", "-added" to "Newest first", "last_searched" to "Searched longest ago", "-last_searched" to "Searched last")

@Composable
fun FindingsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val view = shell.findings
    var chosen by remember { mutableStateOf<Set<Long>>(emptySet()) }
    var filtering by remember { mutableStateOf(false) }
    val stats = rememberLoaded<List<Stats>>("stats", Topic.ITEMS) { get("stats") }.value.orEmpty().filter { view.instance == null || it.instanceId == view.instance }
    MainBar("Findings")
    SearchBar(view.q, "Search the findings") { shell.findings = view.copy(q = it) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        val set = listOfNotNull(view.kind, view.instance, view.sort.takeIf { it != "title" }).size
        Chip(if (set > 0) "Filter · $set" else "Filter", set > 0, Icons.Filter) { filtering = true }
        for ((code, word) in STATUS.entries.sortedBy { listOf("violation", "missing", "unknown", "ok", "ignored", "excluded").indexOf(it.key) }) {
            val n = stats.sumOf { it.statuses[code] ?: 0 }
            val on = code in view.status
            // without any status the server would show all of them, and the chips would say none
            Chip(if (n > 0) "$word ${number(n)}" else word, on) { shell.findings = view.copy(status = (if (on) view.status - code else view.status + code).ifEmpty { setOf(code) }) }
        }
    }
    // not for every letter
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (view.q != q) { delay(300); q = view.q } }
    val asked = view.copy(q = q)
    LaunchedEffect(asked) { chosen = emptySet() }
    val list = rememberPaged<Item>("findings $asked", Topic.ITEMS, id = { it.id }) { after ->
        get<Answer<Item>>("items", "status" to asked.status.joinToString(","), "kind" to asked.kind, "instance" to asked.instance, "q" to asked.q, "sort" to asked.sort, "cursor" to after, "limit" to 50)
            .let { Chunk(it.items, it.nextCursor) }
    }
    LongList(
        list, { it.id }, {
            if (asked.q.isEmpty() && asked.kind == null && asked.status == FindingsView().status) Empty(Icons.Check, "Nothing to fix", "Every movie and episode has what its target asks for.")
            else Empty(Icons.Search, "Nothing found", "Nothing fits the search and the chips above.")
        }, Modifier.weight(1f),
    ) { item, first, last ->
        ItemRow(item, first, last, if (chosen.isEmpty()) null else item.id in chosen, onHold = { chosen = chosen + item.id }) {
            if (chosen.isEmpty()) shell.go(Page.OneItem(item.id)) else chosen = if (item.id in chosen) chosen - item.id else chosen + item.id
        }
    }
    if (chosen.isNotEmpty()) {
        BackHandler { chosen = emptySet() }
        fun act(action: String) { shell.act(action, chosen.toList()); chosen = emptySet() }
        ToolBar(
            listOf(
                Tool(Icons.Hunt, "Hunt ${chosen.size}", "Hunt the ${chosen.size} chosen") { act("hunt") },
                if (list.paged.items.orEmpty().filter { it.id in chosen }.all { it.status == "ignored" }) Tool(Icons.Hidden, "Stop ignoring") { act("unignore") } else Tool(Icons.Hidden, "Ignore", "Ignore the chosen") { act("ignore") },
                Tool(Icons.Refresh, "Start over", "Forget earlier searches of the chosen") { act("reset") },
                Tool(Icons.Close, "Cancel") { chosen = emptySet() },
            ),
        )
    }
    FilterSheet(filtering, view) { filtering = false }
}

@Composable
private fun FilterSheet(open: Boolean, view: FindingsView, onClose: () -> Unit) {
    val shell = shell
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    BottomSheet(view.takeIf { open }, { "Filter" }, onClose) { set ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
            Choice("What is wrong", listOf(null to "All") + KIND.entries.filter { it.key != "missing" }.map { it.key to it.value }, set.kind) { shell.findings = set.copy(kind = it) }
            if (instances.size > 1) Choice("Where", listOf(null to "All") + instances.map { it.id to it.name }, set.instance) { shell.findings = set.copy(instance = it) }
            Choice("Order", sorts, set.sort) { shell.findings = set.copy(sort = it) }
            Button("Show", Modifier.fillMaxWidth(), primary = true, onClick = onClose)
        }
    }
}

/** One of a few, as chips below their name. */
@Composable
fun <T> Choice(name: String, options: List<Pair<T, String>>, current: T, onPick: (T) -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    CardTitle(name)
    Chips { for ((value, word) in options) Chip(word, value == current) { onPick(value) } }
}

/** How an item is, in one word and its colour. */
fun mood(status: String?) = when (status) {
    "ok" -> Mood.GOOD
    "violation" -> Mood.WARN
    "missing" -> Mood.BAD
    else -> Mood.QUIET
}

/** What is wrong with it: "Audio, Subtitles". */
fun Item.fault() = if (status == "violation") kinds.joinToString(", ") { KIND.of(it) }.ifEmpty { STATUS.of(status) } else STATUS.of(status)

@Composable
fun ItemRow(item: Item, first: Boolean, last: Boolean, chosen: Boolean? = null, onHold: (() -> Unit)? = null, onClick: () -> Unit) {
    val shell = shell
    CardRow(first, last, chosen = chosen, onHold = onHold, onClick = onClick) {
        Poster(if (item.hasPoster) shell.api.url("items/${item.id}/poster") else null, 44.dp, posterSize, if (item.media == "episode") Icons.Tv else Icons.Film)
        Lines(item.name(), item.episodeTitle, parts(item.instanceName, item.quality, if (item.blockedReason != null) "Blocked" else HUNT_STATE.of(item.huntState).takeIf { item.huntState !in listOf("", "idle") }))
        if (chosen == true) Pic(Icons.Check, look.accentText) else MoodTag(item.fault(), mood(item.status))
    }
}

/** Hunts, ignores and so on, and says what came of it. */
fun Shell.act(action: String, ids: List<Long>): Job = run {
    val n = api.post<ItemActions, Affected>("items/actions", ItemActions(action, ids)).affected
    app.live.bump(Topic.ITEMS)
    val items = count(n, "item")
    toast = when (action) {
        "hunt" -> Toast(if (n == 0) "There is nothing to hunt for." else "$items queued to be searched.")
        "ignore" -> Toast("$items ignored.", "Undo") { act("unignore", ids) }
        "unignore" -> Toast("$items not ignored any more.")
        "reset" -> Toast("Earlier searches of $items forgotten.")
        else -> Toast(if (n == 0) "Nothing to read anew." else "$items will be read anew.")
    }
}

@Composable
fun ItemPage(id: Long) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val loaded = rememberLoaded<ItemDetail>("item $id", Topic.ITEMS, Topic.HUNTS) { get("items/$id") }
    val detail = loaded.value
    // while it runs there is no word from the server that it has ended
    val checking = detail?.releaseCheck?.run { running || queued } == true
    LaunchedEffect(checking) { while (checking) { delay(2000); loaded.again() } }
    SubPage(
        if (detail?.item?.media == "movie") "Movie" else "Episode",
        foot = if (detail == null) null else ({ ItemTools(detail) }),
    ) { Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { ItemCards(it) } } }
}

@Composable
private fun ItemTools(detail: ItemDetail) {
    val shell = shell
    val item = detail.item
    ToolBar(
        listOfNotNull(
            Tool(Icons.Hunt, "Hunt", "Search for a better file") { shell.act("hunt", listOf(item.id)) }.takeIf { item.status in listOf("violation", "missing") },
            if (item.status == "ignored") Tool(Icons.Hidden, "Stop ignoring") { shell.act("unignore", listOf(item.id)) } else Tool(Icons.Hidden, "Ignore") { shell.act("ignore", listOf(item.id)) },
            Tool(Icons.Refresh, "Start over", "Forget earlier searches") { shell.act("reset", listOf(item.id)) }.takeIf { item.attempts > 0 },
            Tool(Icons.Doc, "Read file", "Let the instance read the file anew") { shell.act("rescan", listOf(item.id)) }.takeIf { detail.file != null },
        ),
    )
}

@Composable
private fun ItemCards(detail: ItemDetail) {
    val shell = shell
    val now = now
    val item = detail.item
    val context = LocalContext.current
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Poster(if (item.hasPoster) shell.api.url("items/${item.id}/poster") else null, 88.dp, Modifier.size(88.dp, 130.dp), if (item.media == "episode") Icons.Tv else Icons.Film)
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Text(item.name(), color = look.text, style = Type.title)
                if (item.episodeTitle != null) Label(item.episodeTitle)
                Muted(parts(item.instanceName, detail.target?.name?.let { "target $it" }))
                Chips {
                    MoodTag(STATUS.of(item.status), mood(item.status))
                    if (item.status == "violation") for (kind in item.kinds) Tag(KIND.of(kind))
                }
            }
        }
    }
    if (item.blockedReason != null) Notice(BLOCKED.of(item.blockedReason), title = "A hunt cannot fix it now")
    for (warning in detail.warnings.filter { it != item.blockedReason }) Notice(WARNING.of(warning), Icons.Info)
    Why(detail)
    detail.file?.let { file ->
        Card(spacing = 2.dp, title = "The file") {
            Fact("Quality", parts(file.quality.name, "score ${file.cfScore}"))
            FactIf("Audio", file.audio?.joinToString(", ") { language(it.lang ?: it.raw) })
            FactIf("Subtitles", (file.embeddedSubs.orEmpty().map { language(it.lang ?: it.raw) } + file.externalSubs.orEmpty().map { "${language(it.lang ?: "und")} (file)" }).distinct().joinToString(", "))
            Fact("Name", file.relativePath)
            Fact("Size", size(file.size))
        }
    }
    val hunt = detail.hunt
    Card(spacing = 2.dp, title = "The hunt") {
        Fact("State", HUNT_STATE.of(hunt.state).ifEmpty { "Idle" })
        Fact("Searches", if (hunt.attempts == 0) "None yet" else "${number(hunt.attempts)}, the last one ${ago(hunt.lastSearchedAt, now)}")
        if (hunt.cooldownUntil != null && hunt.cooldownUntil > now) Fact("Next one", "Not before ${ago(hunt.cooldownUntil, now, true).removePrefix("in ").let { if (it == "a moment") "a moment" else "$it from now" }}")
        if (hunt.note != null) Fact("Last result", HUNT_NOTE.of(hunt.note))
        if (hunt.ignoredUntil != null) Fact("Ignored", if (forEver(hunt.ignoredUntil)) "For good" else "Until ${day(hunt.ignoredUntil)}")
        FactIf("Because", hunt.ignoreReason)
    }
    if (item.status in listOf("violation", "missing")) ReleaseCheck(detail)
    TextButton("Everything about it in the web interface") { shell.site(context, "/findings?item=${item.id}") }
}

private fun tri(result: String?) = when (result) { "pass" -> "yes"; "fail" -> "no"; else -> "can't tell" }

/** What the target asks for, and what of it is there. */
@Composable
private fun Why(detail: ItemDetail) {
    val trace: Trace = detail.trace
    val lines = buildList {
        trace.alternatives.forEachIndexed { at, alternative ->
            val head = if (trace.alternatives.size > 1) "Choice ${at + 1}: " else ""
            for (clause in alternative.clauses) add("$head${KIND.of(clause.clause)}, ${if (clause.mode == "all_of") "all of" else "any of"}" to clause.langs.joinToString(", ") { "${wanted(it.want)}: ${tri(it.result)}" })
        }
        trace.quality?.let { q ->
            if (q.minResolution != null) add("At least ${q.minResolution}p" to "It has ${q.resolution}p")
            if (q.minCfScore != null) add("Score of at least ${q.minCfScore}" to "It has ${q.cfScore ?: "none"}")
            if (q.cutoffNotMet) add("Cutoff of the profile" to "Not reached")
        }
        trace.excluded?.let { add("Skipped" to skipped.of(it).replaceFirstChar(Char::uppercase)) }
    }
    if (lines.isEmpty() && !trace.mediaInfoMissing && !trace.subtitlesUnclear) return
    Card(spacing = 2.dp, title = "What the target asks for") {
        for ((name, value) in lines) Fact(name.replaceFirstChar(Char::uppercase), value)
        if (trace.mediaInfoMissing) Muted(WARNING.of("media_info_missing"))
        if (trace.subtitlesUnclear) Muted(WARNING.of("subtitles_unclear"))
    }
}

private val skipped = mapOf(
    "tag" to "a tag excludes it", "unmonitored" to "it is unmonitored in Sonarr or Radarr", "unreleased" to "it is not released yet", "no_target" to "its instance has no target for it",
)

private val checkErrors = SYNC_ERROR + mapOf(
    "search_cap_reached" to "The hourly or daily search limit is used up.", "nothing_to_fix" to "This item has nothing to fix.", "indexers_unavailable" to "No indexer linked to the instance can search right now.",
    "no_target" to "This item has no target.", "internal" to "The check failed. The logs say more.",
)

/** Is a fix out there? A look at what the instance finds, without taking anything. */
@Composable
private fun ReleaseCheck(detail: ItemDetail) {
    val shell = shell
    val now = now
    val check = detail.releaseCheck
    val running = check.running || check.queued
    Card(title = "Is a better release out there?") {
        if (check.error != null && !running) Text(checkErrors.of(check.error), color = look.danger, style = Type.tab)
        check.last?.let { last ->
            val (title, text) = verdict(last)
            Text(title, color = look.text, style = Type.row)
            Muted(text)
            for (rejection in last.rejections.take(4)) Muted("${rejection.reason} (${rejection.count}×)")
            last.best?.let { Fact(if (it.rejected) "Best one, but rejected" else "Best one", it.title); Muted(parts(it.indexer, it.quality, it.languages.joinToString(", "), size(it.size))) }
            Muted("Checked ${ago(last.checkedAt, now)}${if (last.current) "" else ", out of date"}")
        }
        Button(if (running) "Searching…" else if (check.last != null) "Check again" else "Check", Modifier.fillMaxWidth(), Icons.Search, enabled = !running) {
            shell.run { shell.api.order("items/${detail.item.id}/release-check"); shell.app.live.bump(Topic.ITEMS) }
        }
        Muted("Counts as one search toward your limits. Nothing is downloaded.")
    }
}

private fun verdict(check: Check): Pair<String, String> {
    val found = count(check.total, "release")
    return when (check.verdict) {
        "fixable" -> "A fix is out there." to "Of $found, ${number(check.grabbable)} would fix it and ${if (check.grabbable == 1) "is" else "are"} acceptable. A hunt can take one."
        "rejected" -> "Every release that would fix it is rejected." to "${number(check.better)} of $found would fix it, but Sonarr or Radarr will not take ${if (check.better == 1) "it" else "them"}. A hunt does not help until that changes."
        "nothing_better" -> "Nothing better is out there." to "None of $found would improve this item."
        "no_releases" -> "No releases found." to "The indexers have nothing for this item."
        else -> "Cannot tell." to "The names of $found do not say what languages they carry."
    }
}
