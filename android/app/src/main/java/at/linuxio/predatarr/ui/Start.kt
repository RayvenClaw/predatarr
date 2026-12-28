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
import at.linuxio.predatarr.data.DiscoveryStatus
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Pending
import at.linuxio.predatarr.data.Problem
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.Stats
import at.linuxio.predatarr.data.Status
import at.linuxio.predatarr.data.Title
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.notify.watch
import java.io.IOException

private val side = Modifier.padding(horizontal = Sizes.pad)

/** What the start page shows, loaded in one go so that it does not grow piece by piece. */
class Overview(val instances: List<Instance>, val stats: Map<Long, Stats>, val problems: List<Problem>, val pending: Pending, val upcoming: Int, val latest: List<Title>, val version: String)

@Composable
fun StartPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    MainBar("Predatarr")
    val overview = rememberLoaded("overview", Topic.INSTANCES, Topic.ITEMS, Topic.QUEUE, Topic.LIBRARY, Topic.UPCOMING) {
        Overview(
            get("instances"), get<List<Stats>>("stats").associateBy { it.instanceId }, get("system/problems"), get("queue/pending"),
            get<DiscoveryStatus>("discovery/status").run { if (enabled) counts["proposed"] ?: 0 else 0 },
            get<Shelf>("library", "sort" to "-added", "limit" to 12).items, get<Status>("system/status").version,
        )
    }
    // what somebody sees here need not be told any more
    LaunchedEffect(overview.value) { if (overview.value != null) try { shell.app.watch(quietly = true) } catch (_: IOException) { } }
    Await(overview) { all ->
        val scroll = rememberScrollState()
        OnAgain { scroll.animateScrollTo(0) }
        Column(Modifier.fillMaxSize().verticalScroll(scroll).padding(top = 8.dp, bottom = 24.dp), Arrangement.spacedBy(16.dp)) {
            SearchEntry()
            if (all.instances.isEmpty()) return@Column NoInstances()
            Numbers(all)
            Quick(
                listOf(
                    Tool(Icons.Film, "Add movie", "Add a movie") { shell.go(Page.FindTitle("movie")) },
                    Tool(Icons.Tv, "Add series", "Add a series") { shell.go(Page.FindTitle("series")) },
                    Tool(Icons.Search, "Releases", "Find a release") { shell.go(Page.FindRelease) },
                    Tool(Icons.Calendar, "Upcoming", "Upcoming titles") { shell.go(Page.Upcoming) },
                    Tool(Icons.History, "Activity") { shell.go(Page.Activity) },
                ), side,
            )
            if (all.problems.isNotEmpty()) ProblemCard(all.problems)
            if (all.upcoming > 0) Card(side, 0.dp) {
                NavRow("Upcoming titles", "${count(all.upcoming, "title")} to review", Icons.Calendar) { shell.go(Page.Upcoming) }
            }
            Card(side, 4.dp, "Sonarr and Radarr") { for (instance in all.instances) InstanceRow(instance, all.stats[instance.id]) }
            Latest(all.latest)
            Muted("Version ${all.version} on ${shell.api.server.host}", side.padding(horizontal = 6.dp))
        }
    }
}

/** Looks like the search, and leads to it. */
@Composable
private fun SearchEntry() {
    val shell = shell
    Row(
        side.fillMaxWidth().heightIn(min = 54.dp).tap(Shapes.round, look.surface) { shell.shelf = ShelfView(now = true); shell.go(Page.Library) }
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
        CardTitle("Latest in the library", side, action = "Show all") { shell.shelf = ShelfView(); shell.go(Page.Library) }
        Row(Modifier.horizontalScroll(rememberScrollState()).height(IntrinsicSize.Min).then(side), Arrangement.spacedBy(10.dp)) {
            for (title in titles) Column(Modifier.width(116.dp).fillMaxHeight().tap(Shapes.round, look.surface) { shell.go(Page.OneTitle(title.id)) }.padding(8.dp), Arrangement.spacedBy(4.dp)) {
                Poster(shell.api.poster(title), 100.dp, Modifier.fillMaxWidth().height(150.dp), mediaIcon(title.media))
                Text(title.title, color = look.text, style = Type.small.strong(), maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text("${title.year ?: ""}", color = look.muted, style = Type.small, maxLines = 1)
            }
        }
    }
}

@Composable
private fun NoInstances() {
    val shell = shell
    val context = androidx.compose.ui.platform.LocalContext.current
    Empty(Icons.Server, "No Sonarr or Radarr yet", "Predatarr has nothing to look after. Connect Sonarr or Radarr in the web interface, and everything about them shows up here.", "Open the web interface") { shell.site(context, "/instances") }
}

fun mediaIcon(media: String): ImageVector = if (media == "movie") Icons.Film else Icons.Tv

/** Every problem there is, and where it can be solved. */
@Composable
fun ProblemsPage() = SubPage("Needs attention") {
    val shell = shell
    val context = androidx.compose.ui.platform.LocalContext.current
    Await(rememberLoaded<List<Problem>>("problems", Topic.INSTANCES) { get("system/problems") }) { problems ->
        if (problems.isEmpty()) return@Await Empty(Icons.Check, "All is well", "Predatarr has nothing to report.")
        Card(spacing = 0.dp) {
            for (problem in problems) NavRow(problem.titled(), problem.why(), Icons.Alert, if (problem.severity == "error") look.danger else look.warn, trailing = { Pic(Icons.Outside, look.muted, 18.dp) }) { shell.site(context, problem.page) }
        }
        Muted("A tap opens the place in the web interface where it can be solved.", Modifier.padding(6.dp))
    }
}
