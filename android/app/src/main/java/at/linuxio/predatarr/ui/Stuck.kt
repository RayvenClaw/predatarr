package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

/** Why a finding is still open, and what helps. */
private class Cause(val label: String, val text: String, val help: Help? = null)
private enum class Help { RETRY, LANGUAGE, IGNORE, HUNT, PREFLIGHT, DUBS, SETTINGS }

private val causes = mapOf(
    "looping" to Cause("Upgrade loop", "Imported again and again without fixing it, so predatarr stopped searching. If the files do not say which language their audio is, say it here; else look at the group and try again.", Help.RETRY),
    "given_up" to Cause("Given up", "Every attempt was used up. It is tried again after a while, or now.", Help.RETRY),
    "untagged_audio" to Cause("Audio without a language", "The file has audio, but nothing says which language it is. Say it once for the whole series or movie.", Help.LANGUAGE),
    "no_release" to Cause("No usable release", "A release check found nothing Sonarr or Radarr could use. Hunts skip these until the check is out of date.", Help.IGNORE),
    "long_shot" to Cause("Long shot", "Searches for titles like these rarely bring a fix, so they share a small part of the day's searches. Ignore what you do not mind keeping as it is.", Help.IGNORE),
    "not_hunted" to Cause("Not hunted", "Hunting is off for the instance, or this kind of problem is only reported.", Help.SETTINGS),
    "waiting" to Cause("Waiting for its next search", "Searched not long ago. The wait grows with every search that finds nothing.", Help.HUNT),
    "due" to Cause("Next in line", "Searched in one of the next cycles.", Help.HUNT),
    "in_progress" to Cause("In progress", "Being searched or downloaded right now."),
    "no_dub" to Cause(BLOCKED.of("no_dub"), "No indexer has ever listed one. A single release ends this by itself; the title's page shows what is known for each season.", Help.DUBS),
)

private fun causeOf(code: String) = causes[code] ?: Cause(BLOCKED.of(code), "A setting in Sonarr or Radarr stops every fix. The checks of the instance show which, and what to change.", Help.PREFLIGHT)

@Serializable private data class StuckView(val cause: String? = null, val instance: Long? = null, val q: String = "")

/** Why findings stay open, by cause, and one thing to do for each title. */
@Composable
fun StuckPage(instance: Long?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    var view by rememberDraft { StuckView(instance = instance) }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { delay(300); q = view.q } }
    val asked = view.copy(q = q.trim())
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    var head by remember { mutableStateOf<StuckOut?>(null) }
    var picked by remember { mutableStateOf<StuckTitle?>(null) }
    TopBar("Why stuck", { shell.back() })
    SearchBar(view.q, "Search titles") { view = view.copy(q = it) }
    if (instances.size > 1) ChipLine(Modifier.padding(vertical = 8.dp)) { for (one in instances) Chip(one.name, view.instance == one.id) { view = view.copy(instance = if (view.instance == one.id) null else one.id) } }
    val list = rememberPaged<StuckTitle>("stuck $asked", Topic.ITEMS, id = { "${it.instanceId} ${it.seriesArrId ?: "i${it.itemIds.firstOrNull()}"}" }) { after ->
        val page = get<StuckOut>("stuck", "cause" to asked.cause, "instance" to asked.instance, "q" to asked.q, "offset" to after)
        if (after == null) head = page
        Chunk(page.titles, page.nextOffset?.toString())
    }
    val now = now
    val cause = asked.cause
    LongList(
        list, { "${it.instanceId} ${it.seriesArrId ?: "i${it.itemIds.firstOrNull()}"}" }, {
            val h = head
            if (h == null || h.causes.isEmpty()) Empty(Icons.Check, if (asked.q.isEmpty()) "Nothing is stuck" else "No open finding has this title", if (asked.q.isEmpty()) "No finding is open, apart from those you ignored." else "Try another word.")
            else Column(Modifier.padding(horizontal = Sizes.edge, vertical = 8.dp), Arrangement.spacedBy(12.dp)) { Causes(h, cause) { view = view.copy(cause = it) } }
        }, Modifier.weight(1f),
        head = {
            item("head") {
                val h = head
                if (h != null) Column(Modifier.padding(horizontal = Sizes.edge).padding(bottom = 12.dp), Arrangement.spacedBy(12.dp)) { Causes(h, cause) { view = view.copy(cause = it) } }
            }
        },
    ) { t, first, last ->
        CardRow(first, last, onClick = { picked = t }) {
            Sign(mediaIcon(t.media))
            Lines(t.title + (t.year?.takeIf { t.media == "movie" }?.let { " ($it)" } ?: ""), parts(t.instanceName, if (t.seasons.isNotEmpty()) count(t.seasons.size, "season") else null, if (t.untagged > 0) "${number(t.untagged)} without an audio language" else null), parts(count(t.searches, "search", "searches"), t.lastSearchedAt?.let { "last ${ago(it, now)}" }))
            Bubble(number(t.items), style = Type.small)
        }
    }
    What(picked, cause.orEmpty()) { picked = null }
}

@Composable
private fun Causes(head: StuckOut, chosen: String?, onChoose: (String?) -> Unit) {
    Card(spacing = 0.dp, title = "${count(head.total, "open finding")}, each under the one reason it is still open") {
        val most = head.causes.maxOfOrNull { it.items } ?: 1
        for (one in head.causes) if (chosen == null || chosen == one.cause) Column(Modifier.reach(8.dp).tap(ground = if (chosen == one.cause) look.accentSoft else null) { onChoose(if (chosen == one.cause) null else one.cause) }.padding(8.dp), Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Lines(causeOf(one.cause).label, parts(count(one.titles, "title"), if (one.searches > 0) "${count(one.searches, "search", "searches")} spent" else null, if (one.blocked) "blocked" else null))
                Bubble(number(one.items), style = Type.small)
            }
            Bar(one.items.toFloat() / most)
        }
    }
    if (chosen == null) Muted("Pick a reason to see its movies and series, and what helps.", Modifier.padding(horizontal = 6.dp))
    else { Muted(causeOf(chosen).text, Modifier.padding(horizontal = 6.dp)); TextButton("All reasons") { onChoose(null) } }
}

/** What helps one title. */
@Composable
private fun What(picked: StuckTitle?, cause: String, onClose: () -> Unit) {
    val shell = shell
    var talking by remember { mutableStateOf<StuckTitle?>(null) }
    var ignoring by remember { mutableStateOf<StuckTitle?>(null) }
    // the sheet shows what it was opened with while it goes
    val t = remember { mutableStateOf(picked) }.apply { if (picked != null) value = picked }.value
    val series = t?.seriesArrId?.takeIf { t.media == "series" }
    val help = if (t != null && t.untagged > 0 && cause in listOf("looping", "given_up")) Help.LANGUAGE else causeOf(cause).help
    DeedSheet(picked?.title, onClose, if (t == null) emptyList() else buildList {
        fun deed(what: Help) = when (what) {
            Help.RETRY -> Deed(Icons.Refresh, "Try again", "Forgets the earlier searches") { shell.act("reset", t.itemIds) }
            Help.LANGUAGE -> Deed(Icons.Languages, "Set the audio language", "For audio that names none") { talking = t }
            Help.IGNORE -> Deed(Icons.Hidden, "Ignore", null) { ignoring = t }
            Help.HUNT -> Deed(Icons.Hunt, "Hunt now", null) { if (series != null) shell.huntSeries(t.instanceId, series, null) else shell.act("hunt", t.itemIds) }
            Help.DUBS -> Deed(Icons.Library, "Open in the library", "Its page shows which seasons have a dub") { shell.place = 0; shell.shelf = ShelfView(q = t.title); shell.go(Page.Library) }
            Help.PREFLIGHT -> Deed(Icons.Shield, "See the fix", "The checks of ${t.instanceName}") { shell.go(Page.InstanceChecks(t.instanceId)) }
            Help.SETTINGS -> Deed(Icons.Sliders, "Hunt settings", t.instanceName) { shell.go(Page.InstanceSettings(t.instanceId)) }
        }
        if (help != null) add(deed(help))
        add(Deed(Icons.List, if (series != null) "Its findings" else "Open the finding") {
            if (series != null) { shell.findings = FindingsView(instance = t.instanceId, series = series); shell.go(Page.Findings) } else t.itemIds.firstOrNull()?.let { shell.go(Page.OneItem(it)) }
        })
        for (other in listOf(Help.HUNT, Help.IGNORE)) if (other != help) add(deed(other))
    })
    talking.let { AudioLanguageSheet(it != null, t?.itemIds?.firstOrNull() ?: 0, t?.title.orEmpty(), t?.seasons?.singleOrNull()?.toInt()?.takeIf { series != null }) { talking = null } }
    IgnoreSheet(ignoring?.title, { ignoring = null }, series != null) { reason, until ->
        if (t != null) if (series != null) shell.ignoreSeries(t.instanceId, series, t.title, reason, until) else shell.act("ignore", t.itemIds, reason, until)
    }
}
