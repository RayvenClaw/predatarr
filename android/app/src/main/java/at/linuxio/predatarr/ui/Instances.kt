package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Hunt
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Stats
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import at.linuxio.predatarr.data.whole
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

// The Radarrs and Sonarrs: how each one is doing, what it is asked to do, and how to reach it.

/** What to try when a connection fails. The web interface says the same. */
private val cures = mapOf(
    "instance_unreachable" to "Check the address and port, that the *arr is running, and the certificate if the address starts with https. From inside Docker, use the container's name, not localhost.",
    "instance_auth_failed" to "Copy the key again from Settings, General, API Key in the *arr.",
    "instance_redirected" to "Use the address the redirect leads to, often the https one or one with the URL base.",
    "instance_error" to "Check that the address includes the *arr's URL base (Settings, General, URL Base), and read the *arr's own log.",
    "instance_invalid_response" to "The address may lead to something other than the *arr, such as a proxy's page. Open it in a browser to see.",
    "unsupported_version" to "Update the *arr, then test again.",
)
private fun failed(code: String?, message: String?, app: String) = listOfNotNull(message ?: code?.let { SYNC_ERROR.of(it) } ?: "The connection test failed.", cures[code]?.replace("the *arr", app)).joinToString(" ")

/** What the health of an instance holds back. */
private fun held(reason: String?) = when (reason) {
    "download_client" -> "Automatic searches wait until a download client works again."
    "import" -> "Automatic searches wait until it can import again."
    else -> "Automatic searches wait until it can search again."
}

@Composable
fun InstancesPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    val list = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }
    TopBar("Instances", { shell.back() }) { IconButton(Icons.Plus, "Add an instance") { shell.go(Page.EditInstance()) } }
    Await(list, Modifier.weight(1f)) { all ->
        if (all.isEmpty()) Empty(Icons.Server, "No instances yet", "Add Radarr, Sonarr, Lidarr, Readarr, Chaptarr or Whisparr with its address and API key.", "Add an instance") { shell.go(Page.EditInstance()) }
        else PlainList(all) { one, first, last ->
            val (word, mood) = one.state()
            CardRow(first, last, onClick = { shell.go(Page.OneInstance(one.id)) }) {
                Lines(one.name, parts(app(one.kind), one.version, one.baseUrl), "${count(one.items, "item")}, synced ${ago(one.lastSync.at, now)}")
                MoodTag(word, mood)
            }
        }
    }
}

// ---- one of them ----

@Composable
fun InstancePage(id: Long) {
    val shell = shell
    val spot = spot
    val loaded = rememberLoaded<Instance>("instance $id", Topic.INSTANCES, Topic.HUNTS) { get("instances/$id") }
    var more by remember { mutableStateOf(false) }
    var detach by remember { mutableStateOf(false) }
    // the numbers of a sync go up without a word from the server for each
    val busy = loaded.value?.run?.run { syncing || running } == true
    LaunchedEffect(busy) { while (busy) { delay(2000); loaded.again() } }
    val one = loaded.value
    SubPage(one?.name.orEmpty(), { if (one != null) IconButton(Icons.Menu, "More") { more = true } }) {
        Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { InstanceCards(it) } }
    }
    if (one == null) return
    val app = app(one.kind)
    DeedSheet(one.name.takeIf { more }, { more = false }, listOf(
        Deed(Icons.Pencil, "Edit the connection", "Its name, address and API key") { shell.go(Page.EditInstance(id)) },
        Deed(Icons.Refresh, "Test the connection", null) { shell.run {
            val r: TestResult = shell.api.make("POST", "instances/$id/test")
            shell.app.live.bump(Topic.INSTANCES)
            if (r.ok) shell.say("$app ${r.version.orEmpty()} answered.") else shell.question = Question("The test failed", failed(r.code, r.message, app), "Edit the connection", "Close") { shell.go(Page.EditInstance(id)) }
        } },
        Deed(Icons.Replace, "Try given-up items again", "Clears their attempts and waits") { shell.rearm(one, null) },
        if (one.enabled) Deed(Icons.Pause, "Switch it off", "Predatarr ignores it, its language titles and release filter included") { shell.enable(one, false) } else Deed(Icons.Play, "Switch it on", null) { shell.enable(one, true) },
        Deed(Icons.Plug, "Detach from $app", "Takes back what Predatarr wrote into it", danger = true) { detach = true },
        Deed(Icons.Trash, "Delete the instance", "Removes it from Predatarr", danger = true) {
            shell.question = Question("Delete ${one.name}?", "This removes the instance, its findings and its assignments from Predatarr. What Predatarr wrote into $app stays there: its webhook, language formats, delay profile and indexer entries. Detach first to take them back.", "Delete", danger = true) {
                shell.run { shell.api.delete("instances/$id"); shell.app.live.bump(Topic.INSTANCES, Topic.ITEMS, Topic.LIBRARY); shell.leave(spot) }
            }
        },
    ))
    BottomSheet(one.takeIf { detach }, { "Detach ${it.name} from $app?" }, { detach = false }) { Detach(it) { detach = false } }
}

private fun Shell.enable(one: Instance, on: Boolean) = run { api.change("PATCH", "instances/${one.id}", InstancePatch(enabled = on)); app.live.bump(Topic.INSTANCES); say("${one.name} is ${if (on) "on" else "off"}.") }

private fun Shell.rearm(one: Instance, some: Long?) {
    question = Question(if (some != null) "Try ${count(some, "item")} of ${one.name} again?" else "Try the given-up items of ${one.name} again?", "Every item that used up its attempts, and every upgrade loop, gets a fresh start: attempts and waits are cleared, and the next hunts search for them again within the usual limits.", "Try again") {
        run {
            val r: ResetExhaustedResult = api.make("POST", "instances/${one.id}/reset-exhausted")
            app.live.bump(Topic.INSTANCES, Topic.ITEMS)
            say(if (r.affected == 0L) "No item was given up on." else "${count(r.affected, "item")} will be searched again.")
        }
    }
}

/** How many of its files are how they should be, and what is wrong with the rest. Each row leads to those items. */
@Composable
private fun Counts(one: Instance) {
    val shell = shell
    val stats = rememberLoaded<List<Stats>>("stats", Topic.INSTANCES, Topic.ITEMS) { get("stats") }.value?.firstOrNull { it.instanceId == one.id } ?: return
    fun show(view: FindingsView) { shell.findings = view.copy(instance = one.id); shell.go(Page.Findings) }
    val states = STATUS.keys.filter { (stats.statuses[it] ?: 0) > 0 }
    if (states.isNotEmpty()) Card(title = "By status") { Shares(states.map { Triple(STATUS.of(it), stats.statuses.getValue(it).toDouble(), number(stats.statuses.getValue(it))) }) { at -> show(FindingsView(status = setOf(states[at]))) } }
    val kinds = KIND.keys.filter { (stats.kinds[it] ?: 0) > 0 }
    if (kinds.isEmpty() && stats.blocked == 0) return
    Card(title = "What needs fixing") {
        Shares(kinds.map { Triple(KIND.of(it), stats.kinds.getValue(it).toDouble(), number(stats.kinds.getValue(it))) } + if (stats.blocked > 0) listOf(Triple("Blocked by the settings of ${app(one.kind)}", stats.blocked.toDouble(), number(stats.blocked))) else emptyList()) { at ->
            show(if (at < kinds.size) FindingsView(kind = setOf(kinds[at])) else FindingsView(status = setOf("violation"), blocked = true))
        }
    }
}

private val written = mapOf("indexers" to "Indexer entries", "webhook" to "Webhook", "formats" to "Language formats", "delay" to "Delay profile", "extra_files" to "Extra-file settings", "propers" to "Propers and Repacks")

@Composable
private fun Detach(one: Instance, onClose: () -> Unit) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val app = app(one.kind)
    var done by remember { mutableStateOf<DetachReport?>(null) }
    @Composable fun Parts(report: DetachReport) = Card(spacing = 4.dp) { for (p in report.parts) Lines(written.of(p.part), p.error?.let { "Could not be read ($it)" } ?: p.items.joinToString(", ").ifEmpty { "Nothing of Predatarr's" }) }
    val after = done
    if (after != null) {
        Notice("The instance is paused. Resume it to use it again, or delete it.", Icons.Check, title = if (after.parts.any { it.error != null }) "Done, but not all of it" else "Done")
        Parts(after)
        Button("Close", Modifier.fillMaxWidth(), primary = true, onClick = onClose)
    } else {
        Muted("This takes back what Predatarr wrote into $app, and only that. Then the instance is paused. Do this before you delete it.")
        Await(rememberLoaded<DetachReport>("detach ${one.id}") { get("instances/${one.id}/detach") }) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Parts(it)
                Button("Detach", Modifier.fillMaxWidth(), Icons.Plug, danger = true, enabled = !shell.busy) { shell.run { done = shell.api.make("POST", "instances/${one.id}/detach"); shell.app.live.bump(Topic.INSTANCES, Topic.SETUP) } }
            }
        }
    }
}

@Composable
private fun InstanceCards(one: Instance) {
    val shell = shell
    val now = now
    val app = app(one.kind)
    val (word, mood) = one.state()
    fun order(what: String, said: String) = shell.run {
        shell.api.order("instances/${one.id}/$what")
        shell.app.live.bump(Topic.INSTANCES)
        shell.say(said)
    }
    when {
        one.pausedReason == "auth_failed" -> Notice("${one.name} refused the stored key, so syncing is paused. The key is tried again ${one.authRetryAt?.let { ago(it, now, true) } ?: "soon"}. Tap to enter the current one.", danger = true, title = "API key rejected") { shell.go(Page.EditInstance(one.id)) }
        one.pausedReason == "user" -> Notice("No syncs, hunts or looks at the queue. Resume to carry on.", Icons.Pause, title = "Paused")
        one.pausedReason != null -> Notice(one.pausedReason.replace('_', ' ').upper(), Icons.Pause, title = "Paused")
        !one.enabled -> Notice("Predatarr ignores this instance, its language titles and release filter included. Tap to switch it on.", Icons.Pause, title = "Switched off") { shell.enable(one, true) }
        one.lastSync.ok == false -> Notice(failed(one.lastSync.error, null, app), danger = true, title = "The last sync failed")
    }
    one.lastSync.report?.held?.let { held ->
        val lost = held.lostFiles ?: 0
        Notice(
            (if (lost > 0) "$app reported ${count(lost, "file")} missing at once. Is a disk or mount gone?" else "$app returned ${count(held.returned, "item")}, before it was ${number(held.stored)}.") + " If the next sync says the same, it is taken over. Tap to do so now.",
            title = "The library was not updated",
        ) { order("accept-library", "The library is taken over.") }
    }
    one.setupChange?.takeIf { it.pending && it.givenUp > 0 }?.let { change ->
        Notice("A quality profile, custom format, indexer or download client changed ${ago(change.at, now)}. ${count(change.givenUp, "item")} given up on may find a release now. Tap to try them again.", Icons.Info, title = "The setup of $app changed") { shell.rearm(one, change.givenUp) }
    }
    Card(spacing = 2.dp) {
        Fact("State", word, trailing = { MoodTag(if (mood == Mood.GOOD) "Good" else word, mood) })
        Fact(app, parts(one.version?.let { "version $it" }, count(one.items, "item")))
        Fact("Address", one.baseUrl + if (one.allowHttp) " (plain HTTP allowed)" else "")
        val run = one.run
        Fact(
            "Library", if (run.syncing) parts(PHASE.of(run.phase).ifEmpty { "Syncing" }, if (run.total > 0) "${number(run.done)} of ${number(run.total)}" else null)
            else parts("synced ${ago(one.lastSync.at, now)}", run.nextSyncAt?.takeIf { one.enabled && one.pausedReason == null }?.let { "next ${ago(it, now, true)}" }).upper(),
        )
        if (run.syncing && run.total > 0) Bar(run.done.toFloat() / run.total)
    }
    val works = one.enabled && one.pausedReason == null
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Button("Sync", Modifier.weight(1f), Icons.Refresh, enabled = works && !one.run.syncing) { order("sync", "The library is being read.") }
        Button("Hunt now", Modifier.weight(1f), Icons.Hunt, enabled = works && one.settings.huntingEnabled && !one.run.running) { order("hunt", "The hunt begins.") }
    }
    if (one.enabled) {
        if (one.pausedReason != null) Button("Resume", Modifier.fillMaxWidth(), Icons.Play, primary = true) { order("resume", "${one.name} carries on.") }
        else Button("Pause", Modifier.fillMaxWidth(), Icons.Pause) { order("pause", "${one.name} is paused.") }
    }
    Card(spacing = 0.dp, title = "Set it up") {
        NavRow("Settings", if (isMain(one.kind)) "Sync, hunting, downloads, titles, filter, formats" else "Sync, hunting, downloads", Icons.Sliders) { shell.go(Page.InstanceSettings(one.id)) }
        NavRow("Targets", "Which target counts for which titles", Icons.Aim) { shell.go(Page.InstanceTargets(one.id)) }
        NavRow("Checks", "Whether $app would take what a hunt finds", Icons.Shield) { shell.go(Page.InstanceChecks(one.id)) }
        NavRow("Connections", if (isMain(one.kind)) "Bazarr, webhook and the queue of the download client" else "Webhook and the queue of the download client", Icons.Plug) { shell.go(Page.InstanceLinks(one.id)) }
        NavRow("Its indexers", "What index sync puts there", Icons.Rss) { shell.go(Page.IndexSync) }
    }
    Counts(one)
    Card(spacing = 0.dp) {
        NavRow("Its findings", "What does not meet the target", Icons.Hunt) { shell.findings = FindingsView(instance = one.id); shell.go(Page.Findings) }
        NavRow("Its library", null, Icons.Library) { shell.place = 0; shell.shelf = ShelfView(instance = one.id); shell.go(Page.Library) }
    }
    Hunting(one)
    Health(one)
    LeftAlone(one)
    one.lastSync.report?.let { r ->
        Card(spacing = 2.dp, title = "Last sync") {
            Fact("Items", number(r.items))
            if (r.skipped > 0) Fact("Records that could not be read", number(r.skipped))
            Fact("Subtitle files", parts("${number(r.extrasFetched)} fetched", if (r.extrasFailed > 0) "${number(r.extrasFailed)} failed" else null))
            if (r.failedSeries > 0) Fact("Series that failed", number(r.failedSeries))
            Fact("Took", duration(maxOf(1, r.durationMs / 1000)))
        }
    }
}

@Composable
private fun Hunting(one: Instance) = Card(title = "Hunting") {
    val shell = shell
    val now = now
    val h = one.hunt
    val set = one.settings
    if (!set.huntingEnabled) Notice("It is switched off in the settings of this instance.", Icons.Pause, title = "No hunts") { shell.go(Page.InstanceSettings(one.id)) }
    if (h.lastCycleError != null) Notice(SYNC_ERROR.of(h.lastCycleError), danger = true, title = if (h.consecutiveFailures > 1) "The last ${h.consecutiveFailures} hunts failed" else "The last hunt failed")
    Meter("Searches this hour", h.unitsLastHour.toLong(), h.hourlyCap.toLong())
    Meter("Searches today", h.unitsLastDay.toLong(), h.dailyCap.toLong())
    Meter("Upgrades today", h.upgradesLastDay.toLong(), h.dailyUpgradeCap.toLong(), detail = if (h.upgradesDownloading > 0) "${number(h.upgradesDownloading)} still downloading" else null)
    Column {
        Fact("Queue", when {
            h.queueTotal == null -> "Not looked at yet"
            else -> parts("${number(h.queueTotal)} in it", h.queueBytes?.takeIf { it > 0 }?.let { "${size(it)} still to download" }, h.queueCheckedAt?.let { "seen ${ago(it, now)}" })
        })
        if (h.queueTotal != null && set.maxQueue > 0 && h.queueTotal >= set.maxQueue || h.queueBytes != null && set.maxQueueGb > 0 && h.queueBytes >= set.maxQueueGb shl 30) Muted("Hunting waits for the queue to get shorter.")
        Fact("Next hunt", if (!one.enabled || one.pausedReason != null) "Paused" else if (one.run.running) "Searching now" else parts(one.run.nextCycleAt?.let { ago(it, now, true) } ?: "not planned", if (one.run.planned > 0) "${count(one.run.planned, "command")} planned" else null).upper())
        if (set.huntingEnabled && set.windowMode != "always") Fact("Schedule", parts(
            if (h.scheduleOpen) "Hunting is allowed now" else if (set.windowMode == "never_within") "Quiet hours, automatic searches wait" else "Outside its hours, automatic searches wait",
            h.scheduleChangesAt?.let { "${if (h.scheduleOpen) "closes" else "goes on"} ${ago(it, now, true)}" },
        ))
        Fact("Last hunt", ago(h.lastCycleAt, now).upper())
        h.outstanding?.let { Fact("Waiting for", "${it.titled()}, sent ${ago(it.dispatchedAt ?: it.createdAt, now)}") }
    }
    val recent = rememberLoaded<List<Hunt>>("hunts of ${one.id}", Topic.HUNTS) { get("hunts", "instance" to one.id, "limit" to 5, "items" to 1) }.value.orEmpty()
    if (recent.isNotEmpty()) Column {
        for (hunt in recent) Fact(ago(hunt.finishedAt ?: hunt.dispatchedAt ?: hunt.createdAt, now).upper(), parts(hunt.titled(), hunt.result()))
        TextButton("All activity") { shell.go(Page.Activity) }
    }
}

private fun Hunt.titled() = COMMAND.of(command) + (items.firstOrNull()?.let { ": ${it.title}" } ?: "") + if (itemCount > 1) " and ${itemCount - 1} more" else ""

private val affects = mapOf("search" to "Searches find nothing", "download" to "Downloads fail", "import" to "Downloads are not imported", "other" to "No effect on Predatarr")

@Composable
private fun Health(one: Instance) {
    val app = app(one.kind)
    val context = LocalContext.current
    val shell = shell
    val now = now
    val loaded = rememberLoaded<HealthOut>("health ${one.id}", Topic.INSTANCES) { get("instances/${one.id}/health") }
    val d = loaded.value ?: return
    Card(title = "What $app says of itself") {
        if (d.items.isEmpty()) Muted("It reports no problems.")
        if (d.gate) Muted(held(d.gateReason) + " Hunts you start still go out.")
        for (check in d.items) Notice(check.message + if (check.wikiUrl != null) " Tap to read what to do." else "", danger = check.type == "error", title = affects.of(check.affects), onClick = check.wikiUrl?.let { url -> { shell.web(context, url) } })
        d.lastError?.let { Muted("The last look failed: ${SYNC_ERROR.of(it)}") }
        Muted("Read ${ago(d.fetchedAt, now)}")
    }
}

/** Release groups and whole series that hunts leave alone. */
@Composable
private fun LeftAlone(one: Instance) {
    val shell = shell
    val now = now
    var most by rememberSaveable { mutableIntStateOf(5) }
    val blocks = rememberLoaded<GroupBlockList>("group blocks ${one.id} $most", Topic.ITEMS) { get("instances/${one.id}/group-blocks", "limit" to most, "offset" to 0) }
    val series = rememberLoaded<List<SeriesIgnoreOut>>("series ignores", Topic.ITEMS) { get("series-ignores") }
    val mine = series.value.orEmpty().filter { it.instanceId == one.id }
    val groups = blocks.value ?: return
    if (groups.total == 0L && mine.isEmpty()) return
    Card(spacing = 4.dp, title = "Left alone") {
        for (b in groups.items) Row(verticalAlignment = Alignment.CenterVertically) {
            Lines("${b.releaseGroup} for ${b.title ?: "a title that is gone"}", "Left out after ${count(b.imports, "import")} without a fix, until ${ago(b.expiresAt, now, true)}")
            TextButton("Allow", ends = true) { shell.run { shell.api.delete("group-blocks/${b.id}"); shell.app.live.bump(Topic.ITEMS) } }
        }
        if (groups.total > groups.items.size) TextButton("Show more of ${number(groups.total)}") { most = minOf(most + 20, 100) }
        for (s in mine) Row(verticalAlignment = Alignment.CenterVertically) {
            Lines(s.title ?: "Series ${s.seriesArrId}", parts("Ignored ${s.until?.let { "until ${ago(it, now, true)}" } ?: "for good"}", count(s.episodes, "episode"), s.reason))
            TextButton("Hunt again", ends = true) { shell.run { shell.api.delete("instances/${one.id}/series/${s.seriesArrId}/ignore"); shell.app.live.bump(Topic.ITEMS) } }
        }
    }
}

// ---- its connection ----

@Serializable
private data class Reached(val kind: String = "radarr", val name: String = "", val url: String = "", val key: String = "", val http: Boolean = false)

@Composable
fun EditInstancePage(id: Long?) {
    val shell = shell
    if (id == null) { InstanceForm(null); return }
    val loaded = rememberLoaded<Instance>("instance $id", Topic.INSTANCES) { get("instances/$id") }
    val one = loaded.value
    if (one != null) InstanceForm(one) else Column { TopBar("Edit the connection", { shell.back() }); Await(loaded) { } }
}

@Composable
private fun InstanceForm(one: Instance?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val spot = spot
    val start = Reached(one?.kind ?: "radarr", one?.name.orEmpty(), one?.baseUrl.orEmpty(), "", one?.allowHttp == true)
    var way by rememberDraft(start) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    var refused by remember(way) { mutableStateOf<Pair<String, String>?>(null) }
    var result by remember(way) { mutableStateOf<TestResult?>(null) }
    val url = way.url.trim()
    val badName = "At most 64 characters, and not empty.".takeIf { way.name.trim().length !in 1..64 }
    val badUrl = addressFault(url, way.http) ?: "At most 512 characters.".takeIf { url.length > 512 }
    val badKey = when {
        way.key.trim().length > 128 -> "At most 128 characters."
        way.key.isNotBlank() -> null
        one == null -> "Enter the key from its Settings, General."
        url != one.baseUrl -> "Another address needs the key again."
        else -> null
    }
    val app = app(way.kind)
    TopBar(if (one == null) "New instance" else "Edit ${one.name}", { shell.back() })
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.edge), Arrangement.spacedBy(12.dp)) {
        if (one == null) Choice("What it is", APPS.map { it.key to it.value.choice }, way.kind) { way = way.copy(kind = it) }
        Field(way.name, { way = way.copy(name = it) }, "Name", placeholder = app, error = refused?.takeIf { it.first == "name_taken" }?.second ?: badName.takeIf { tried })
        Field(way.url, { way = way.copy(url = it) }, "Address", placeholder = "https://${app.lowercase()}.example.com", hint = "With the URL base if it has one, such as https://example.com/${app.lowercase()}", error = badUrl.takeIf { tried }, typed = Typed.ADDRESS)
        Field(way.key, { way = way.copy(key = it) }, "API key", hint = if (one?.apiKeySet == true) "One is stored. Enter another to replace it." else "In $app under Settings, General.", error = refused?.takeIf { it.first == "api_key_required" }?.second ?: badKey.takeIf { tried }, typed = Typed.SECRET, last = true)
        Toggle("Allow plain HTTP", way.http) { way = way.copy(http = it) }
        if (way.http) Notice("Plain HTTP sends the API key unencrypted. Use it only for one on the same host or the same Docker network.")
        result?.let { r -> if (r.ok) Notice("$app ${r.version.orEmpty()} answered.", Icons.Check, title = "Connected") else Notice(failed(r.code, r.message, app), danger = true, title = "The test failed") }
        Button("Test the connection", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !shell.busy) {
            if (badUrl != null || badKey != null) tried = true
            else shell.run { result = null; result = shell.api.send("POST", "instances/test", ConnectionTest(allowHttp = way.http, apiKey = way.key.trim().takeIf { it.isNotEmpty() }, baseUrl = url, instanceId = one?.id.takeIf { way.key.isBlank() }, kind = way.kind)) }
        }
    }
    SaveBar(way != start, if (one == null) "Add it" else "Save") {
        tried = true
        if (badName == null && badUrl == null && badKey == null) shell.run {
            try {
                val saved: Instance = if (one == null) shell.api.send("POST", "instances", InstanceCreate(allowHttp = way.http, apiKey = way.key.trim(), baseUrl = url, kind = way.kind, name = way.name.trim()))
                else shell.api.send("PATCH", "instances/${one.id}", InstancePatch(allowHttp = way.http.takeIf { it != one.allowHttp }, apiKey = way.key.trim().takeIf { it.isNotEmpty() }, baseUrl = url.takeIf { it != one.baseUrl }, name = way.name.trim().takeIf { it != one.name }))
                shell.app.live.bump(Topic.INSTANCES)
                shell.leave(spot)
                if (one == null) shell.go(Page.OneInstance(saved.id)) else shell.say("Saved.")
            } catch (e: Refused) { if (e.code == "name_taken" || e.code == "api_key_required") refused = e.code!! to e.message.orEmpty() else throw e }
        }
    }
}

// ---- which target counts for what ----

private const val SAME = -2L
private const val SKIP = -1L
private val types = listOf("standard" to "Standard", "daily" to "Daily", "anime" to "Anime")
private fun Assignments.sorted() = copy(typeDefaults = typeDefaults.orEmpty().sortedBy { it.seriesType })

@Composable
fun InstanceTargetsPage(id: Long) {
    val shell = shell
    val loaded = rememberLoaded<Assignments>("assignments $id", Topic.SETUP) { get("instances/$id/assignments") }
    val one = rememberInstances().firstOrNull { it.id == id }
    val tags = rememberLoaded<List<TagOut>>("tags $id", Topic.INSTANCES) { get("instances/$id/tags") }
    val targets = rememberLoaded<List<Named>>("target names", Topic.SETUP) { get("targets") }
    val stored = loaded.value?.sorted()
    if (stored == null || one == null || tags.value == null || targets.value == null) {
        Column { TopBar("Targets", { shell.back() }); if (loaded.value == null) Await(loaded) { } else if (tags.value == null) Await(tags) { } else Await(targets) { } }
        return
    }
    var set by rememberDraft(stored) { stored }
    val names = targets.value.orEmpty().map { it.id to it.name }
    val choices = listOf(SKIP to "Skip, do not look at them") + names
    val labels = tags.value.orEmpty()
    fun label(tag: Long) = labels.firstOrNull { it.id == tag }?.label ?: "tag $tag (gone)"
    fun put(at: Int, rule: TagRule) { set = set.copy(overrides = set.overrides.mapIndexed { i, old -> if (i == at) rule else old }) }
    val taken = set.overrides.map { it.tagId to it.seriesType }.toSet()
    val sonarr = one.kind == "sonarr"
    SubPage("Targets", foot = {
        SaveBar(set.sorted() != stored) { shell.run { loaded.value = shell.api.send("PUT", "instances/$id/assignments", set); shell.app.live.bump(Topic.SETUP, Topic.ITEMS); shell.say("Saved. The findings are worked out again.") } }
    }) {
        if (names.isEmpty()) Notice("Until there is a target, every item is skipped. Tap to make one.", Icons.Aim, title = "No targets yet") { shell.go(Page.Targets) }
        Card(title = "For everything else") {
            Pick("Default target", choices, set.defaultTargetId ?: SKIP, hint = "For items that no rule below fits.") { set = set.copy(defaultTargetId = it.takeIf { it != SKIP }) }
        }
        if (sonarr) Card(title = "By the type of a series") {
            Muted("Counts when no tag fits.")
            for ((type, name) in types) {
                val own = set.typeDefaults.orEmpty().firstOrNull { it.seriesType == type }
                Pick(name, listOf(SAME to "As the default target") + choices, if (own == null) SAME else own.targetId ?: SKIP) { to ->
                    set = set.copy(typeDefaults = set.typeDefaults.orEmpty().filter { it.seriesType != type } + if (to == SAME) emptyList() else listOf(TypeDefault(seriesType = type, targetId = to.takeIf { it != SKIP })))
                }
            }
        }
        CardTitle("By tag")
        Note("The first tag an item carries wins${if (sonarr) ", over the types above" else ""}.")
        set.overrides.forEachIndexed { at, rule ->
            Card(title = "Rule ${at + 1}") {
                Pick("Tag", labels.filter { it.id == rule.tagId || (it.id to rule.seriesType) !in taken }.map { it.id to it.label } + if (labels.none { it.id == rule.tagId }) listOf(rule.tagId to label(rule.tagId)) else emptyList(), rule.tagId) { put(at, rule.copy(tagId = it)) }
                if (sonarr) Pick("Type of series", listOf<Pair<String?, String>>(null to "Any type") + types.filter { it.first == rule.seriesType || (rule.tagId to it.first) !in taken }.map { it.first to "${it.second} only" }, rule.seriesType) { put(at, rule.copy(seriesType = it)) }
                Pick("Target", choices, rule.targetId ?: SKIP) { put(at, rule.copy(targetId = it.takeIf { it != SKIP })) }
                Row {
                    fun move(by: Int) { set = set.copy(overrides = set.overrides.toMutableList().apply { add(at + by, removeAt(at)) }) }
                    IconButton(Icons.Up, "Move rule ${at + 1} up", enabled = at > 0) { move(-1) }
                    IconButton(Icons.Down, "Move rule ${at + 1} down", enabled = at < set.overrides.lastIndex) { move(1) }
                    Spacer(Modifier.weight(1f))
                    IconButton(Icons.Trash, "Remove rule ${at + 1}") { set = set.copy(overrides = set.overrides.filterIndexed { i, _ -> i != at }) }
                }
            }
        }
        val free = labels.firstOrNull { (it.id to null) !in taken }
        if (labels.isEmpty()) Muted(if (one.lastSync.at != null) "${one.name} had no tags at its last sync. Add one there, then sync again." else "The tags come with the first sync.")
        else if (free == null) Muted("Every tag has a rule.")
        else Button("Add a rule", Modifier.fillMaxWidth(), Icons.Plus) { set = set.copy(overrides = set.overrides + TagRule(tagId = free.id, targetId = set.defaultTargetId)) }
    }
}
