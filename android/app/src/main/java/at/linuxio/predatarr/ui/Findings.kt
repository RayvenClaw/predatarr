package at.linuxio.predatarr.ui

import androidx.compose.foundation.background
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
import androidx.compose.ui.unit.dp
import androidx.activity.compose.BackHandler
import at.linuxio.predatarr.data.Affected
import at.linuxio.predatarr.data.Hunt
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Check
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Item
import at.linuxio.predatarr.data.ItemActions
import at.linuxio.predatarr.data.ItemDetail
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.Trace
import at.linuxio.predatarr.data.gen.AudioLanguageIn
import at.linuxio.predatarr.data.gen.AudioLanguageOut
import at.linuxio.predatarr.data.gen.BulkChecks
import at.linuxio.predatarr.data.gen.BulkChecksResult
import at.linuxio.predatarr.data.gen.Facets
import at.linuxio.predatarr.data.gen.OriginalLanguageIn
import at.linuxio.predatarr.data.gen.QualityCount
import at.linuxio.predatarr.data.gen.SaveView
import at.linuxio.predatarr.data.gen.SavedView
import at.linuxio.predatarr.data.gen.SeriesIgnoreIn
import at.linuxio.predatarr.data.gen.UpgradeLoop
import at.linuxio.predatarr.data.gen.WaiverIn
import java.net.URLDecoder
import java.net.URLEncoder
import java.time.LocalDate
import java.time.ZoneId
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import at.linuxio.predatarr.data.Page as Answer

/** What the findings show: the filters of the web interface, under the names they have in its address. */
data class FindingsView(
    val status: Set<String> = setOf("violation", "missing"), val kind: Set<String> = emptySet(), val hunt: Set<String> = emptySet(), val instance: Long? = null, val series: Long? = null,
    val target: Long? = null, val quality: String? = null, val media: String? = null, val blocked: Boolean? = null, val reason: String? = null,
    /** Languages by what is asked of them: `audio_lacks` to `deu`. */
    val languages: Map<String, String> = emptyMap(), val unclear: Boolean = false, val q: String = "", val sort: String = "title", val group: Boolean = false,
) {
    /** What the server is asked, without the order: the counts do not need it. */
    fun asked(): List<Pair<String, String?>> = listOf(
        "status" to status.joinToString(","), "kind" to kind.joinToString(","), "hunt_state" to hunt.joinToString(","), "instance" to instance?.toString(), "series" to series?.takeIf { instance != null }?.toString(),
        "target" to target?.toString(), "quality" to quality, "blocked" to blocked?.toString(), "blocked_reason" to reason, "media" to media,
    ) + languageFilters.keys.map { it to languages[it] } + listOf("q" to q.trim().take(200), "subs_unclear" to "true".takeIf { unclear })

    /** The same as the web interface keeps it in its address and in a saved view. */
    fun query(): String = (asked() + listOf("sort" to sort.takeIf { it != "title" }, "group" to "series".takeIf { group }))
        // in the order of the web interface, which compares the text
        .filter { !it.second.isNullOrEmpty() }.sortedBy { order.indexOf(it.first) }.joinToString("&") { (name, value) -> "$name=${URLEncoder.encode(value, "UTF-8")}" }

    /** How many filters are set, besides the words that are searched for. */
    val filters get() = kind.size + hunt.size + listOfNotNull(instance, series, target, quality, media, blocked, reason).size + languages.size + if (unclear) 1 else 0

    companion object {
        private val order = listOf("status", "kind", "hunt_state", "instance", "series", "target", "quality", "blocked", "blocked_reason", "media", "audio_has", "audio_lacks", "sub_has", "sub_lacks", "q", "sort", "group", "subs_unclear")

        /** Reads a saved view, or an address of the web interface. What it does not know is left out. */
        fun of(query: String): FindingsView {
            val said = query.split('&').filter { '=' in it }.associate { it.substringBefore('=') to runCatching { URLDecoder.decode(it.substringAfter('='), "UTF-8") }.getOrDefault("") }
            fun some(name: String, known: Set<String>) = said[name].orEmpty().split(',').filter { it in known }.toSet()
            val reason = said["blocked_reason"]?.takeIf { it in BLOCKED }
            return FindingsView(
                some("status", STATUS.keys), some("kind", KIND.keys), some("hunt_state", HUNT_STATE.keys), said["instance"]?.toLongOrNull(), said["series"]?.toLongOrNull(), said["target"]?.toLongOrNull(), said["quality"],
                said["media"]?.takeIf { it == "movie" || it == "episode" }, said["blocked"]?.toBooleanStrictOrNull()?.takeIf { reason == null }, reason, said.filter { it.key in languageFilters && it.value.isNotEmpty() },
                said["subs_unclear"] == "true", said["q"].orEmpty(), sorts.map { it.first }.firstOrNull { it == said["sort"] } ?: "title", said["group"] == "series",
            )
        }
    }
}

private val languageFilters = mapOf("audio_has" to "Audio has", "audio_lacks" to "Audio lacks", "sub_has" to "Subtitles have", "sub_lacks" to "Subtitles lack")
private val sorts = listOf("title" to "Title", "-title" to "Title, Z first", "-added" to "Newest first", "added" to "Oldest first", "last_searched" to "Searched longest ago")
private val reasons = listOf("no_dub", "dub_refused_quality", "dub_refused_score", "dub_refused_upgrade", "upgrades_disabled", "profile_ignores_language", "profile_language_rejects", "cutoff_below_target")

@Composable
fun FindingsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val view = shell.findings
    var chosen by remember { mutableStateOf<Set<Long>>(emptySet()) }
    var filtering by remember { mutableStateOf(false) }
    var views by remember { mutableStateOf(false) }
    // not for every letter
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (view.q != q) { delay(300); q = view.q } }
    val asked = view.copy(q = q)
    val facets = rememberLoaded<Facets>("facets ${asked.asked()}", Topic.ITEMS) { get("items/facets", *asked.asked().toTypedArray()) }.value
    val saved = rememberLoaded<List<SavedView>>("views", Topic.SETUP) { get("views") }
    val current = saved.value?.firstOrNull { it.query == view.query() }
    MainBar("Findings")
    SearchBar(view.q, "Search the findings") { shell.findings = view.copy(q = it) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        val set = view.filters + if (view.sort != "title" || view.group) 1 else 0
        Chip(if (set > 0) "Filter · $set" else "Filter", set > 0, Icons.Filter) { filtering = true }
        Chip(current?.name ?: "Views", current != null, Icons.Bookmark) { views = true }
        for ((code, word) in STATUS.entries.sortedBy { listOf("violation", "missing", "unknown", "ok", "ignored", "excluded").indexOf(it.key) }) {
            val n = facets?.status?.get(code) ?: 0
            Chip(if (n > 0) "$word ${number(n)}" else word, code in view.status) { shell.findings = view.copy(status = if (code in view.status) view.status - code else view.status + code) }
        }
    }
    LaunchedEffect(asked) { chosen = emptySet() }
    val list = rememberPaged<Item>("findings $asked", Topic.ITEMS, id = { it.id }) { after ->
        get<Answer<Item>>("items", *asked.asked().toTypedArray(), "sort" to asked.sort, "cursor" to after, "limit" to 50).let { Chunk(it.items, it.nextCursor) }
    }
    val rows = list.paged.items.orEmpty()
    // where another series begins
    val heads = remember(rows, asked.group) { if (!asked.group) emptySet() else rows.filterIndexed { at, item -> item.media == "episode" && (at == 0 || !rows[at - 1].beside(item)) }.map { it.id }.toSet() }
    val ends = remember(rows, asked.group) { if (!asked.group) emptySet() else rows.filterIndexed { at, item -> at + 1 < rows.size && rows[at + 1].let { it.id in heads || item.media == "episode" && it.media != "episode" } }.map { it.id }.toSet() }
    val starts = remember(rows, ends) { rows.filterIndexed { at, item -> item.id in heads || at > 0 && rows[at - 1].id in ends }.map { it.id }.toSet() }
    LongList(
        list, { it.id }, {
            if (asked.q.isEmpty() && asked.filters == 0 && asked.status == FindingsView().status) Empty(Icons.Check, "Nothing to fix", "Everything has what its target asks for.", "Show everything") { shell.findings = view.copy(status = emptySet()) }
            else Empty(Icons.Search, "Nothing found", "Nothing fits the search and the chips above.", "Clear the filters") { shell.findings = FindingsView(status = emptySet(), sort = view.sort, group = view.group) }
        }, Modifier.weight(1f),
        head = {
            item("total") {
                Column(Modifier.padding(horizontal = Sizes.edge + 6.dp).padding(bottom = 8.dp), Arrangement.spacedBy(8.dp)) {
                    if (facets != null) Muted(count(facets.total, "item"))
                    if (!view.unclear && facets != null && facets.subsUnclear > 0) TextButton("${count(facets.subsUnclear, "item")} decided only by unclear subtitle data. Show") { shell.findings = view.copy(unclear = true) }
                }
            }
        },
    ) { item, first, last ->
        Column {
            if (item.id in heads) SeriesHead(item, Modifier.padding(top = if (first) 0.dp else 16.dp)) else if (item.id in starts && !first) Column(Modifier.padding(top = 16.dp)) { }
            ItemRow(item, first || item.id in starts, last || item.id in ends, if (chosen.isEmpty()) null else item.id in chosen, onHold = { chosen = chosen + item.id }) {
                if (chosen.isEmpty()) shell.go(Page.OneItem(item.id)) else chosen = if (item.id in chosen) chosen - item.id else chosen + item.id
            }
        }
    }
    var more by remember { mutableStateOf(false) }
    var ignoring by remember { mutableStateOf<List<Long>?>(null) }
    if (chosen.isNotEmpty()) {
        BackHandler { chosen = emptySet() }
        fun act(action: String) { shell.act(action, chosen.toList()); chosen = emptySet() }
        ToolBar(
            listOf(
                Tool(Icons.Hunt, "Hunt ${chosen.size}", "Hunt the ${chosen.size} chosen") {
                    if (chosen.size > 50) shell.question = Question("Hunt ${chosen.size} items?", "They go ahead of the regular hunt. The search limits hold all the same, so this many takes several rounds.", "Hunt") { act("hunt") } else act("hunt")
                },
                if (rows.filter { it.id in chosen }.all { it.status == "ignored" }) Tool(Icons.Hidden, "Stop ignoring") { act("unignore") } else Tool(Icons.Hidden, "Ignore", "Ignore the chosen") { ignoring = chosen.toList() },
                Tool(Icons.More, "More", "What else can be done with them") { more = true },
                Tool(Icons.Close, "Cancel") { chosen = emptySet() },
            ),
        )
        DeedSheet("${chosen.size} chosen".takeIf { more }, { more = false }, listOf(
            Deed(Icons.Search, "Check for releases", if (chosen.size > 20) "The first 20, one after the other. Each is one search toward your limits; nothing is downloaded." else "One after the other. Each is one search toward your limits; nothing is downloaded.") {
                val ids = chosen.take(20)
                shell.run { val r: BulkChecksResult = shell.api.post("items/release-checks", BulkChecks(ids)); shell.app.live.bump(Topic.ITEMS); shell.say(r.said()) }
                chosen = emptySet()
            },
            Deed(Icons.Refresh, "Start over", "Forget earlier searches, a given up one and an upgrade loop") { act("reset") },
            Deed(Icons.Doc, "Read the files anew", "The instance looks at them again") { act("rescan") },
            Deed(Icons.List, "Choose all ${rows.size} shown") { chosen = rows.map { it.id }.toSet() },
        ))
    }
    IgnoreSheet(ignoring?.let { count(it.size, "item") }, { ignoring = null }) { reason, until -> shell.act("ignore", ignoring.orEmpty(), reason, until); chosen = emptySet() }
    FilterSheet(filtering, view, facets) { filtering = false }
    ViewsSheet(views, saved, current) { views = false }
}

private fun Item.beside(other: Item) = media == "episode" && other.media == "episode" && instanceId == other.instanceId && seriesArrId == other.seriesArrId

private fun BulkChecksResult.said() = listOfNotNull(
    if (started > 0) "Checking ${count(started, "item")}." else "Nothing was started.", if (fresh > 0) "${count(fresh, "item")} had a recent check." else null,
    if (ineligible > 0) "${count(ineligible, "item")} had nothing to check." else null, if (refused > 0) "${count(refused, "item")} left out: a check is running, or the search limits are used up." else null,
).joinToString(" ")

@Composable
private fun SeriesHead(item: Item, modifier: Modifier) {
    val shell = shell
    val series = item.seriesArrId
    CardTitle(item.title, modifier.padding(horizontal = Sizes.edge).padding(bottom = 8.dp), action = if (series != null) "Hunt series" else null) { if (series != null) shell.huntSeries(item.instanceId, series, null) }
}

@Composable
private fun FilterSheet(open: Boolean, view: FindingsView, facets: Facets?, onClose: () -> Unit) {
    val shell = shell
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    val targets = rememberLoaded<List<Named>>("target names", Topic.SETUP) { get("targets") }.value.orEmpty()
    val qualities = rememberLoaded<List<QualityCount>>("item qualities ${view.instance}", Topic.ITEMS) { get("items/qualities", "instance" to view.instance) }.value.orEmpty()
    BottomSheet(view.takeIf { open }, { "Filter" }, onClose) { set ->
        fun put(next: FindingsView) { shell.findings = next }
        fun n(all: Map<String, Long>?, key: String) = all?.get(key)?.takeIf { it > 0 }?.let { " ${number(it)}" }.orEmpty()
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(16.dp)) {
            Some("What is wrong", KIND.map { it.key to it.value + n(facets?.kind, it.key) }, set.kind) { put(set.copy(kind = it)) }
            Some("How far the hunt is", HUNT_STATE.toList(), set.hunt) { put(set.copy(hunt = it)) }
            if (instances.size > 1) Choice("Where", listOf(null to "All") + instances.map { it.id to it.name + n(facets?.instance, "${it.id}") }, set.instance) { put(set.copy(instance = it, series = null)) }
            Choice("Media", listOf(null to "Every type", "movie" to "Movies", "episode" to wordsOf(rememberInstances().map { it.kind }.filter { !isMovies(it) }) { it.items }.upper().ifEmpty { "Episodes" }), set.media) { put(set.copy(media = it)) }
            Pick("Target", listOf(null to "Any target") + targets.map { it.id to it.name }, set.target) { put(set.copy(target = it)) }
            Pick("Quality of the file", listOf<Pair<String?, String>>(null to "Any quality") + qualities.map { it.name to "${it.name} (${number(it.items)})" }, set.quality) { put(set.copy(quality = it)) }
            val blocked = listOf("" to "Any", "true" to "Blocked${facets?.blocked?.let { " (${number(it)})" } ?: ""}", "false" to "Not blocked") +
                reasons.filter { (facets?.blockedReasons?.get(it) ?: 0) > 0 || it == set.reason }.map { it to "${BLOCKED.of(it)} (${number(facets?.blockedReasons?.get(it) ?: 0)})" }
            Pick("Blocked", blocked, set.reason ?: set.blocked?.toString().orEmpty()) { put(set.copy(blocked = it.toBooleanStrictOrNull(), reason = it.takeIf { r -> r in reasons })) }
            for ((key, name) in languageFilters) LanguageField(name, set.languages[key], none = "Anything") { put(set.copy(languages = if (it == null) set.languages - key else set.languages + (key to it))) }
            Toggle("Only what unclear subtitle data decides", set.unclear) { put(set.copy(unclear = it)) }
            if (set.series != null) Toggle("Only one series", true) { put(set.copy(series = null)) }
            Choice("Order", sorts, set.sort) { put(set.copy(sort = it)) }
            Toggle("Group by series", set.group) { put(set.copy(group = it)) }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Clear", Modifier.weight(1f), enabled = set.filters > 0) { put(FindingsView(set.status, q = set.q, sort = set.sort, group = set.group)) }
                Button("Show", Modifier.weight(1f), primary = true, onClick = onClose)
            }
        }
    }
}

/** Saved filters: open one, keep what is shown now, change or delete it. */
@Composable
private fun ViewsSheet(open: Boolean, saved: Loaded<List<SavedView>>, current: SavedView?, onClose: () -> Unit) {
    val shell = shell
    var editing by remember { mutableStateOf<SaveView?>(null) }
    BottomSheet(Unit.takeIf { open }, { "Saved views" }, onClose) {
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(4.dp)) {
            val all = saved.value.orEmpty()
            if (all.isEmpty()) Muted("Keep the filters, the order and the grouping you see now under a name. Only you see your views.")
            for (one in all) NavRow(one.name, parts(if (one.sidebar) "In the menu" else null, if (one.dashboard) "On the start page" else null), Icons.Bookmark, arrow = false, trailing = { if (one.id == current?.id) Pic(Icons.Check, look.accentText, 20.dp) }) { onClose(); shell.findings = FindingsView.of(one.query) }
            if (current != null) Row(Modifier.padding(top = 8.dp), Arrangement.spacedBy(10.dp)) {
                Button("Change", Modifier.weight(1f), Icons.Pencil) { editing = SaveView(current.dashboard, current.name, current.query, current.sidebar) }
                Button("Delete", Modifier.weight(1f), Icons.Trash, danger = true) {
                    shell.question = Question("Delete the view “${current.name}”?", "Only the saved filter goes; no item changes.", "Delete", danger = true) { shell.run { shell.api.delete("views/${current.id}"); saved.again() } }
                }
            } else Button("Save what is shown now", Modifier.fillMaxWidth().padding(top = 8.dp), Icons.Plus, primary = true) { editing = SaveView(false, "", shell.findings.query(), true) }
        }
    }
    Over(editing, if (current == null) "Save this view" else "Change the view", { editing = null }) { start ->
        var draft by remember { mutableStateOf(start) }
        Column(Modifier.fillMaxWidth().background(look.surface, Shapes.dialog).padding(20.dp), Arrangement.spacedBy(12.dp)) {
            Text(if (current == null) "Save this view" else "Change the view", style = Type.title)
            Field(draft.name, { draft = draft.copy(name = it.take(40)) }, "Name", placeholder = "Anime without German", last = true, now = current == null)
            Toggle("Show in the menu", draft.sidebar == true) { draft = draft.copy(sidebar = it) }
            Toggle("Show on the start page", draft.dashboard == true, hint = "With how many items it holds.") { draft = draft.copy(dashboard = it) }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Cancel", Modifier.weight(1f)) { editing = null }
                Button("Save", Modifier.weight(1f), primary = true, enabled = draft.name.isNotBlank()) {
                    val body = draft.copy(name = draft.name.trim())
                    editing = null
                    shell.run { if (current == null) shell.api.change("POST", "views", body) else shell.api.change("PUT", "views/${current.id}", body); saved.again(); shell.say("Saved.") }
                }
            }
        }
    }
}

/** Any number of a few, as chips below their name. */
@Composable
fun <T> Some(name: String, options: List<Pair<T, String>>, current: Set<T>, onPick: (Set<T>) -> Unit) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    CardTitle(name)
    Chips { for ((value, word) in options) Chip(word, value in current) { onPick(if (value in current) current - value else current + value) } }
}

/** Asks why something is to be ignored and for how long. Both may be left out. */
@Composable
fun IgnoreSheet(what: String?, onClose: () -> Unit, series: Boolean = false, onIgnore: (reason: String?, until: Long?) -> Unit) = BottomSheet(what, { "Ignore $it" }, onClose) {
    var reason by remember { mutableStateOf("") }
    var last by remember { mutableStateOf<LocalDate?>(null) }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
        Muted(if (series) "What it holds, and what comes later, stays visible under “Ignored” and are not hunted." else "What is ignored stays visible under “Ignored” and is not hunted.")
        Field(reason, { reason = it.replace('\n', ' ').take(200) }, "Reason", placeholder = "May stay empty", last = true)
        Choice("How long", listOf(false to "For good", true to "Until a day"), last != null) { last = if (it) LocalDate.now().plusMonths(1) else null }
        last?.let { DateField("Last day", it, LocalDate.now().plusDays(1)) { day -> last = day } }
        Button("Ignore", Modifier.fillMaxWidth(), Icons.Hidden, primary = true) {
            onClose()
            onIgnore(reason.trim().ifEmpty { null }, last?.plusDays(1)?.atStartOfDay(ZoneId.systemDefault())?.toEpochSecond())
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
        Poster(if (item.hasPoster) shell.api.url("items/${item.id}/poster") else null, 44.dp, posterSize, app(item).icon)
        Lines(item.name(), item.episodeTitle, parts(item.instanceName, item.quality, if (item.blockedReason != null) "Blocked" else HUNT_STATE.of(item.huntState).takeIf { item.huntState !in listOf("", "idle") }))
        if (chosen == true) Pic(Icons.Check, look.accentText) else MoodTag(item.fault(), mood(item.status))
    }
}

/** Hunts, ignores and so on, and says what came of it. */
fun Shell.act(action: String, ids: List<Long>, reason: String? = null, until: Long? = null): Job = run {
    // the server takes 1000 at once
    val n = ids.chunked(1000).sumOf { api.post<ItemActions, Affected>("items/actions", ItemActions(action, it, until, reason)).affected }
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
        detail?.let { app(it.item) }?.item?.upper().orEmpty(),
        foot = if (detail == null) null else ({ ItemTools(detail) }),
    ) { Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { ItemCards(it) } } }
}

@Composable
private fun ItemTools(detail: ItemDetail) {
    val shell = shell
    val item = detail.item
    var ignoring by remember { mutableStateOf(false) }
    ToolBar(
        listOfNotNull(
            Tool(Icons.Hunt, "Hunt", "Search for a better file") { shell.act("hunt", listOf(item.id)) }.takeIf { item.status in listOf("violation", "missing") },
            if (item.status == "ignored") Tool(Icons.Hidden, "Stop ignoring") { shell.act("unignore", listOf(item.id)) } else Tool(Icons.Hidden, "Ignore") { ignoring = true },
            Tool(Icons.Refresh, "Start over", "Forget earlier searches") { shell.act("reset", listOf(item.id)) }.takeIf { item.attempts > 0 || item.huntState in listOf("exhausted", "looping", "cooldown") },
            Tool(Icons.Doc, "Read file", "Let the instance read the file anew") { shell.act("rescan", listOf(item.id)) }.takeIf { detail.file != null },
        ),
    )
    IgnoreSheet(item.name().takeIf { ignoring }, { ignoring = false }) { reason, until -> shell.act("ignore", listOf(item.id), reason, until) }
}

@Composable
private fun ItemCards(detail: ItemDetail) {
    val shell = shell
    val now = now
    val item = detail.item
    Card {
        Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
            Poster(if (item.hasPoster) shell.api.url("items/${item.id}/poster") else null, 88.dp, Modifier.size(88.dp, 130.dp), app(item).icon)
            Column(Modifier.weight(1f), Arrangement.spacedBy(6.dp)) {
                Text(item.name(), color = look.text, style = Type.title)
                if (item.episodeTitle != null) Label(item.episodeTitle)
                Muted(parts(item.instanceName, detail.target?.name?.let { "target $it" }))
                Chips {
                    MoodTag(STATUS.of(item.status), mood(item.status))
                    if (item.status == "violation") for (kind in item.kinds) Tag(KIND.of(kind))
                    if (item.waived.isNotEmpty()) Tag("Left alone: ${item.waived.joinToString(", ") { KIND.of(it).lowercase() }}")
                }
            }
        }
    }
    if (item.blockedReason != null) Notice(parts(BLOCKED.of(item.blockedReason), detail.fix), title = "A hunt cannot fix it now") { shell.go(Page.InstanceChecks(item.instanceId)) }
    else if (detail.fix != null) Notice(detail.fix, Icons.Info)
    for (warning in detail.warnings.filter { it != item.blockedReason }) Notice(WARNING.of(warning), Icons.Info, onClick = if (warning in instanceFaults) ({ shell.go(Page.InstanceChecks(item.instanceId)) }) else null)
    Why(detail)
    detail.upgradeLoop?.let { Loop(it, now) }
    detail.file?.let { file ->
        Card(spacing = 2.dp, title = "The file") {
            Fact("Quality", parts(file.quality.name, file.quality.resolution.takeIf { it > 0 }?.let { "${it}p" }, file.quality.source))
            Fact("Format score", parts("${file.cfScore}", if (file.cutoffNotMet) "cutoff not met" else null))
            FactIf("Audio", file.audio?.joinToString(", ") { track -> track.lang?.let(::language) ?: "unknown${if (track.raw.isNotEmpty()) " (${track.raw})" else ""}" }?.ifEmpty { "None" } ?: "The file has not been read")
            FactIf("Subtitles in it", file.embeddedSubs?.joinToString(", ") { track -> track.lang?.let(::language) ?: "unknown" }?.ifEmpty { "None" })
            Fact("Subtitle files", file.externalSubs?.joinToString(", ") { "${it.lang?.let(::language) ?: "unknown"}${if (it.forced) ", forced" else ""}${if (it.sdh) ", for the hard of hearing" else ""}" }?.ifEmpty { "None" } ?: "Not read yet")
            if (file.releaseLangs.isNotEmpty()) Fact("Its release says", parts(file.releaseLangs.joinToString(", ") { it.lang?.let(::language) ?: it.raw }, if (item.inferred) "used, as the audio does not say" else null))
            FactIf("Release", file.releaseName)
            Fact("Name", file.relativePath)
            Fact("Size", size(file.size))
        }
    }
    Languages(detail)
    val hunt = detail.hunt
    Card(spacing = 2.dp, title = "The hunt") {
        Fact("State", HUNT_STATE.of(hunt.state).ifEmpty { "Idle" })
        Fact("Searches", if (hunt.attempts == 0) "None yet" else "${number(hunt.attempts)}, the last one ${ago(hunt.lastSearchedAt, now)}")
        hunt.release?.let {
            val every = if (it.retryUntil > it.searchAt && it.retryUntil > now) " every ${duration(it.retrySecs)} until ${ago(it.retryUntil, now, true).removePrefix("in ")} from now" else ""
            Fact("Just out", "Out ${ago(it.releasedAt, now)}. ${if (it.searchAt > now) "First search ${ago(it.searchAt, now, true)}${if (every.isEmpty()) "" else ", then"}" else "Searched"}$every")
        }
        if (hunt.emptySearches > 0) Fact("Found nothing", "${count(hunt.emptySearches, "search", "searches")} in a row, next wait ${duration(hunt.nextWaitSecs)}")
        if (hunt.cooldownUntil != null && hunt.cooldownUntil > now) Fact("Next one", "Not before ${ago(hunt.cooldownUntil, now, true).removePrefix("in ").let { if (it == "a moment") "a moment" else "$it from now" }}")
        hunt.chance?.let { Fact("Chance", "${if (it.longShot) "A long shot" else "Likely enough"}: about ${share(it.perSearch)} of searches for titles like this bring a fix, on average ${share(it.average)}") }
        if (hunt.note != null) Fact("Last result", HUNT_NOTE.of(hunt.note))
        if (hunt.ignoredUntil != null) Fact("Ignored", if (forEver(hunt.ignoredUntil)) "For good" else "Until ${day(hunt.ignoredUntil)}")
        FactIf("Because", hunt.ignoreReason)
        FactIf("Tags", detail.tags.joinToString(", "))
    }
    if (item.status in listOf("violation", "missing")) ReleaseCheck(detail)
    LeaveAlone(detail)
    if (item.media == "episode" && item.seriesArrId != null) WholeSeries(detail)
    Timeline(item.id)
}

private val instanceFaults = setOf("extras_not_imported", "media_info_off", "propers_preferred", "file_revision")

/** 0.034 is "3.4%". */
fun share(part: Double) = "${plain(Math.round(part * 1000) / 10.0)}%"

/** Files that a hunt has fetched and that did not help. */
@Composable
private fun Loop(loop: UpgradeLoop, now: Long) {
    val shell = shell
    Card(title = "Imports without a fix") {
        loop.loopedAt?.let { Text("Not searched since ${day(it)}. ${loop.retryAt?.let { at -> "Searched again from ${day(at)}." } ?: "Searched again only after “Start over” or “Hunt”."}", color = look.warn, style = Type.muted) }
        Muted(loop.summary + if (loop.threshold > 0) " After ${count(loop.threshold, "such import")} it is not searched for a while." else "")
        if (loop.advice != null) Muted(loop.advice)
        for (block in loop.blocked) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Lines("${block.releaseGroup} is left out", "for this title, until ${day(block.expiresAt)}")
            Button("Allow") { shell.run { shell.api.delete("group-blocks/${block.id}"); shell.app.live.bump(Topic.ITEMS); shell.say("${block.releaseGroup} is allowed again.") } }
        }
        for (grab in loop.grabs) Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(grab.release ?: "Its name is not known", style = Type.muted)
            Muted(parts(grab.indexer, "imported ${ago(grab.importedAt, now)}", grab.kinds.takeIf { it.isNotEmpty() }?.joinToString(", ") { KIND.of(it).lowercase() }?.let { "still lacked $it" }, grab.audio?.let { "audio: ${it.joinToString(", ", transform = ::language).ifEmpty { "nothing said" }}" }))
        }
    }
}

/** The original language, and the one of audio that does not say it. */
@Composable
private fun Languages(detail: ItemDetail) {
    val item = detail.item
    val said = detail.audioLanguage.season ?: detail.audioLanguage.title
    var setting by remember { mutableStateOf(false) }
    Card(title = "Languages") {
        if (!isWorks(kindOf(item))) OriginalLanguage("items/${item.id}", detail.originalLanguage.code, detail.originalOverride, item.media == "episode", detail.originalLanguage.raw)
        if (detail.audioLanguage.untagged) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Lines(if (said != null) "Audio counts as ${language(said)}" else "Its audio names no language", if (said == null) "Say which it is, and the target can be judged." else if (detail.audioLanguage.season != null) "For this season" else "For the whole ${if (item.media == "movie") "movie" else "series"}")
            Button(if (said != null) "Change" else "Say it") { setting = true }
        }
    }
    AudioLanguageSheet(setting, item.id, item.title, item.season.takeIf { item.media == "episode" }, detail.audioLanguage.title, detail.audioLanguage.season) { setting = false }
}

/** What a movie or series was made in, to be corrected where Sonarr or Radarr has it wrong. [path] is the title or one of its items. */
@Composable
fun OriginalLanguage(path: String, code: String?, override: String?, series: Boolean, raw: String? = null) {
    val shell = shell
    fun put(language: String?) = shell.run { shell.api.change("PUT", "$path/original-language", OriginalLanguageIn(language)); shell.app.live.bump(Topic.ITEMS, Topic.LIBRARY); shell.say(if (language == null) "It is what the server is told again." else "Saved.") }
    LanguageField("Original language", override ?: code, hint = if (override != null) "Set here for ${if (series) "the whole series" else "this movie"}." else if (code == null && raw != null) "Reported: $raw" else null, none = if (code == null) "Not known" else null) { if (it != null && it != override) put(it) }
    if (override != null) TextButton("Take what ${if (series) "Sonarr" else "Radarr"} says") { put(null) }
}

/** Says which language audio without one has: for a movie, a series or one of its seasons. */
@Composable
fun AudioLanguageSheet(open: Boolean, item: Long, title: String, season: Int?, forTitle: String? = null, forSeason: String? = null, onClose: () -> Unit) {
    val shell = shell
    BottomSheet(title.takeIf { open }, { "The audio of $it" }, onClose) {
        var scope by remember { mutableStateOf(if (forSeason != null) "season" else "title") }
        val set = if (scope == "season") forSeason else forTitle
        var pick by remember(scope) { mutableStateOf(set) }
        fun put(code: String?) = shell.run {
            val answer: AudioLanguageOut = shell.api.send("PUT", "items/$item/audio-language", AudioLanguageIn(code, scope))
            shell.app.live.bump(Topic.ITEMS, Topic.LIBRARY)
            shell.say(if (answer.files == 0L) "No file changed." else "${count(answer.files, "file")} updated.")
        }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Muted("For files whose audio names no language, also those that come later. Audio that names one keeps it, and nothing is written to a file.")
            if (season != null) Choice("For", listOf("title" to "The whole series", "season" to if (season == 0) "The specials" else "Season $season"), scope) { scope = it }
            LanguageField("The audio is", pick) { pick = it }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (set != null) Button("Take back", Modifier.weight(1f)) { onClose(); put(null) }
                Button("Save", Modifier.weight(1f), primary = true, enabled = pick != null && pick != set) { onClose(); put(pick) }
            }
        }
    }
}

/** What the hunt leaves alone for one item: a kind of problem for good, or the file as it is. */
@Composable
private fun LeaveAlone(detail: ItemDetail) {
    val shell = shell
    val waiver = detail.waiver
    var draft by remember(waiver?.updatedAt) { mutableStateOf(WaiverIn(waiver?.acceptedFile == true, waiver?.kinds.orEmpty().sorted(), waiver?.note)) }
    val was = WaiverIn(waiver?.acceptedFile == true, waiver?.kinds.orEmpty().sorted(), waiver?.note)
    var open by remember { mutableStateOf(false) }
    val path = "items/${detail.item.id}/waiver"
    Card(title = "Leave it alone") {
        if (waiver?.fileSource == "bazarr") Muted("Bazarr has the wanted subtitles for this file; Sonarr or Radarr could not show them. This holds until the file changes.")
        if (!open) {
            Muted(if (waiver == null) "Tell the hunt what is fine as it is." else parts(if (waiver.acceptedFile) "The file is accepted" else null, waiver.kinds.takeIf { it.isNotEmpty() }?.joinToString(", ") { KIND.of(it).lowercase() }?.let { "not hunted: $it" }, waiver.note).upper())
            Button(if (waiver == null) "Choose what" else "Change", Modifier.fillMaxWidth()) { open = true }
        } else {
            for ((kind, word) in listOf("audio" to "Stop hunting audio", "quality" to "Stop hunting quality", "subtitle" to "Stop hunting subtitles"))
                Toggle(word, kind in draft.kinds.orEmpty()) { on -> draft = draft.copy(kinds = (if (on) draft.kinds.orEmpty() + kind else draft.kinds.orEmpty() - kind).sorted()) }
            if (detail.file != null) Toggle("Accept this file", draft.acceptFile == true, hint = "Fine as it is. It holds until the file changes, then the item is judged again.") { draft = draft.copy(acceptFile = it) }
            Field(draft.note.orEmpty(), { draft = draft.copy(note = it.replace('\n', ' ').take(200).ifEmpty { null }) }, "Note", placeholder = "May stay empty", last = true)
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                if (waiver != null) Button("Remove", Modifier.weight(1f), danger = true) { shell.run { shell.api.delete(path); shell.app.live.bump(Topic.ITEMS); open = false } }
                Button("Save", Modifier.weight(1f), primary = true, enabled = draft != was && (waiver != null || draft.acceptFile == true || draft.kinds.orEmpty().isNotEmpty())) {
                    shell.run { shell.api.change("PUT", path, draft.copy(note = draft.note?.trim()?.ifEmpty { null })); shell.app.live.bump(Topic.ITEMS); open = false; shell.say("Saved.") }
                }
            }
        }
    }
}

/** The kind of the instance of an item; null until the instances are loaded. */
@Composable
private fun kindOf(item: Item) = rememberInstances().firstOrNull { it.id == item.instanceId }?.kind

@Composable
private fun app(item: Item) = appOf(kindOf(item), item.media)

@Composable
private fun WholeSeries(detail: ItemDetail) {
    val shell = shell
    val item = detail.item
    val series = item.seriesArrId ?: return
    val ignored = detail.seriesIgnore
    var ignoring by remember { mutableStateOf(false) }
    val path = "instances/${item.instanceId}/series/$series/ignore"
    val kind = kindOf(item)
    val app = app(item)
    Card(spacing = 0.dp, title = "The whole ${app.title}") {
        if (ignored != null) Muted("Ignored${ignored.until?.let { " until ${day(it)}" } ?: ""}${ignored.reason?.let { ": $it" } ?: ""}. Later ${app.items} are ignored too.", Modifier.padding(vertical = 8.dp))
        NavRow("All its findings", null, Icons.List) { shell.findings = FindingsView(emptySet(), instance = item.instanceId, series = series); shell.go(Page.Findings) }
        if (isWorks(kind)) NavRow("Hunt every ${app.item}", "One search for each", Icons.Hunt, arrow = false) { shell.huntSeries(item.instanceId, series, null) }
        else NavRow("Hunt season ${item.season ?: 0}", "One search for the whole season", Icons.Hunt, arrow = false) { shell.huntSeries(item.instanceId, series, item.season) }
        if (!isWorks(kind)) NavRow("Hunt every season", "One search for each", Icons.Hunt, arrow = false) { shell.huntSeries(item.instanceId, series, null) }
        if (ignored == null) NavRow("Ignore the ${app.title}", "With the ${app.items} that come later", Icons.Hidden, arrow = false) { ignoring = true }
        else NavRow("Stop ignoring the ${app.title}", null, Icons.Hidden, arrow = false) { shell.run { shell.api.delete(path); shell.app.live.bump(Topic.ITEMS); shell.say("${item.title} is hunted again.") } }
    }
    IgnoreSheet(item.title.takeIf { ignoring }, { ignoring = false }, series = true) { reason, until -> shell.ignoreSeries(item.instanceId, series, item.title, reason, until) }
}

fun Shell.ignoreSeries(instance: Long, series: Long, title: String, reason: String?, until: Long?) = run {
    api.change("PUT", "instances/$instance/series/$series/ignore", SeriesIgnoreIn(reason, until))
    app.live.bump(Topic.ITEMS)
    say("$title is ignored.")
}

/** The hunts this item was part of. */
@Composable
private fun Timeline(item: Long) {
    val shell = shell
    val now = now
    val hunts = rememberLoaded<List<Hunt>>("hunts of $item", Topic.HUNTS) { get("hunts", "item" to item, "limit" to 21, "items" to 0) }.value ?: return
    if (hunts.isEmpty()) return
    Card(title = "Its hunts") {
        for (hunt in hunts.take(20)) Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(COMMAND.of(hunt.command), Modifier.weight(1f), style = Type.row)
                Tag(HUNT_RECORD.of(hunt.state))
            }
            Muted(parts(ago(hunt.createdAt, now), if (hunt.trigger == "manual") "by hand" else "by itself", count(hunt.searchUnits, "search", "searches"), if (hunt.itemCount > 1) "with ${count(hunt.itemCount - 1, "other item")}" else null))
            hunt.result().takeIf { it.isNotEmpty() }?.let { Muted(it.upper()) }
        }
        if (hunts.size > 20) Muted("These are the latest 20.")
    }
}

private fun tri(result: String?) = when (result) { "pass" -> "yes"; "fail" -> "no"; else -> "can't tell" }

/** What the target asks for, and what of it is there. */
@Composable
private fun Why(detail: ItemDetail) {
    val trace: Trace = detail.trace
    val shell = shell
    val lines = buildList {
        if (trace.accept != null) add("Languages overall" to tri(trace.accept))
        if (trace.preferred != null && trace.upgradeUntil != null) add("Hunted until ${if (trace.upgradeUntil == 1) "choice 1" else "one of choices 1 to ${trace.upgradeUntil}"} is met" to tri(trace.preferred))
        trace.alternatives.forEachIndexed { at, alternative ->
            val head = if (trace.alternatives.size > 1) "Choice ${at + 1}: " else ""
            for (clause in alternative.clauses) add("$head${KIND.of(clause.clause)}, ${if (clause.mode == "all_of") "all of" else "any of"}" to clause.langs.joinToString(", ") { "${wanted(it.want)}: ${tri(it.result)}${it.via?.let { via -> " ($via)" } ?: ""}" })
        }
        trace.quality?.let { q ->
            if (q.minResolution != null) add("At least ${q.minResolution}p" to "It has ${q.resolution}p")
            if (q.minCfScore != null) add("Score of at least ${q.minCfScore}" to "It has ${q.cfScore ?: "none"}")
            if (q.cutoffNotMet) add("Cutoff of the profile" to "Not reached")
        }
        trace.excluded?.let { add("Skipped" to skipped.of(it).upper()) }
    }
    if (lines.isEmpty() && !trace.mediaInfoMissing && !trace.subtitlesUnclear) return
    Card(spacing = 2.dp, title = "What the target asks for", action = "Open it".takeIf { detail.target != null }, onAction = { detail.target?.let { shell.go(Page.OneTarget(it.id)) } }) {
        for ((name, value) in lines) Fact(name.upper(), value)
        if (trace.mediaInfoMissing) Muted(WARNING.of("media_info_missing"))
        if (trace.subtitlesUnclear) Muted(WARNING.of("subtitles_unclear"))
    }
}

private val skipped = mapOf(
    "tag" to "a tag excludes it", "unmonitored" to "it is unmonitored in its instance", "unreleased" to "it is not released yet", "no_target" to "its instance has no target for it",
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
            if ((check.takeableUntil ?: 0) > now) Button("Take this release", Modifier.fillMaxWidth(), Icons.Download, enabled = !running) {
                shell.run {
                    try { shell.api.order("items/${detail.item.id}/release-check/take"); shell.say("The release was taken. The timeline follows the download.") } finally { shell.app.live.bump(Topic.ITEMS) }
                }
            }
            Muted("Checked ${ago(last.checkedAt, now)}${if (last.current) "" else ", out of date"}")
        }
        Button(if (running) "Searching…" else if (check.last != null) "Check again" else "Check", Modifier.fillMaxWidth(), Icons.Search, enabled = !running) {
            shell.run { shell.api.order("items/${detail.item.id}/release-check"); shell.app.live.bump(Topic.ITEMS) }
        }
        Muted("Counts as one search toward your limits. The check itself downloads nothing.")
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
