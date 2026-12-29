package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable

// The titles of the library in other languages, so that releases with those names are found and recognised.

private val sources = mapOf("imdb" to "IMDb dataset", "wikidata" to "Wikidata")
private val sourceErrors = mapOf("unreachable" to "It could not be reached.", "too_large" to "The download was larger than expected, so it was not used.", "unreadable" to "The download could not be read.", "timeout" to "The download took too long.", "internal" to "Something went wrong here.", "http_429" to "It asked for fewer requests.")
private val matches = mapOf("none" to "No title of the library begins like this release. It would be left alone.", "own" to "It has the title Radarr or Sonarr expects. There is nothing to change.", "rename" to "It would be renamed.", "skipped" to "It fits, but is left alone.")
private val reasons = mapOf(
    "ambiguous" to "two titles of the library have this name, and the year does not decide", "other_item" to "it belongs to another title than the one searched", "year_mismatch" to "its year is not that of the title", "year_missing" to "it lacks the year that tells the title from another of that name",
    "season_title" to "the name is that of a later season, and the release does not say which",
)
private val aliasSources = mapOf("arr" to "From Radarr or Sonarr", "imdb" to "IMDb", "wikidata" to "Wikidata", "manual" to "Yours")
private val yieldSources = mapOf("library" to "The title in Radarr or Sonarr", "arr" to "Their other titles", "imdb" to "IMDb dataset", "wikidata" to "Wikidata", "manual" to "Your own titles")

@Serializable private data class NamesView(val instance: Long? = null, val status: String = "", val q: String = "")

@Composable
fun NamesPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    var part by rememberDraft { 0 }
    TopBar("Language titles", { shell.back() })
    Tabs(listOf("Titles", "Sources", "What they bring", "Renamed"), part) { part = it }
    when (part) {
        0 -> TitleList()
        3 -> Renames()
        else -> Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(Sizes.edge), Arrangement.spacedBy(12.dp)) { if (part == 1) { Sources(); TryName() } else { Activity(); Yield() } }
    }
}

@Composable
private fun ColumnScope.TitleList() {
    var view by rememberDraft { NamesView() }
    var q by remember { mutableStateOf(view.q) }
    LaunchedEffect(view.q) { if (q != view.q) { delay(300); q = view.q } }
    val asked = view.copy(q = q.trim())
    var one by remember { mutableStateOf<TitleItem?>(null) }
    val names = rememberInstances().associate { it.id to it.name }
    Spacer(Modifier.height(10.dp))
    SearchBar(view.q, "Search titles") { view = view.copy(q = it.take(100)) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        InstanceChip(view.instance) { view = view.copy(instance = it) }
        for ((key, name) in listOf("resolved" to "With a language title", "gap" to "Without one", "ambiguous" to "Sharing a title")) Chip(name, view.status == key) { view = view.copy(status = if (view.status == key) "" else key) }
    }
    val list = rememberPaged<TitleItem>("names $asked", Topic.LIBRARY, id = { it.id }) { after ->
        val from = after?.toLong() ?: 0
        val page: TitleList = get("titles", "instance_id" to asked.instance, "q" to asked.q, "status" to asked.status, "offset" to from, "limit" to 100)
        Chunk(page.items, (from + page.items.size).takeIf { page.items.isNotEmpty() && it < page.total }?.toString(), page.total.toInt())
    }
    LongList(list, { it.id }, { if (asked == NamesView()) Empty(Icons.Languages, "No titles yet", "They show up here once an instance has synced its library.") else Empty(Icons.Search, "Nothing fits", "No title fits these filters.") }, Modifier.weight(1f), head = {
        if (view.status == "ambiguous") item("why") { Muted("These share a title with another of the same instance. A release of that name stays as it is, unless its year or the search decides. Block the title on the one it does not belong to.", Modifier.padding(horizontal = Sizes.pad).padding(bottom = 8.dp)) }
    }) { t, first, last ->
        CardRow(first, last, onClick = { one = t }) { Lines(t.title + (t.year?.let { " ($it)" } ?: ""), parts(names[t.instanceId], if (t.status == "resolved") count(t.aliasCount, "language title") else "no language title"), t.bestTitle) }
    }
    BottomSheet(one, { it.title }, { one = null }) { AliasSheet(it.id) }
}

@Composable
private fun AliasSheet(id: Long) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val loaded = rememberLoaded<TitleDetail>("names of $id") { get("titles/$id") }
    var text by remember { mutableStateOf("") }
    Muted("Releases with any of these names belong to this title. Block one that is wrong, and the next update does not bring it back.")
    Await(loaded) { d ->
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (d.aliases.isEmpty()) Muted("There are no language titles yet.")
            for (a in d.aliases) {
                val (what, say) = if (a.blocked) "Unblock" to "It is used again." else if (a.source == "manual") "Delete" to "It is not used any more." else "Block" to "No release is matched by it for this title, whichever source has it."
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                    Lines(a.title, parts(aliasSources.of(a.source), if (a.role == "original") "original title" else null, a.region, if (a.blocked) "blocked" else null))
                    TextButton(what, ends = true) { shell.question = Question("$what “${a.title}”?", say, what, danger = !a.blocked) { shell.run { loaded.value = shell.api.make("DELETE", "titles/$id/aliases/${a.id}"); shell.app.live.bump(Topic.LIBRARY) } } }
                }
            }
        }
    }
    Field(text, { text = it.take(200) }, "Another title", hint = "As a release would have it, such as the English one.", last = true)
    Button("Add it", Modifier.fillMaxWidth(), Icons.Plus, primary = true, enabled = text.isNotBlank() && !shell.busy) { shell.run { loaded.value = shell.api.send<AliasIn, TitleDetail>("POST", "titles/$id/aliases", AliasIn(text.trim())); text = ""; shell.app.live.bump(Topic.LIBRARY) } }
}

@Composable
private fun Sources() {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<SourcesOut>("name sources") { get("titles/sources") }
    LaunchedEffect(loaded.value) { if (loaded.value?.sources?.any { it.running } == true) { delay(3000); loaded.again() } }
    Card(title = "Where the titles come from") {
        Await(loaded) { d ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Fact("Titles in the library", number(d.items)); Fact("With a language title", number(d.resolved)); Fact("Used to recognise releases", number(d.indexed))
                for (s in d.sources) Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Lines(sources.of(s.source), parts(if (s.running) "being read" else if (s.status == "never") "not read yet" else s.lastOkAt?.let { "read ${ago(it, now)}" }, if (s.rowsKept > 0) count(s.rowsKept, "title") else null), s.lastError?.let { (sourceErrors[it] ?: "It answered with ${it.replace('_', ' ')}.") + " The titles from before are kept." })
                    if (!s.running) TextButton("Update", ends = true) { shell.run { shell.api.tell("titles/refresh", RefreshIn(s.source)); loaded.again() } }
                }
            }
        }
    }
}

@Composable
private fun TryName() {
    val shell = shell
    val instances = rememberInstances()
    var instance by remember { mutableStateOf<Long?>(null) }
    val where = instance ?: instances.firstOrNull()?.id
    var text by rememberDraft { "" }
    var said by remember(text, where) { mutableStateOf<MatchOut?>(null) }
    if (instances.isNotEmpty()) Card(title = "Try a release name") {
        if (instances.size > 1) Pick("Instance", instances.map { it.id to it.name }, where) { instance = it }
        Field(text, { text = it.take(512) }, "Name of the release", placeholder = "The.Godfather.1972.1080p.BluRay.x264-GROUP", last = true)
        Button("Try it", Modifier.fillMaxWidth(), Icons.Play, enabled = text.isNotBlank() && where != null && !shell.busy) { shell.run { said = shell.api.send<MatchIn, MatchOut>("POST", "titles/match", MatchIn(where ?: 0, releaseTitle = text.trim())) } }
        said?.let { r ->
            Notice(listOfNotNull(r.itemTitle?.let { "Title in the library: $it." }, r.renamed?.let { "It becomes $it" + when (r.rewrite) { "on" -> "."; "log" -> ", but this instance only records." else -> ", but this instance leaves names alone." } }, r.reason?.let { "Because ${reasons.of(it)}." }).joinToString(" "), Icons.Info, title = matches.of(r.result))
        }
    }
}

@Composable
private fun Activity() {
    var days by rememberDraft { 30 }
    val names = rememberInstances().associate { it.id to it.name }
    val shell = shell
    Card(title = "What language titles did") {
        Segments(listOf("7 days", "30 days", "90 days"), listOf(7, 30, 90).indexOf(days)) { days = listOf(7, 30, 90)[it] }
        Await(rememberLoaded<List<StatDay>>("name stats $days") { get("titles/stats", "days" to days) }) { all ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (all.isEmpty()) Muted("Nothing in this time.")
                for ((id, d) in all.groupBy { it.instanceId }) NavRow(names[id] ?: "Instance $id", parts("${count(d.sumOf { it.expanded }, "search", "searches")} widened by ${number(d.sumOf { it.extraQueries })} more", "${number(d.sumOf { it.renamed })} renamed", d.sumOf { it.wouldRename }.takeIf { it > 0 }?.let { "${number(it)} would be" }, d.sumOf { it.ambiguous }.takeIf { it > 0 }?.let { "${number(it)} left, as the title is shared" }), Icons.Server) { shell.go(Page.OneInstance(id)) }
            }
        }
    }
}

@Composable
private fun Yield() {
    val shell = shell
    var days by rememberDraft { 30 }
    val loaded = rememberLoaded<TitleYield>("name yield $days") { get("titles/yield", "days" to days) }
    Card(title = "What the added searches bring") {
        Muted("Each added search costs the indexer one request. This is what they found that the search of Radarr or Sonarr did not.")
        Segments(listOf("7 days", "30 days", "90 days"), listOf(7, 30, 90).indexOf(days)) { days = listOf(7, 30, 90)[it] }
        Await(loaded) { y ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (y.rows.isEmpty()) Muted("There were no added searches in this time.")
                for (r in y.rows) Row(verticalAlignment = Alignment.CenterVertically) { Lines("${r.indexer} for ${r.instance}", yieldSources.of(r.source), "${count(r.queries, "search", "searches")}, ${count(r.fresh, "new release")}, ${number(r.sent)} sent on, ${number(r.grabs)} taken"); if (r.stopped) MoodTag("Stopped", Mood.WARN) }
            }
        }
    }
    val was = loaded.value?.settings ?: return
    var set by remember(was) { mutableStateOf(was) }
    Guard(set != was)
    Card(title = "Switches") {
        for ((key, name) in yieldSources) Toggle("Search by: ${name.replaceFirstChar(Char::lowercase)}", key !in set.offSources) { set = set.copy(offSources = if (it) set.offSources - key else set.offSources + key) }
        Toggle("Stop what never pays off", set.trim, hint = "One kind of title at one indexer, after the searches below brought fewer releases than below. It is tried again later.") { set = set.copy(trim = it) }
        var bad by remember { mutableStateOf(setOf<String>()) }
        fun put(key: String, n: Long?, then: (Long) -> Unit) { if (n == null) bad = bad + key else { bad = bad - key; then(n) } }
        NumberField(set.minQueries, "Searches before it stops", least = 20, most = 100_000) { n -> put("q", n) { set = set.copy(minQueries = it) } }
        NumberField(set.minGrabs, "Releases taken to go on", least = 1, most = 1000) { n -> put("g", n) { set = set.copy(minGrabs = it) } }
        NumberField(set.windowDays, "In so many days", least = 7, most = 90, last = true) { n -> put("w", n) { set = set.copy(windowDays = it) } }
        if (set != was) Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = bad.isEmpty() && !shell.busy) { shell.run { shell.api.change("PUT", "titles/yield/settings", set); loaded.again(); shell.say("Saved.") } }
    }
}

@Composable
private fun ColumnScope.Renames() {
    val now = now
    val names = rememberInstances().associate { it.id to it.name }
    Await(rememberLoaded<List<RenameOut>>("renames") { get("titles/renames") }, Modifier.weight(1f)) { all ->
        if (all.isEmpty()) return@Await Empty(Icons.Languages, "No renames yet", "Releases that were recognised by a language title show up here.")
        PlainList(all) { r, first, last ->
            CardRow(first, last) {
                Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) { Text(r.renamed); Muted(r.original); Muted(parts(names[r.instanceId], ago(r.at, now))) }
                MoodTag(if (r.applied) "Renamed" else "Only recorded", if (r.applied) Mood.GOOD else Mood.QUIET)
            }
        }
    }
}
