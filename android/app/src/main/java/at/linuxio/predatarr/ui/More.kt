package at.linuxio.predatarr.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Candidate
import at.linuxio.predatarr.data.Discovered
import at.linuxio.predatarr.data.DiscoveryActions
import at.linuxio.predatarr.data.DiscoveryStatus
import at.linuxio.predatarr.data.History
import at.linuxio.predatarr.data.Hunt
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Topic
import kotlinx.coroutines.delay
import at.linuxio.predatarr.data.Page as Answer

// ---- one Sonarr or Radarr ----

@Composable
fun InstancePage(id: Long) {
    val shell = shell
    val context = LocalContext.current
    val loaded = rememberLoaded<Instance>("instance $id", Topic.INSTANCES, Topic.HUNTS) { get("instances/$id") }
    // the numbers of a sync go up without a word from the server for each
    val busy = loaded.value?.run?.run { syncing || running } == true
    LaunchedEffect(busy) { while (busy) { delay(2000); loaded.again() } }
    SubPage(loaded.value?.name.orEmpty(), { IconButton(Icons.Outside, "Open in the web interface") { shell.site(context, "/instances/$id") } }) {
        Await(loaded) { Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { InstanceCards(it) } }
    }
}

@Composable
private fun InstanceCards(instance: Instance) {
    val shell = shell
    val now = now
    val (word, mood) = instance.state()
    fun order(what: String, said: String) = shell.run {
        shell.api.order("instances/${instance.id}/$what")
        shell.app.live.bump(Topic.INSTANCES)
        shell.say(said)
    }
    when {
        instance.pausedReason == "auth_failed" -> Notice("${instance.name} refused the stored key, so syncing is paused. Enter the current key in the web interface.", danger = true, title = "API key rejected")
        instance.pausedReason != null -> Notice("No syncs, hunts or looks at the queue. Resume to carry on.", Icons.Pause, title = "Paused")
        !instance.enabled -> Notice("Predatarr ignores this instance. It is switched on in the web interface.", Icons.Pause, title = "Disabled")
        instance.lastSync.ok == false -> Notice(SYNC_ERROR.of(instance.lastSync.error), danger = true, title = "The last sync failed")
    }
    if (instance.health.errors + instance.health.warnings > 0) Notice(
        instance.health.first ?: "Its health page says more.",
        title = "${app(instance.kind)} reports ${listOfNotNull(count(instance.health.errors, "error").takeIf { instance.health.errors > 0 }, count(instance.health.warnings, "warning").takeIf { instance.health.warnings > 0 }).joinToString(" and ")}",
    )
    Card(spacing = 2.dp) {
        Fact("State", word, trailing = { MoodTag(if (mood == Mood.GOOD) "Good" else word, mood) })
        Fact(app(instance.kind), parts(instance.version?.let { "version $it" }, count(instance.items, "item")))
        val run = instance.run
        Fact(
            "Library", if (run.syncing) parts(PHASE.of(run.phase).ifEmpty { "Syncing" }, if (run.total > 0) "${number(run.done)} of ${number(run.total)}" else null)
            else parts("synced ${ago(instance.lastSync.at, now)}", run.nextSyncAt?.let { "next ${ago(it, now, true)}" }).replaceFirstChar(Char::uppercase),
        )
        if (run.syncing && run.total > 0) Bar(run.done.toFloat() / run.total)
        Fact(
            "Hunt", if (run.running) "Searching now" else if (!instance.hunt.scheduleOpen) "Quiet hours"
            else parts("last ${ago(instance.hunt.lastCycleAt, now)}", run.nextCycleAt?.let { "next ${ago(it, now, true)}" }).replaceFirstChar(Char::uppercase),
        )
        Fact("Searches", "${number(instance.hunt.unitsLastHour)} of ${number(instance.hunt.hourlyCap)} this hour, ${number(instance.hunt.unitsLastDay)} of ${number(instance.hunt.dailyCap)} today")
        if (instance.hunt.lastCycleError != null) Fact("Last hunt", SYNC_ERROR.of(instance.hunt.lastCycleError))
    }
    val works = instance.enabled && instance.pausedReason == null
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Button("Sync", Modifier.weight(1f), Icons.Refresh, enabled = works && !instance.run.syncing) { order("sync", "The library is being read.") }
        Button("Hunt now", Modifier.weight(1f), Icons.Hunt, enabled = works && !instance.run.running) { order("hunt", "The hunt begins.") }
    }
    if (instance.enabled) {
        if (instance.pausedReason != null) Button("Resume", Modifier.fillMaxWidth(), Icons.Play, primary = true) { order("resume", "${instance.name} carries on.") }
        else Button("Pause", Modifier.fillMaxWidth(), Icons.Pause) { order("pause", "${instance.name} is paused.") }
    }
    Card(spacing = 0.dp) {
        NavRow("Its findings", "What does not meet the target", Icons.Hunt) { shell.findings = FindingsView(instance = instance.id); shell.go(Page.Findings) }
        NavRow("Its library", null, Icons.Library) { shell.shelf = ShelfView(instance = instance.id); shell.go(Page.Library) }
    }
}

// ---- upcoming titles ----

private val views = listOf(
    "To review" to "proposed", "Added" to "approved,adding,added,season_monitored", "Waiting" to "unmapped,pending", "Skipped" to "skipped,filtered_out,expired", "Rejected" to "rejected,failed",
)

@Composable
fun UpcomingPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val context = LocalContext.current
    var at by rememberSaveable { mutableIntStateOf(0) }
    var opened by remember { mutableStateOf<Candidate?>(null) }
    TopBar("Upcoming titles", { shell.back() })
    val status = rememberLoaded<DiscoveryStatus>("discovery", Topic.UPCOMING) { get("discovery/status") }.value
    if (status?.enabled == false) return@Column Empty(Icons.Calendar, "Not in use", "Predatarr can look for new anime, series and movies by your rules, and propose them here. The rules are made in the web interface.", "Open the web interface") { shell.site(context, "/upcoming") }
    val n = status?.counts?.get("proposed") ?: 0
    Tabs(views.mapIndexed { i, (name) -> if (i == 0 && n > 0) "$name · $n" else name }, at) { at = it }
    val states = views[at].second
    val list = rememberPaged<Candidate>("upcoming $states", Topic.UPCOMING, id = { it.anilistId }) { after ->
        get<Answer<Candidate>>("discovery/candidates", "state" to states, "cursor" to after, "limit" to 50).let { Chunk(it.items, it.nextCursor) }
    }
    LongList(list, { it.anilistId }, { Empty(Icons.Calendar, if (at == 0) "Nothing to review" else "Nothing here", if (at == 0) "What your rules find next shows up here." else "No title is in this state.") }, Modifier.weight(1f)) { title, first, last ->
        CardRow(first, last, onClick = { opened = title }) {
            Poster(if (title.hasCover) shell.api.url("discovery/candidates/${title.anilistId}/cover") else null, 44.dp, posterSize, if (title.catalog == "movies") Icons.Film else Icons.Tv)
            Lines(title.title, parts(title.start.text(), FORMAT.of(title.format)), if (at == 0) title.decision?.plan?.text() else title.decision?.reason?.let { DISCOVERY_REASON.of(it) } ?: title.genres.take(3).joinToString(", "))
            if (at != 0) MoodTag(DISCOVERY_STATE.of(title.decision?.state), when (title.decision?.state) { "added", "season_monitored" -> Mood.GOOD; "failed" -> Mood.BAD; "approved", "adding" -> Mood.BUSY; else -> Mood.QUIET })
        }
    }
    BottomSheet(opened, { "Upcoming" }, { opened = null }) { title -> CandidateSheet(title) { opened = null } }
}

@Composable
private fun CandidateSheet(title: Candidate, onClose: () -> Unit) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val context = LocalContext.current
    val state = title.decision?.state
    fun decide(action: String, said: String) {
        onClose()
        shell.run {
            val done = shell.api.post<DiscoveryActions, Discovered>("discovery/actions", DiscoveryActions(action, listOf(title.anilistId)))
            shell.app.live.bump(Topic.UPCOMING)
            shell.say(if (done.affected.isEmpty()) "It has changed meanwhile, so nothing was done." else said)
        }
    }
    Card {
        Text(title.title, color = look.text, style = Type.title)
        Muted(parts(FORMAT.of(title.format), title.start.text(), title.episodes?.let { count(it, "episode") }, title.studios.take(2).joinToString(", ")))
        if (title.genres.isNotEmpty()) Muted(title.genres.joinToString(", "))
        title.decision?.plan?.let { Fact(if (it.kind == "add_movie") "In Radarr" else "In Sonarr", it.text()) }
        FactIf("Because", title.decision?.reason?.let { DISCOVERY_REASON.of(it) })
    }
    if (state == "proposed") Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Button("Reject", Modifier.weight(1f), Icons.Close) { decide("reject", "${title.title} was rejected.") }
        Button("Approve", Modifier.weight(1f), Icons.Check, primary = true) { decide("approve", "${title.title} will be added.") }
    } else if (state in listOf("rejected", "failed", "skipped", "expired")) Button("Look at it again", Modifier.fillMaxWidth(), Icons.Refresh) { decide("reset", "Predatarr decides about it anew.") }
    if (title.siteUrl != null) TextButton("Read more on the web") { shell.web(context, title.siteUrl) }
}

// ---- what was done ----

@Composable
fun ActivityPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    TopBar("Activity", { shell.back() })
    val history = rememberLoaded<History>("history", Topic.HUNTS) { get("stats/history", "days" to 14) }.value
    val list = rememberPaged<Hunt>("hunts", Topic.HUNTS, id = { it.id }) { after ->
        val page = get<List<Hunt>>("hunts", "before" to after, "limit" to 50, "items" to 1)
        Chunk(page, page.lastOrNull()?.takeIf { page.size == 50 }?.id?.toString())
    }
    LongList(
        list, { it.id }, { Empty(Icons.History, "Nothing yet", "The searches predatarr sends are listed here.") }, Modifier.weight(1f),
        head = {
            if (history != null && history.days.isNotEmpty()) item("days") {
                Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(12.dp)) {
                    Card {
                        Bars("Fixed in the last 14 days", history.days.map { it.fixed })
                        Bars("Searches", history.days.map { it.searches })
                    }
                    CardTitle("Searches", Modifier.padding(bottom = 8.dp))
                }
            }
        },
    ) { hunt, first, last ->
        val item = hunt.items.firstOrNull()
        CardRow(first, last, onClick = { if (item != null) shell.go(Page.OneItem(item.id)) }) {
            val mood = when (hunt.state) { "completed" -> Mood.GOOD; "dispatching", "dispatched" -> Mood.BUSY; "failed", "dispatch_failed" -> Mood.BAD; else -> Mood.QUIET }
            Sign(Icons.Hunt, mood)
            Lines(
                (item?.let { if (hunt.command == "SeasonSearch") "${it.title} ${episode(it.season, null)}" else if (it.season != null) "${it.title} ${episode(it.season, it.episode)}" else it.title } ?: COMMAND.of(hunt.command)) + if (hunt.itemCount > 1 && hunt.command != "SeasonSearch") " and ${hunt.itemCount - 1} more" else "",
                hunt.result(), parts(COMMAND.of(hunt.command), hunt.instanceName, ago(hunt.createdAt, now)),
            )
            if (mood != Mood.GOOD) MoodTag(HUNT_RECORD.of(hunt.state), mood)
        }
    }
}

/** One bar a day, the last one today. Its words say what is seen, for those who hear it. */
@Composable
private fun Bars(name: String, days: List<Int>) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    val most = days.maxOrNull()?.coerceAtLeast(1) ?: 1
    Row(verticalAlignment = Alignment.CenterVertically) {
        Label(name, Modifier.weight(1f))
        Bubble(number(days.sum()), style = Type.small)
    }
    Row(Modifier.fillMaxWidth().height(56.dp).semantics { contentDescription = "$name: ${days.joinToString(", ")}" }, Arrangement.spacedBy(4.dp), Alignment.Bottom) {
        for (day in days) Box(Modifier.weight(1f).fillMaxHeight(), Alignment.BottomCenter) {
            Box(Modifier.fillMaxWidth().fillMaxHeight((day.toFloat() / most).coerceAtLeast(0.04f)).background(if (day == 0) look.surface2 else look.accent, RoundedCornerShape(3.dp)))
        }
    }
}
