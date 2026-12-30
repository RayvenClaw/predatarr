package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Action
import at.linuxio.predatarr.data.Decide
import at.linuxio.predatarr.data.Entry
import at.linuxio.predatarr.data.EvidenceFile
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.ClientNote
import at.linuxio.predatarr.data.gen.EpisodeOffsetOut
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import at.linuxio.predatarr.data.evidence

/** What predatarr wants to do with downloads, what is in the queues, and what was done. */
@Composable
fun DownloadsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val all = rememberInstances()
    var instance by rememberSaveable { mutableStateOf<Long?>(null) }
    val instances = all.filter { instance == null || it.id == instance }
    var more by remember { mutableStateOf(false) }
    MainBar("Downloads")
    val proposed = rememberLoaded<List<Action>>("proposed $instance", Topic.QUEUE) { get("queue/actions", "state" to "proposed", "instance" to instance, "limit" to 200) }
    val n = proposed.value?.size ?: 0
    Segments(listOf(if (n > 0) "To review · $n" else "To review", "Queue", "Past"), shell.downloads, Modifier.padding(horizontal = Sizes.edge, vertical = 4.dp)) { shell.downloads = it }
    ChipLine(Modifier.padding(vertical = 4.dp)) {
        InstanceChip(instance) { instance = it }
        val ready = instances.filter { it.enabled && it.pausedReason == null && it.settings.queueMode != "off" }
        if (ready.isNotEmpty()) Chip("Look at the queues now", icon = Icons.Refresh) {
            shell.run { for (one in ready) shell.api.order("instances/${one.id}/queue/scan"); shell.say("Predatarr looks at ${if (ready.size == 1) "the queue of ${ready.first().name}" else "${ready.size} queues"} now.") }
        }
        Chip("Quality claims", icon = Icons.Shield) { shell.go(Page.Claims) }
        Chip("Episode numbering", icon = Icons.List) { more = true }
    }
    when (shell.downloads) {
        0 -> ToReview(proposed, instances, Modifier.weight(1f))
        1 -> Queue(instance, instances, Modifier.weight(1f))
        else -> Past(instance, Modifier.weight(1f))
    }
    Offsets(more, instance) { more = false }
}

/** The episode numberings that were confirmed with an import. */
@Composable
private fun Offsets(open: Boolean, instance: Long?, onClose: () -> Unit) = BottomSheet(Unit.takeIf { open }, { "Confirmed episode numbering" }, onClose) {
    val shell = shell
    val loaded = rememberLoaded<List<EpisodeOffsetOut>>("offsets", Topic.QUEUE) { get("queue/episode-offsets") }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(8.dp)) {
        Await(loaded) { all ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val rows = all.filter { instance == null || it.instanceId == instance }
                if (rows.isEmpty()) Muted("When you import a download whose name counts the episodes otherwise, and say that this shall be remembered, it is listed here.")
                for (o in rows) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Lines(o.title ?: "Series ${o.seriesArrId}", o.said(), o.instanceName)
                    Button("Forget") { shell.run { shell.api.delete("queue/episode-offsets/${o.id}"); loaded.again() } }
                }
            }
        }
    }
}

/** Where the names put the first episode of the season. */
internal fun EpisodeOffsetOut.said(): String {
    val episode = (1 - shift).coerceAtLeast(1)
    val named = episode + shift
    return "${nameSeason?.let { episode(it.toInt(), named.toInt()) } ?: "$named"} in names is ${episode(season.toInt(), episode.toInt())}"
}

/** The kinds of proposal, short. */
private val kinds = mapOf(
    "better_download" to "Better downloads", "arr_upgrade" to "The instance's own upgrades", "episode_mismatch" to "Episode numbers", "episode_offset" to "Confirmed numbering", "failed" to "Failed", "stalled" to "Stalled",
    "no_progress" to "No progress", "unimportable" to "Can't be imported", "not_upgrade" to "No upgrade", "pending_not_upgrade" to "Would be no upgrade",
)

/** After a decision everything about downloads may be another. */
private fun Shell.decide(said: String, ask: suspend () -> Unit) = run {
    try {
        ask()
        say(said)
    } finally {
        // also if it was refused: somebody else may have decided meanwhile
        app.live.bump(Topic.QUEUE)
    }
}

@Composable
private fun ToReview(proposed: Loaded<List<Action>>, instances: List<Instance>, modifier: Modifier) = Await(proposed, modifier) { actions ->
    val shell = shell
    var deciding by remember { mutableStateOf(false) }
    var kind by remember { mutableStateOf<String?>(null) }
    if (actions.isEmpty()) return@Await Empty(
        Icons.Check, "Nothing to review",
        if (instances.isNotEmpty() && instances.all { it.settings.queueMode == "off" }) "The download manager is off. Turn it on in the settings of an instance, and predatarr says here what it would import or remove. Start with “Propose”: nothing happens until you approve it." else "Predatarr has no proposal for any download just now.",
        if (instances.isNotEmpty() && instances.all { it.settings.queueMode == "off" }) "To the settings" else null,
    ) { shell.go(instances.singleOrNull()?.let { Page.InstanceSettings(it.id) } ?: Page.Instances) }
    val state = rememberLazyListState()
    OnAgain { state.animateScrollToItem(0) }
    LazyColumn(Modifier.fillMaxSize(), state, androidx.compose.foundation.layout.PaddingValues(start = Sizes.edge, end = Sizes.edge, top = 8.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (actions.size > 1) item("many") { Button("Decide on several at once", Modifier.fillMaxWidth(), Icons.List) { deciding = true } }
        itemsIndexed(actions, { _, action -> action.id }) { _, action -> Proposal(action, instances.firstOrNull { it.id == action.instanceId }) }
    }
    BottomSheet(actions.takeIf { deciding }, { "Decide on several" }, { deciding = false }) { all ->
        val some = all.filter { kind == null || it.reason == kind }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Choice("Which", listOf<Pair<String?, String>>(null to "All ${all.size}") + all.groupBy { it.reason }.map { (reason, of) -> reason to "${kinds.of(reason)} ${of.size}" }, kind) { kind = it }
            Muted("Each one is imported or removed as it says, with the same checks as one by one.")
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Dismiss ${some.size}", Modifier.weight(1f)) {
                    shell.question = Question("Dismiss ${count(some.size, "proposal")}?", "The downloads stay as they are, and predatarr does not propose them again. You can take that back under Past.", "Dismiss") { deciding = false; shell.decideAll(some, "dismiss") }
                }
                Button("Approve ${some.size}", Modifier.weight(1f), primary = true) {
                    val imports = some.count { it.action == "import" }
                    shell.question = Question("Approve ${count(some.size, "proposal")}?", listOfNotNull(if (imports > 0) "${count(imports, "download")} imported" else null, if (imports < some.size) "${count(some.size - imports, "download")} removed" else null).joinToString(", ").upper() + ".", "Approve", danger = imports < some.size) { deciding = false; shell.decideAll(some, "approve") }
                }
            }
        }
    }
}

/** Decides one after the other: whatever is refused is said, and the others go on. */
private fun Shell.decideAll(actions: List<Action>, what: String) = run {
    var done = 0
    var trouble: String? = null
    try {
        for (action in actions) try { api.order("queue/actions/${action.id}/$what"); done++ } catch (e: Refused) { trouble = e.message }
    } finally { app.live.bump(Topic.QUEUE) }
    say(listOfNotNull("${count(done, "proposal")} ${if (what == "approve") "approved" else "dismissed"}.", trouble?.let { "${actions.size - done} not: $it" }).joinToString(" "))
}

@Composable
private fun Proposal(action: Action, instance: Instance?) {
    val shell = shell
    val import = action.action == "import"
    Card {
        ActionFacts(action)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button("Dismiss", Modifier.weight(1f)) {
                shell.question = Question("Dismiss this proposal?", "The download stays as it is, and predatarr does not propose it again. You can take that back under Past.", "Dismiss") {
                    shell.decide("Dismissed.") { shell.api.order("queue/actions/${action.id}/dismiss") }
                }
            }
            Button(if (import) "Import" else "Remove", Modifier.weight(1f), if (import) Icons.Download else Icons.Trash, primary = import, danger = !import) {
                // only a number that could be read for sure can be remembered
                val numbered = action.reason == "episode_mismatch" && action.evidence().files.any { it.selected && it.numbering != null }
                shell.question = Question(
                    if (import) "Import this download?" else "Remove this download?", action.consequence(instance), if (import) "Import" else "Remove", danger = !import,
                    option = "Remember this numbering for the series".takeIf { numbered },
                ) { remember ->
                    shell.decide(if (import) "It will be imported in a moment." else "It will be removed in a moment.") {
                        shell.api.order("queue/actions/${action.id}/approve", "remember" to if (numbered && remember) true else null)
                    }
                }
            }
        }
    }
}

/** What it is about: the download, what shall be done and why, and its files. */
@Composable
private fun ColumnScope.ActionFacts(action: Action) {
    val evidence = remember(action) { action.evidence() }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(QUEUE_REASON.of(action.reason), color = look.accentText, style = Type.card)
        Text(action.title, color = look.text, style = Type.row)
        Muted(parts(action.instanceName, ago(action.updatedAt, now)))
    }
    for (message in evidence.messages.take(3)) Muted(message)
    var every by remember { mutableStateOf(false) }
    for (file in evidence.files.take(if (every) 500 else 5)) FileFacts(file)
    if (evidence.files.size > 5 && !every) TextButton("and ${count(evidence.files.size - 5, "file")} more") { every = true }
    evidence.waitedSecs?.takeIf { it > 0 }?.let { Muted("${if (action.reason in listOf("stalled", "no_progress")) "No progress for" else "Waiting for"} ${duration(it)}") }
    val shell = shell
    if (action.itemIds.isNotEmpty()) TextButton(if (action.itemIds.size == 1) "Open what it is for" else "Open the first of ${action.itemIds.size} items") { shell.go(Page.OneItem(action.itemIds.first())) }
}

@Composable
private fun FileFacts(file: EvidenceFile) = Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
    Text(file.items.joinToString(", ").ifEmpty { file.name }, color = look.text, style = Type.muted.strong(), maxLines = 2)
    Text(parts(file.quality, file.languages.joinToString(", "), size(file.size)), color = look.muted, style = Type.small)
    val verdict = file.verdict
    val (text, good) = when {
        file.selected && file.skip == "episode_mismatch" -> (file.numbering?.let { "The name says ${it.name}; Sonarr downloaded it for ${it.item} and puts it there." } ?: "The name gives another episode number than the one Sonarr downloaded it for.") to false
        file.selected && verdict?.decision != "better" && verdict?.arrUpgrade == true -> "The instance's own upgrade: it matched the release by id only and waits for a manual import." to true
        file.selected && verdict != null -> "Better: ${verdict.improves.joinToString(", ") { QUEUE_IMPROVE.of(it) }}" to true
        else -> QUEUE_NOTE.of(file.skip ?: verdict?.blocks?.firstOrNull()) to false
    }
    if (text.isNotEmpty()) Text(text, color = if (good) look.accentText else look.muted, style = Type.small)
}

@Composable
private fun Queue(instance: Long?, instances: List<Instance>, modifier: Modifier) = Column(modifier) {
    val now = now
    var q by rememberSaveable { mutableStateOf("") }
    var show by rememberSaveable { mutableStateOf("attention") }
    var sort by rememberSaveable { mutableStateOf("waiting") }
    SearchBar(q, "Search the queues") { q = it }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        PickChip("Longest first", listOf("waiting" to "Waiting longest", "progress" to "Least recent progress", "left" to "Most left", "title" to "Title"), sort, "waiting") { sort = it }
        for ((code, word) in listOf("attention" to "Needs attention", "all" to "All", "import_wait" to QUEUE_CLASS.of("import_wait"), "stalled" to QUEUE_CLASS.of("stalled"), "no_progress" to "No progress", "failed" to QUEUE_CLASS.of("failed"), "healthy" to QUEUE_CLASS.of("healthy"), "left" to "Left alone")) Chip(word, show == code) { show = code }
    }
    val loaded = rememberLoaded<List<Entry>>("queue $instance", Topic.QUEUE) { get("queue/entries", "instance" to instance) }
    var opened by remember { mutableStateOf<Entry?>(null) }
    val state = rememberLazyListState()
    OnAgain { state.animateScrollToItem(0) }
    Await(loaded, Modifier.weight(1f)) { all ->
        if (all.isEmpty()) return@Await Empty(Icons.Inbox, "The queues are empty", "What Sonarr and Radarr download shows up here.")
        val asked = q.trim().lowercase()
        val entries = all.filter { it.fits(show) && (asked.isEmpty() || asked in listOfNotNull(it.title, it.instanceName, it.status, it.says(), it.arrMessage).joinToString("\n").lowercase()) }
            .sortedWith(when (sort) { "progress" -> compareBy { it.lastProgressAt }; "left" -> compareByDescending { it.bytesLeft ?: -1 }; "title" -> compareBy(String.CASE_INSENSITIVE_ORDER) { it.title }; else -> compareBy { it.firstSeenAt } })
        if (entries.isEmpty()) return@Await if (show == "attention" && asked.isEmpty()) Empty(Icons.Check, "Nothing needs attention", "${count(all.size, "download")} ${if (all.size == 1) "is" else "are"} on the way.", "Show all") { show = "all" } else Empty(Icons.Search, "Nothing found", "No download fits the search and the chips.", "Show all") { q = ""; show = "all" }
        LazyColumn(Modifier.fillMaxSize(), state, androidx.compose.foundation.layout.PaddingValues(top = 8.dp, bottom = 24.dp)) {
            itemsIndexed(entries, { _, entry -> "${entry.instanceId}/${entry.queueId}" }) { at, entry ->
                CardRow(at == 0, at == entries.lastIndex, onClick = { opened = entry }) {
                    val (icon, mood) = entry.sign()
                    Sign(icon, mood)
                    Lines(entry.title, parts(entry.instanceName, entry.bytesLeft?.takeIf { it > 0 }?.let { "${size(it)} left" }), entry.says())
                    MoodTag(if (entry.left) "Left alone" else if (entry.noProgress) "No progress" else QUEUE_CLASS.of(entry.kind), mood)
                }
            }
        }
    }
    // what it was opened with may be gone; what is still there is shown as it is now
    val shown = opened?.let { was -> loaded.value?.firstOrNull { it.instanceId == was.instanceId && it.queueId == was.queueId } }
    EntrySheet(shown, instances.firstOrNull { it.id == shown?.instanceId }, now) { opened = null }
}

private fun Entry.fits(show: String) = when (show) { "all" -> true; "attention" -> (kind != "healthy" || noProgress) && !left; "left" -> left; "no_progress" -> noProgress; else -> kind == show }

/** What the linked download client says about it. */
private fun ClientNote.said() = when (state) {
    "paused" -> "The download client is paused"
    "disk_full" -> "The download client is out of disk space"
    "slot_paused" -> "Paused in the download client"
    "queued" -> "Number ${position ?: "?"} in the download client, ${size(bytesAhead ?: 0)} ahead of it"
    "downloading" -> "First in the queue of the download client"
    "not_in_client" -> "Not in the queue of the download client"
    else -> "The download client could not be read"
}

private fun Entry.sign() = when {
    kind == "failed" -> Icons.Alert to Mood.BAD
    kind == "stalled" || noProgress -> Icons.Pause to Mood.WARN
    kind == "import_wait" -> Icons.Inbox to Mood.WARN
    else -> Icons.Download to Mood.GOOD
}

/** Why it is not further. */
private fun Entry.says() = if (openAction != null) "Predatarr has a proposal for it" else note?.let { QUEUE_NOTE.of(it) } ?: arrBlock?.let { QUEUE_BLOCK.of(it) } ?: client?.takeIf { noProgress }?.said()

@Composable
private fun EntrySheet(entry: Entry?, instance: Instance?, now: Long, onClose: () -> Unit) = BottomSheet(entry, { "Download" }, onClose) { shown ->
    val shell = shell
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
        Text(shown.title, color = look.text, style = Type.row)
        Card(spacing = 2.dp) {
            Fact("Where", shown.instanceName)
            Fact("State", parts(QUEUE_CLASS.of(shown.kind), shown.status))
            FactIf("Left", shown.bytesLeft?.takeIf { it > 0 }?.let { size(it) })
            Fact("Last progress", ago(shown.lastProgressAt, now))
            FactIf("Predatarr says", shown.says())
            FactIf("The instance says", shown.arrMessage)
            FactIf("The download client", shown.client?.said())
            Fact("Seen first", ago(shown.firstSeenAt, now))
            FactIf("Waiting since", shown.blockedSince?.let(::moment))
        }
        if (shown.openAction != null) {
            Button("Look at the proposal", Modifier.fillMaxWidth(), primary = true) { onClose(); shell.downloads = 0 }
            return@Column
        }
        // both run with the instance's next look at its queue; leaving alone does not need that
        val blocked = when {
            instance == null -> null
            instance.settings.queueMode == "off" -> "The download manager is off for ${instance.name}. Turn it on in its settings to import or remove it here."
            !instance.enabled || instance.pausedReason != null -> "${instance.name} is paused or disabled. It has to run to import or remove it."
            else -> null
        }
        fun decide(what: String, said: String) {
            onClose()
            shell.decide(said) { shell.api.tell("queue/entries/${shown.instanceId}/${shown.queueId}/decide", Decide(what)) }
        }
        if (blocked != null) Muted(blocked) else {
            if (shown.kind == "import_wait") Button("Import anyway", Modifier.fillMaxWidth(), Icons.Download, primary = true) {
                shell.question = Question("Import this download anyway?", "Every file of it that belongs to what it was downloaded for is imported, better or not. It replaces the file that is there now, following the instance's recycle bin setting.", "Import") { decide("import", "It will be imported in a moment.") }
            }
            Button("Remove", Modifier.fillMaxWidth(), Icons.Trash, danger = true) {
                shell.question = Question("Remove this download?", "It is removed from the queue, and from the download client and with a place on the blocklist as the instance's queue settings say. Library files are not touched.", "Remove", danger = true) { decide("remove", "It will be removed in a moment.") }
            }
        }
        Button(if (shown.left) "Count it again" else "Leave it alone", Modifier.fillMaxWidth(), Icons.Hidden) { if (shown.left) decide("count", "It counts again.") else decide("leave", "Predatarr leaves it alone.") }
        Muted(if (shown.left) "It does not count toward the hunt's queue limit now." else "What is left alone does not count toward the hunt's queue limit.")
    }
}

@Composable
private fun Past(instance: Long?, modifier: Modifier) {
    val now = now
    var opened by remember { mutableStateOf<Action?>(null) }
    val list = rememberPaged<Action>("past $instance", Topic.QUEUE, id = { it.id }) { after ->
        val (before, at) = after?.split(' ') ?: listOf(null, null)
        val page = get<List<Action>>("queue/actions", "state" to "approved,executing,done,failed,dismissed,expired", "instance" to instance, "before" to before, "before_at" to at, "limit" to 50)
        Chunk(page, page.lastOrNull()?.takeIf { page.size == 50 }?.let { "${it.id} ${it.updatedAt}" })
    }
    LongList(list, { it.id }, { Empty(Icons.History, "Nothing yet", "What predatarr did with downloads, and what you dismissed, is kept here.") }, modifier) { action, first, last ->
        CardRow(first, last, onClick = { opened = action }) {
            val mood = when (action.state) { "done" -> Mood.GOOD; "failed" -> Mood.BAD; "approved", "executing" -> Mood.BUSY; else -> Mood.QUIET }
            Sign(if (action.action == "import") Icons.Download else Icons.Trash, mood)
            Lines(action.title, QUEUE_REASON.of(action.reason), parts(action.instanceName, ago(action.updatedAt, now)))
            MoodTag(QUEUE_STATE.of(action.state), mood)
        }
    }
    val shell = shell
    BottomSheet(opened, { QUEUE_STATE.of(it.state) }, { opened = null }) { action ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Card { ActionFacts(action) }
            if (action.trigger == "manual" || action.state in listOf("executing", "done", "failed")) Muted(if (action.trigger == "manual") "Approved by you or another user." else "Done by itself, as the instance's settings say.")
            if (action.error != null) Notice(QUEUE_RESULT.of(action.error) + (action.retryAt?.let { ". Next try ${ago(it, now, coming = true)}" } ?: ""), Icons.Info)
            if (action.state == "dismissed") Button("Undo the dismissal", Modifier.fillMaxWidth(), Icons.History) {
                opened = null
                shell.decide("Predatarr may propose it again.") { shell.api.order("queue/actions/${action.id}/undismiss") }
            }
        }
        Box(Modifier.padding(4.dp))
    }
}
