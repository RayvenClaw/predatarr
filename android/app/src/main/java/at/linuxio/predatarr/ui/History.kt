package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.serialization.Serializable

// How findings, hunts and downloads went over time.

@Serializable private data class HistoryView(val days: Int = 30, val hours: Int? = null, val instance: Long? = null, val table: Boolean = false)

private val spans = listOf(HistoryView(hours = 24) to "24 hours", HistoryView(hours = 72) to "3 days, hourly", HistoryView(hours = 168) to "7 days, hourly", HistoryView(7) to "7 days", HistoryView(30) to "30 days", HistoryView(90) to "90 days", HistoryView(365) to "1 year")

@Composable
fun HistoryPage() {
    val shell = shell
    var view by rememberDraft { HistoryView() }
    val asked = view.copy(table = false)
    val loaded = rememberLoaded<HistoryOut>("history $asked", Topic.HUNTS) { get("stats/history", "days" to asked.days.takeIf { asked.hours == null }, "hours" to asked.hours, "instance" to asked.instance) }
    val instances = rememberInstances()
    SubPage("History", { IconButton(if (view.table) Icons.Chart else Icons.List, if (view.table) "Show charts" else "Show the numbers") { view = view.copy(table = !view.table) } }) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Pick("Time", spans.map { (it.first.days to it.first.hours) to it.second }, view.days.takeIf { view.hours == null }.let { (it ?: 30) to view.hours }, Modifier.weight(1f)) { view = view.copy(days = it.first, hours = it.second) }
                if (instances.size > 1) InstancePick(view.instance, Modifier.weight(1f)) { view = view.copy(instance = it) }
            }
            Await(loaded) { h -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) { if (view.table) Numbers(h.days) else Charts(h, instances.filter { view.instance == null || it.id == view.instance }.let { all -> all.isNotEmpty() && all.all { it.settings.queueMode == "off" } }) } }
            if (view.hours == null) Compliance(view.days, view.instance)
            Forecast(view.instance)
            // whole days that the hours reach into
            Outcomes(view.hours?.let { it / 24 + 1 } ?: view.days, view.instance)
            Muted("Days and hours are those of UTC.", Modifier.padding(horizontal = 6.dp))
        }
    }
}

/** A number with what it is above and what it says below. */
@Composable
fun Tile(name: String, value: String, note: String? = null, mood: Mood = Mood.QUIET) = Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(2.dp)) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(name, Modifier.weight(1f), look.muted, style = Type.muted)
        Text(value, color = when (mood) { Mood.BAD -> look.danger; Mood.WARN -> look.warn; else -> look.text }, style = Type.title)
    }
    if (note != null) Muted(note)
}

@Composable
private fun Charts(h: HistoryOut, queueOff: Boolean) {
    val shell = shell
    val days = h.days
    val unit = if (h.granularity == "hour") "hour" else "day"
    val dates = days.map { it.date }
    val counted = days.filter { it.findings != null }
    fun open(d: HistoryDay) = d.findings?.let { it.violation + it.missing } ?: 0
    val checked = days.sumOf { it.checked }
    val fixed = days.sumOf { it.fixed }
    val failed = days.sumOf { it.failedHunts }
    Card {
        val last = counted.lastOrNull()
        val change = if (counted.size < 2) null else open(counted.last()) - open(counted.first())
        Tile("Needs fixing", last?.let { number(open(it)) } ?: "none", if (change == null) "Recorded from the first sync on." else "${if (change == 0L) "Unchanged" else if (change > 0) "Up ${number(change)}" else "Down ${number(-change)}"} since ${dayName(counted.first().date)}.")
        Tile("Searches", number(days.sumOf { it.searches }), if (failed > 0) "${count(failed, "hunt")} failed." else "No failed hunts.")
        Tile("Fixed after a hunt", if (checked > 0) share(fixed.toDouble() / checked) else "none", "${number(fixed)} of ${number(checked)} items checked.")
        Tile("Download queue", number(days.sumOf { it.imports + it.removals }), "${count(days.sumOf { it.imports }, "import")}, ${count(days.sumOf { it.removals }, "removal")}.")
    }
    Card {
        if (counted.isEmpty()) Muted("Findings are counted from the first sync on.")
        else TimeChart("Findings at the end of each $unit", dates, listOf(
            Series("Below target", inks[0], days.map { it.findings?.violation?.toDouble() }), Series("No file", inks[1], days.map { it.findings?.missing?.toDouble() }, true), Series("Can't tell", inks[2], days.map { it.findings?.unknown?.toDouble() }, true),
        ), Drawn.LINES)
    }
    Card { TimeChart("Searches for each $unit", dates, listOf(Series("Searches", inks[0], days.map { it.searches.toDouble() }))) }
    Card { TimeChart("What the hunts checked, and fixed", dates, listOf(Series("Checked", inks[5], days.map { it.checked.toDouble() }), Series("Fixed", inks[0], days.map { it.fixed.toDouble() })), Drawn.LINES) }
    Card {
        TimeChart("Download queue", dates, listOf(Series("Imports", inks[0], days.map { it.imports.toDouble() }), Series("Removals", inks[1], days.map { it.removals.toDouble() })))
        if (queueOff && days.sumOf { it.imports + it.removals } == 0L) TextButton("The download manager is off. Turn it on for an instance") { shell.go(Page.Instances) }
    }
}

/** The same as in the charts, to be read. */
@Composable
private fun Numbers(days: List<HistoryDay>) {
    var most by remember { mutableIntStateOf(14) }
    for (d in days.asReversed().take(most)) Card(spacing = 2.dp, title = dayName(d.date, true)) {
        d.findings?.let { f -> Fact("Findings", "${number(f.violation)} below target, ${number(f.missing)} without a file, ${number(f.unknown)} can't tell, ${number(f.ok)} meet it") }
        Fact("Hunts", "${number(d.hunts)}${if (d.failedHunts > 0) ", ${number(d.failedHunts)} failed" else ""}, ${count(d.searches, "search", "searches")}")
        Fact("Items", "${number(d.checked)} checked, ${number(d.fixed)} fixed")
        Fact("Downloads", "${count(d.imports, "import")}, ${count(d.removals, "removal")}")
    }
    if (days.size > most) TextButton("Show more") { most += 30 }
}

/** ok of all that have a verdict and a file or need one, in percent. */
private fun CompliancePoint?.share(): Double? = this?.let { p -> (p.ok + p.violation + p.missing).takeIf { it > 0 }?.let { 100.0 * p.ok / it } }
private fun points(v: Double?) = v?.let { "${plain(Math.round(it * 10) / 10.0)}%" } ?: "none"

/** From where to where the axis goes, so that a small movement is still seen. */
internal fun reach(values: List<Double?>): ClosedFloatingPointRange<Double> {
    val low = values.filterNotNull().minOrNull() ?: 0.0
    val step = listOf(1, 2, 5, 10, 25).first { it == 25 || low >= 100 - 4 * it + it * 0.25 }
    return (100.0 - 4 * step)..100.0
}

@Composable
private fun Compliance(days: Int, instance: Long?) {
    val out = rememberLoaded<ComplianceOut>("compliance $days $instance", Topic.HUNTS) { get("stats/compliance", "days" to days, "instance" to instance) }.value ?: return
    var picked by remember { mutableStateOf<String?>(null) }
    val all = out.instances.map { "Instance" to it } + out.targets.map { "Target" to it }
    val pick = all.firstOrNull { "${it.first} ${it.second.id}" == picked }?.second
    val total = out.total.points.map { it.share() }
    val other = pick?.points?.map { it.share() }
    Card(title = "Files that meet their target") {
        if (total.all { it == null }) return@Card Muted("Predatarr records them after its first sync of an instance.")
        TimeChart("Share of the files", out.days, listOfNotNull(Series("All files", inks[0], total), pick?.let { Series(it.name, inks[1], other.orEmpty(), true) }), Drawn.LINES, reach(total + other.orEmpty()), out.marks.associate { it.date to it.label }, ::points)
        for ((group, line) in all) {
            val known = line.points.mapNotNull { it.share() }
            val change = known.takeIf { it.isNotEmpty() }?.let { Math.round((it.last() - it.first()) * 10) / 10.0 }
            val key = "$group ${line.id}"
            NavRow(line.name, parts(group, change?.let { "${if (it > 0) "+" else ""}${plain(it)} points" }), arrow = false, trailing = { Text(points(known.lastOrNull()), color = if (key == picked) look.accentText else look.text, style = Type.row) }) { picked = if (key == picked) null else key }
        }
        for (mark in out.marks.takeLast(8)) Muted("${dayName(mark.date)}: ${mark.label}")
        Muted("Of the files with a verdict. A dashed line marks where a target or a version changed.")
    }
}

private val limits = mapOf(
    "daily_search_cap" to "Daily search limit", "hourly_search_cap" to "Hourly search limit", "batch" to "Batch sizes", "daily_upgrade_cap" to "Daily upgrade limit", "indexers" to "Indexer limits", "pace" to "Recent pace", "cooldown" to "Cooldown",
    "none" to "Nothing", "cycle_interval" to "Time between cycles", "item_cooldown" to "Cooldown",
)

/** No more exact than an estimate deserves. */
private fun roughly(days: Double) = when { days < 1 -> "Under a day"; days < 60 -> count(Math.round(days), "day"); days < 730 -> "${Math.round(days / 30.4)} months"; else -> "${Math.round(days / 365)} years" }

@Composable
private fun Forecast(instance: Long?) {
    val out = rememberLoaded<ForecastOut>("forecast $instance", Topic.HUNTS) { get("stats/forecast", "instance" to instance) }.value ?: return
    for (f in out.instances) Card(title = "Forecast for ${f.name}") { Ahead(f) }
    val shell = shell
    if (out.targets.isNotEmpty()) Card(title = "Who spent the searches") {
        Shares(out.targets.map { Triple(it.name ?: "Deleted target", it.searches, "${number(Math.round(it.searches))}, ${share(it.share)}") }) { at -> out.targets[at].targetId?.let { shell.go(Page.OneTarget(it)) } }
        for (t in out.targets) Fact(t.name ?: "Deleted target", "${number(t.fixed)} fixed, ${if (t.fixed == 0L) "" else "${plain(Math.round(t.searches / t.fixed * 10) / 10.0)} searches for each, "}${number(t.open)} open")
        Muted("In the last ${count(out.windowDays, "day")}. The searches of a hunt are split evenly over its items.")
    }
}

@Composable
private fun Ahead(f: InstanceForecast) {
    val shell = shell
    val e = f.estimate
    val held = with(f.held) {
        listOf(blocked to "blocked", ignored to "ignored", givenUp to "given up", looping to "in an upgrade loop", inProgress to "being searched or downloaded", noRelease to "with no usable release", notHunted to "of a kind this instance does not hunt", batchOff to "with a batch size of 0")
    }.filter { it.first > 0 }.joinToString(", ") { "${number(it.first)} ${it.second}" }
    if (e.trend == "clear" || e.trend == "off") Muted(if (e.trend == "clear") "Nothing waits for a search." else "Hunting is off, so ${count(f.waiting, "finding")} ${if (f.waiting == 1L) "waits" else "wait"} without an end in sight.")
    else {
        val fixes = Math.round((e.fixesPerDay ?: 0.0) + f.otherFixesPerDay)
        val fresh = Math.round(f.newPerDay)
        when (e.trend) {
            "growing" -> Tile("The whole backlog", "Not shrinking", "About ${number(fresh)} new findings on a usual day, ${number(fixes)} fixed.", Mood.WARN)
            "unknown" -> Tile("The whole backlog", "Can't tell", "Too few fixes in these days.")
            else -> Tile("The whole backlog", e.clearDays?.let(::roughly) ?: "Can't tell", "About ${number(fixes)} fixed a day, ${number(fresh)} new.")
        }
        Tile("One round", e.roundDays?.let(::roughly) ?: "Can't tell", "Every waiting finding searched once, ${number(Math.round(e.itemsPerDay))} a day.")
        Tile("Waiting", number(f.waiting), "${number(f.cooling)} in cooldown, ${number(f.neverSearched)} never searched.")
        Fact("Held by", limits.of(e.limitedBy))
        Muted(when (e.limitedBy) {
            "cooldown" -> "A round ends before items may be searched again, after ${duration(f.cooldownSecs)}. Higher search limits add little."
            "pace" -> "The busiest recent day had ${count(f.peakPerDay, "search", "searches")}, well under the limits. Something else held them: the queue of Sonarr or Radarr, slow searches, or the cooldown."
            "indexers" -> "Each search costs at least one query on the linked indexers."
            "daily_upgrade_cap" -> "It counts real upgrades, so what it allows depends on how many searches grab."
            else -> "${count(Math.round(e.searchesPerDay), "search", "searches")} a day allowed, ${number(Math.round(f.recentPerDay))} a day lately."
        })
        f.check?.let { c ->
            val expected = c.predictedPerDay
            if (expected != null && c.verdict in listOf("disagrees", "slower")) Notice(
                "The estimate expects the backlog ${if (expected >= 0) "grows" else "shrinks"} by about ${number(Math.round(Math.abs(expected)))} a day, but over the last ${count(c.days, "day")} it ${if (c.measuredPerDay >= 0) "grew" else "shrank"} by about ${number(Math.round(Math.abs(c.measuredPerDay)))} a day, from ${number(c.fromOpen)} to ${number(c.toOpen)}.",
                title = if (c.verdict == "disagrees") "The counts say otherwise" else "Slower than estimated",
            )
        }
        if (e.roundDays != null && e.roundDays * 86_400 > f.cooldownSecs) Muted("The first items come back after ${duration(f.cooldownSecs)}, before the round ends, so the last findings may wait longer than this.")
        var open by remember { mutableStateOf(false) }
        if (f.scenarios.isNotEmpty()) TextButton(if (open) "Hide what a change would do" else "What a change would do") { open = !open }
        if (open) {
            fun value(setting: String, n: Long) = if (setting == "cycle_interval" || setting == "item_cooldown") duration(n) else number(n)
            fun change(to: Double?, now: Double?) = if (to?.let(::roughly) == now?.let(::roughly)) "no change" else to?.let(::roughly)?.replaceFirstChar(Char::lowercase) ?: "can't tell"
            for (s in f.scenarios) Fact("${if (s.setting == "batch") "Batch sizes together" else limits.of(s.setting)}: ${value(s.setting, s.from)} to ${value(s.setting, s.to)}", "One round: ${change(s.estimate.roundDays, e.roundDays)}. All of it: ${change(s.estimate.clearDays, e.clearDays)}. Then held by: ${limits.of(s.estimate.limitedBy).lowercase()}")
            TextButton("Change them") { shell.go(Page.InstanceSettings(f.instanceId)) }
        }
    }
    if (held.isNotEmpty()) Muted("Not counted, because the hunt would not search them: $held.")
}

@Composable
private fun Outcomes(days: Int, instance: Long?) {
    val shell = shell
    val o = rememberLoaded<OutcomesOut>("outcomes $days $instance", Topic.HUNTS) { get("stats/outcomes", "days" to days, "instance" to instance) }.value ?: return
    val s = o.summary
    Card(title = "What the hunts achieved") {
        val by = listOf(s.fixedByHunt to "by hunts", s.fixedByQueue to "by the download queue", s.fixedBySubtitle to "by subtitle downloads", s.fixedElsewhere to "elsewhere").filter { it.first > 0 }.joinToString(", ") { "${number(it.first)} ${it.second}" }
        Tile("Findings fixed", number(s.fixed), by.ifEmpty { "${number(s.opened)} new findings" } + ".")
        Tile("Middle time to a fix", o.timeToFix.medianSecs?.let(::duration) ?: "none", o.timeToFix.p90Secs?.let { "9 in 10 took ${duration(it)} or less." } ?: "No fixes in this time.")
        Tile("Searches for each fix", s.searchesPerHuntFix?.let { plain(Math.round(it * 10) / 10.0) } ?: "none", "${count(s.searches, "search", "searches")}, ${number(s.fixedByHunt)} fixed by a hunt.")
        Tile("Still open", number(s.openNow))
        for (k in o.timeToFix.byKind) Fact(KIND.of(k.kind), "${count(k.count, "fix", "fixes")}, usually after ${duration(k.medianSecs)}")
    }
    if (o.targets.isNotEmpty()) Card(spacing = 0.dp, title = "By target") {
        for (t in o.targets) NavRow(t.name ?: "Deleted target", "${number(t.open)} open, ${number(t.fixed)} fixed, ${count(t.searches, "search", "searches")}, ${number(t.unresolvedSearches)} of them without a fix so far" + (if (t.exhausted > 0) ", ${number(t.exhausted)} given up" else "") + if (t.looping > 0) ", ${count(t.looping, "loop")}" else "", arrow = t.targetId != null) { t.targetId?.let { shell.go(Page.OneTarget(it)) } }
    }
    if (o.indexers.isNotEmpty()) Card(spacing = 2.dp, title = "By indexer") {
        for (i in o.indexers) Fact(
            Regex("^(Usenet|Torrent) indexers \\(predatarr\\)$").matchEntire(i.indexer)?.let { "Not known (${it.groupValues[1].lowercase()}, before it was recorded)" } ?: i.indexer,
            listOfNotNull(count(i.grabs, "grab"), "${number(i.fixed)} fixed${i.fixRate?.let { " (${share(it)})" } ?: ""}", if (i.noFix > 0) "${number(i.noFix)} still below target" else null, if (i.unverified > 0) "${number(i.unverified)} not judged yet" else null, if (i.failed > 0) "${number(i.failed)} failed" else null, if (i.stalled > 0) "${number(i.stalled)} stalled" else null, if (i.pending > 0) "${number(i.pending)} pending" else null).joinToString(", "),
        )
    }
}

// ---- what release names claimed ----

private val claimVerdicts = mapOf("lower" to ("File lower" to Mood.BAD), "higher" to ("File higher" to Mood.GOOD), "differs" to ("Differs" to Mood.WARN), "agrees" to ("Agrees" to Mood.GOOD))

@Serializable private data class ClaimsView(val instance: Long? = null, val days: Int = 90, val verdict: String? = null, val q: String = "", val by: Int = 0)

@Composable
fun ClaimsPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var view by rememberDraft { ClaimsView() }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { kotlinx.coroutines.delay(300); q = view.q } }
    val asked = view.copy(q = q.trim(), by = 0)
    val sum = rememberLoaded<ClaimSummaryOut>("claims ${asked.instance} ${asked.days}", Topic.QUEUE) { get("queue/quality-claims/summary", "days" to asked.days, "instance" to asked.instance) }.value
    var opened by remember { mutableStateOf<ClaimOut?>(null) }
    TopBar("Quality claims", { shell.back() })
    SearchBar(view.q, "Search releases") { view = view.copy(q = it.take(200)) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        InstanceChip(view.instance) { view = view.copy(instance = it) }
        for ((days, word) in listOf(7 to "7 days", 30 to "30 days", 90 to "90 days", 365 to "1 year")) Chip(word, view.days == days) { view = view.copy(days = days) }
        for ((code, it) in claimVerdicts) Chip(it.first, view.verdict == code) { view = view.copy(verdict = if (view.verdict == code) null else code) }
    }
    val list = rememberPaged<ClaimOut>("claim list $asked", Topic.QUEUE, id = { it.id }) { after ->
        val page = get<List<ClaimOut>>("queue/quality-claims", "days" to asked.days, "instance" to asked.instance, "verdict" to asked.verdict, "q" to asked.q, "before" to after, "limit" to 50)
        Chunk(page, page.lastOrNull()?.takeIf { page.size == 50 }?.id?.toString())
    }
    LongList(
        list, { it.id }, { Empty(Icons.Shield, "No claims here", "What the name of a release said is compared with its file once Sonarr or Radarr holds the download back.") }, Modifier.weight(1f),
        head = {
            if (sum != null) item("sum") {
                Column(Modifier.padding(horizontal = Sizes.edge).padding(bottom = 12.dp), Arrangement.spacedBy(12.dp)) {
                    Card {
                        Tile("Files compared", number(sum.files), "In ${count(sum.total.downloads, "download")} that Sonarr or Radarr held back. This is only evidence: nothing is filtered on it.")
                        Tile("The file was lower", number(sum.total.lower), "Below the resolution its name claimed.", if (sum.total.lower > 0) Mood.WARN else Mood.QUIET)
                        Tile("They agree", number(sum.total.agrees))
                        Tile("Something else", number(sum.total.higher + sum.total.differs), "Higher, or another quality of that resolution.")
                    }
                    val groups = listOf("Words in the name" to sum.markers, "Claimed, and what it was" to sum.pairs, "Release groups" to sum.groups, "Indexers" to sum.indexers, "Predatarr reads it otherwise" to sum.parserDisagrees)
                    Card {
                        Pick("Counted by", groups.mapIndexed { at, it -> at to it.first }, view.by) { view = view.copy(by = it) }
                        val rows = groups[view.by].second
                        if (rows.isEmpty()) Muted("There is nothing to count yet.")
                        for (r in rows.take(12)) Fact(r.key, "${count(r.files, "file")} in ${count(r.downloads, "download")}, ${number(r.lower)} lower, ${number(r.agrees)} agree")
                    }
                }
            }
        },
    ) { c, first, last ->
        CardRow(first, last, onClick = { opened = c }) {
            val (word, mood) = claimVerdicts[c.verdict] ?: (c.verdict to Mood.QUIET)
            Lines(c.releaseTitle, "Name: ${c.claimedQuality}, file: ${c.fileQuality}", parts(c.instanceName, ago(c.lastSeenAt, now)))
            MoodTag(word, mood)
        }
    }
    BottomSheet(opened, { "Quality claim" }, { opened = null }) { c ->
        Column(Modifier.padding(horizontal = Sizes.pad)) {
            Text(c.releaseTitle, style = Type.row)
            Fact("The name says", c.claimedQuality)
            Fact("The file is", c.fileQuality)
            FactIf("Predatarr read", c.parsedQuality)
            FactIf("Why it was held back", c.rejections.joinToString(" "))
            FactIf("Group", c.releaseGroup)
            FactIf("Indexer", c.indexer)
            Fact("File", c.fileName)
            Fact("Seen", "${count(c.seenCount, "time")}, first ${ago(c.firstSeenAt, now)}, last ${ago(c.lastSeenAt, now)}")
        }
    }
}
