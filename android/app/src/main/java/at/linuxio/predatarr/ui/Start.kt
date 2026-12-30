package at.linuxio.predatarr.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.gen.Assignments
import at.linuxio.predatarr.data.gen.ContinueItem
import at.linuxio.predatarr.data.gen.DiscoveryStatus
import at.linuxio.predatarr.data.gen.Facets
import at.linuxio.predatarr.data.gen.SavedView
import at.linuxio.predatarr.data.gen.Updates
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Pending
import at.linuxio.predatarr.data.Problem
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.Stats
import at.linuxio.predatarr.data.Status
import at.linuxio.predatarr.data.Title
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.notify.watch
import java.io.IOException

private val side = Modifier.padding(horizontal = Sizes.edge)

/** What the start page shows, loaded in one go so that it does not grow piece by piece. */
class Overview(val instances: List<Instance>, val stats: Map<Long, Stats>, val problems: List<Problem>, val pending: Pending, val upcoming: Int, val latest: List<Title>, val version: String, val views: List<Pair<SavedView, Long>>, val watching: List<ContinueItem>, val steps: List<GuideStep>, val update: String?)

@Composable
fun StartPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    MainBar("Predatarr")
    val settings = settings
    val guide = settings.guide
    val overview = rememberLoaded("overview $guide ${settings.hiddenParts.sorted()}", Topic.INSTANCES, Topic.SETUP, Topic.ITEMS, Topic.QUEUE, Topic.LIBRARY, Topic.UPCOMING) {
        Overview(
            get("instances"), if (settings.shows(HomePart.NUMBERS) || settings.shows(HomePart.INSTANCES)) get<List<Stats>>("stats").associateBy { it.instanceId } else emptyMap(),
            if (settings.shows(HomePart.PROBLEMS)) get("system/problems") else emptyList(), if (settings.shows(HomePart.NUMBERS)) get("queue/pending") else Pending(),
            if (settings.shows(HomePart.UPCOMING)) get<DiscoveryStatus>("discovery/status").run { if (enabled) counts["proposed"]?.toInt() ?: 0 else 0 } else 0,
            if (settings.shows(HomePart.LATEST)) get<Shelf>("library", "sort" to "-added", "limit" to 12).items else emptyList(), get<Status>("system/status").version,
            if (!settings.shows(HomePart.VIEWS)) emptyList() else get<List<SavedView>>("views").filter { it.dashboard }.map { it to get<Facets>("items/facets", *FindingsView.of(it.query).asked().toTypedArray()).total },
            if (settings.shows(HomePart.WATCHING)) get("watch/continue") else emptyList(), if (guide) steps() else emptyList(),
            // a server from before 7.1 does not know the question
            try { get<Updates>("system/updates").available } catch (e: Refused) { if (e.status == 404) null else throw e },
        )
    }
    // what somebody sees here need not be told any more; what is hidden here still is
    val seen = settings.copy(
        watchDownloads = settings.watchDownloads && settings.shows(HomePart.NUMBERS), watchProblems = settings.watchProblems && settings.shows(HomePart.PROBLEMS),
        watchUpcoming = settings.watchUpcoming && settings.shows(HomePart.UPCOMING),
    )
    LaunchedEffect(overview.value) { if (overview.value != null) try { shell.app.watch(quietly = true, seen) } catch (_: IOException) { } }
    Await(overview) { all ->
        val scroll = rememberScrollState()
        OnAgain { scroll.animateScrollTo(0) }
        Column(Modifier.fillMaxSize().verticalScroll(scroll).padding(top = 8.dp, bottom = 24.dp), Arrangement.spacedBy(16.dp)) {
            if (settings.shows(HomePart.SEARCH)) SearchEntry()
            if (all.steps.any { !it.done }) Guide(all.steps)
            if (all.instances.isEmpty()) { if (!guide) NoInstances(); return@Column }
            if (settings.shows(HomePart.NUMBERS)) Numbers(all)
            val shortcuts = listOf(
                Triple(Icons.Film, "Add movie" to "Add a movie", Page.FindTitle("movie")), Triple(Icons.Tv, "Add series" to "Add a series", Page.FindTitle("series")),
                Triple(Icons.Search, "Releases" to "Find a release", Page.FindRelease()), Triple(Icons.Calendar, "Upcoming" to "Upcoming titles", Page.Upcoming),
                Triple(Icons.History, "Activity" to "Activity", Page.Activity),
            ).filter { settings.shows(it.third) }.map { (icon, words, page) -> Tool(icon, words.first, words.second) { shell.go(page) } }
            if (shortcuts.isNotEmpty() && settings.shows(HomePart.SHORTCUTS)) Quick(shortcuts, side)
            if (all.problems.isNotEmpty()) ProblemCard(all.problems)
            // the version met first is no news
            LaunchedEffect(all.version) { if (settings.newsSeen.isEmpty()) shell.app.store.settings { it.copy(newsSeen = all.version) } }
            val updated = settings.newsSeen.isNotEmpty() && older(settings.newsSeen, all.version)
            if (all.update != null || updated) Card(side, 0.dp) {
                NavRow(if (all.update != null) "Version ${all.update} is available" else "The server was updated to ${all.version}", "See what is new", Icons.Up) { shell.go(Page.SettingsGroup("updates")) }
            }
            if (all.upcoming > 0) Card(side, 0.dp) {
                NavRow("Upcoming titles", "${count(all.upcoming, "title")} to review", Icons.Calendar) { shell.go(Page.Upcoming) }
            }
            Watching(all.watching)
            if (all.views.isNotEmpty()) Card(side, 0.dp, "Your views") { for ((view, n) in all.views) NavRow(view.name, null, Icons.Bookmark, trailing = { Text(number(n), color = look.muted) }) { shell.findings = FindingsView.of(view.query); shell.go(Page.Findings) } }
            if (settings.shows(HomePart.INSTANCES)) Card(side, 4.dp, "Sonarr and Radarr") { for (instance in all.instances) InstanceRow(instance, all.stats[instance.id]) }
            Latest(all.latest)
            Row(side, verticalAlignment = Alignment.CenterVertically) {
                Muted("Version ${all.version} on ${shell.api.server.host}", Modifier.weight(1f).padding(horizontal = 6.dp))
                TextButton("Edit this page", ends = true) { shell.go(Page.HomeParts) }
            }
        }
    }
}

/** Looks like the search, and leads to it. */
@Composable
private fun SearchEntry() {
    val shell = shell
    Row(
        side.fillMaxWidth().heightIn(min = 54.dp).tap(Shapes.round, look.surface) { shell.place = 0; shell.shelf = ShelfView(now = true); shell.go(Page.Library) }
            .semantics { contentDescription = "Search the library" }.padding(horizontal = 16.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Pic(Icons.Search, look.muted, 22.dp)
        Text("Search the library", Modifier.clearAndSetSemantics { }, look.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** How much there is to look at. A download that waits for a decision stands out; nothing else on this page does. */
@Composable
private fun Numbers(all: Overview) = Row(side.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val below = all.stats.values.sumOf { it.statuses["violation"] ?: 0 }
    val gone = all.stats.values.sumOf { it.statuses["missing"] ?: 0 }
    val waiting = all.pending.proposed
    Number(below + gone, if (gone > 0) "to fix, ${number(gone)} without a file" else "to fix", false, Modifier.weight(1f)) {
        shell.findings = FindingsView()
        shell.go(Page.Findings)
    }
    Number(waiting, if (waiting == 1) "download to review" else "downloads to review", waiting > 0, Modifier.weight(1f)) {
        shell.downloads = 0
        shell.go(Page.Downloads)
    }
}

@Composable
private fun Number(n: Int, text: String, strong: Boolean, modifier: Modifier, onClick: () -> Unit) = Column(
    modifier.fillMaxHeight().tap(Shapes.round, if (strong) look.header else look.surface, if (strong) look.header.darker() else null, onTap = onClick).padding(Sizes.pad),
) {
    Text(number(n), color = if (strong) Color.White else look.text, style = Type.figure.atMost(44.dp), maxLines = 1)
    Text(text, color = if (strong) Color.White else look.muted, style = Type.muted)
}

/** Up to five things that are done often, each one tap away. */
@Composable
private fun Quick(tools: List<Tool>, modifier: Modifier = Modifier) = Row(modifier.fillMaxWidth(), Arrangement.spacedBy(4.dp)) {
    // large letters need more room for a word
    for (tool in if (LocalDensity.current.fontScale > 1.25f) tools.take(3) else tools) {
        val source = remember { MutableInteractionSource() }
        val ground = eased(if (source.touched()) look.pressed else look.accentSoft)
        Column(
            Modifier.weight(1f).clickable(source, null, role = Role.Button, onClick = tool.onClick).semantics { contentDescription = tool.name },
            Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally,
        ) {
            Box(Modifier.size(56.dp).background(ground, RoundedCornerShape(18.dp)), Alignment.Center) { Pic(tool.icon, look.accentText) }
            Text(tool.text, Modifier.clearAndSetSemantics { }, look.text, style = Type.tag, textAlign = TextAlign.Center, maxLines = 2)
        }
    }
}

@Composable
private fun ProblemCard(problems: List<Problem>) {
    val shell = shell
    Card(side, 0.dp, "Needs attention", "Show all".takeIf { problems.size > 2 }, { shell.go(Page.Problems) }) { for (problem in problems.take(2)) ProblemRow(problem) }
}

@Composable
fun ProblemRow(problem: Problem) {
    val shell = shell
    NavRow(problem.titled(), problem.why(), Icons.Alert, if (problem.severity == "error") look.danger else look.warn) { shell.go(Page.Problems) }
}

/** An instance, and how much of its library is as it should be. */
@Composable
private fun InstanceRow(instance: Instance, stats: Stats?) {
    val shell = shell
    val (word, mood) = instance.state()
    val counted = stats?.run { total - (statuses["ignored"] ?: 0) - (statuses["excluded"] ?: 0) } ?: 0
    val good = stats?.statuses?.get("ok") ?: 0
    Column(Modifier.fillMaxWidth().tap { shell.go(Page.OneInstance(instance.id)) }.padding(vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Sign(if (instance.kind == "radarr") Icons.Film else Icons.Tv)
            Lines(instance.name, if (instance.run.syncing) PHASE.of(instance.run.phase).ifEmpty { "Syncing" } else if (counted > 0) "${number(good)} of ${number(counted)} meet their target" else if ((stats?.total ?: 0) > 0) "Nothing to check, every title is skipped" else "Nothing synced yet")
            MoodTag(word, mood)
        }
        if (counted > 0) Row(Modifier.fillMaxWidth()) {
            Spacer(Modifier.width(54.dp))
            Box(Modifier.weight(1f)) { Bar(good.toFloat() / counted) }
        }
    }
}

/** What came into the library last, on a shelf that is pushed aside. */
@Composable
private fun Latest(titles: List<Title>) {
    if (titles.isEmpty()) return
    val shell = shell
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CardTitle("Latest in the library", side, action = "Show all") { shell.place = 0; shell.shelf = ShelfView(); shell.go(Page.Library) }
        Row(Modifier.horizontalScroll(rememberScrollState()).height(IntrinsicSize.Min).then(side), Arrangement.spacedBy(10.dp)) {
            for (title in titles) Column(Modifier.width(116.dp).fillMaxHeight().tap(Shapes.round, look.surface) { shell.go(Page.OneTitle(title.id)) }.padding(8.dp), Arrangement.spacedBy(4.dp)) {
                Poster(shell.api.poster(title), 100.dp, Modifier.fillMaxWidth().height(150.dp), mediaIcon(title.media))
                Text(title.title, color = look.text, style = Type.small.strong(), maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text("${title.year ?: ""}", color = look.muted, style = Type.small, maxLines = 1)
            }
        }
    }
}

/** What was watched and not finished, to go on where it stopped. */
@Composable
private fun Watching(items: List<ContinueItem>) {
    if (items.isEmpty()) return
    val shell = shell
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        CardTitle("Continue watching", side)
        Row(Modifier.horizontalScroll(rememberScrollState()).height(IntrinsicSize.Min).then(side), Arrangement.spacedBy(10.dp)) {
            for (one in items) Column(Modifier.width(116.dp).fillMaxHeight().tap(Shapes.round, look.surface) { shell.go(Page.Watch(at.linuxio.predatarr.ui.Start.Entry(one.libraryId))) }.padding(8.dp), Arrangement.spacedBy(6.dp)) {
                Poster(one.posterVersion?.let { shell.api.url("nzb-library/${one.libraryId}/poster", "v" to it) }, 100.dp, Modifier.fillMaxWidth().height(150.dp), Icons.Play)
                Bar(if (one.duration > 0) one.seconds.toFloat() / one.duration else 0f)
                Text(one.name, color = look.text, style = Type.small, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** One of the few steps from a fresh server to one that hunts, ticked by how things really are. */
class GuideStep(val title: String, val done: Boolean, val why: String, val action: String, val page: Page)

internal fun stepsOf(instances: List<Instance>, targets: Int, assigned: Map<Long, Assignments>): List<GuideStep> {
    val open = instances.firstOrNull { one -> assigned[one.id]?.run { defaultTargetId == null && overrides.none { it.targetId != null } && typeDefaults.orEmpty().none { it.targetId != null } } != false }
    val unread = instances.firstOrNull { it.lastSync.at == null }
    return listOf(
        GuideStep("Connect Radarr or Sonarr", instances.isNotEmpty(), "Predatarr reads the library with the address and the API key, which is in the *arr under Settings, General. It never deletes movies, series or files.", "Add an instance", Page.EditInstance()),
        GuideStep("Say what a good file has", targets > 0, "A target lists the audio and subtitle languages and the quality you want, for example Japanese audio with English subtitles.", "New target", Page.OneTarget()),
        GuideStep("Give each instance a target", instances.isNotEmpty() && open == null, (open?.let { "${it.name} has no target yet, so nothing in it is checked. " } ?: "") + "Pick one for the whole instance; tags can choose another one for some items.", "Choose targets", open?.let { Page.InstanceTargets(it.id) } ?: Page.Instances),
        GuideStep("Let the first sync finish", instances.isNotEmpty() && unread == null, "Predatarr reads the library, checks every file against its target and then hunts for fixes by itself, within the limits you set.", "Watch it", unread?.let { Page.OneInstance(it.id) } ?: Page.Instances),
    )
}

private suspend fun at.linuxio.predatarr.data.Api.steps(): List<GuideStep> {
    val instances: List<Instance> = get("instances")
    return stepsOf(instances, get<List<Named>>("targets").size, instances.associate { it.id to get("instances/${it.id}/assignments") })
}

@Composable
private fun Guide(steps: List<GuideStep>) {
    val shell = shell
    val at = steps.firstOrNull { !it.done } ?: return
    Card(side, 8.dp, "Get started", "Hide", { shell.app.store.settings { it.copy(guide = false) } }) {
        Muted("${steps.count { it.done }} of ${steps.size} steps done. Predatarr works by itself once they are.")
        steps.forEachIndexed { i, step ->
            Row(Modifier.semantics(mergeDescendants = true) { }, Arrangement.spacedBy(12.dp)) {
                if (step.done) Pic(Icons.Check, look.accentText, 20.dp, Modifier.semantics { contentDescription = "Done" }) else Text("${i + 1}", Modifier.width(20.dp), look.muted, textAlign = TextAlign.Center)
                Text(step.title, color = if (step === at) look.text else look.muted, style = if (step === at) Type.row else Type.label)
            }
            if (step === at) { Muted(step.why); Button(step.action, Modifier.fillMaxWidth(), primary = true) { shell.go(step.page) } }
        }
    }
}

@Composable
private fun NoInstances() {
    val shell = shell
    Empty(Icons.Server, "No Sonarr or Radarr yet", "Predatarr has nothing to look after. Connect Sonarr or Radarr, and everything about them shows up here.", "Connect one") { shell.go(Page.EditInstance()) }
}

fun mediaIcon(media: String): ImageVector = if (media == "movie") Icons.Film else Icons.Tv

/** Every problem there is, and where it can be solved. */
@Composable
fun ProblemsPage() = SubPage("Needs attention") {
    val shell = shell
    Await(rememberLoaded<List<Problem>>("problems", Topic.INSTANCES) { get("system/problems") }) { problems ->
        if (problems.isEmpty()) return@Await Empty(Icons.Check, "All is well", "Predatarr has nothing to report.")
        Card(spacing = 0.dp) {
            for (problem in problems) NavRow(problem.titled(), problem.why(), Icons.Alert, if (problem.severity == "error") look.danger else look.warn) { shell.open(pageOf(problem.page)) }
        }
        Muted("A tap opens the place where it can be solved.", Modifier.padding(6.dp))
    }
}
