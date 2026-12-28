package at.linuxio.predatarr.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import at.linuxio.predatarr.data.whole
import java.io.IOException
import java.time.LocalDate
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject

// The indexers, what each may do, who uses them, and the keys other tools have for them.

private val limitTexts = mapOf(
    "limit_reached" to "Out of searches for today: only cached answers until midnight UTC.", "learned_limit_reached" to "Out of searches for today, by the limit learned from its answers: only cached answers until midnight UTC.",
    "window_limit_reached" to "Out of searches: only cached answers until its limit has room again.",
)
private val windows = mapOf("day" to "today", "rolling" to "in the last 24 hours", "hour" to "this hour")
private val units = listOf("day" to "Each day (UTC)", "rolling" to "Each 24 hours", "hour" to "Each hour")

internal fun state(enabled: Boolean, state: String): Pair<String, Mood> = if (!enabled) "Off" to Mood.QUIET else when (state) {
    "ok" -> "Working" to Mood.GOOD
    "degraded" -> "Backing off" to Mood.WARN
    "disabled" -> "Key refused" to Mood.BAD
    else -> state.replace('_', ' ').upper() to Mood.QUIET
}

/** What the limits have spent, each over what it counts. */
internal fun IndexerOut.used(): String {
    fun of(n: Long, most: Long?) = number(n) + if (most != null && most > 0) " of ${number(most)}" else ""
    val searches = of(if (queriesUnit == "day") queriesToday else queriesUsed, queriesPerDay)
    val downloads = of(if (grabsUnit == "day") grabsToday else grabsUsed, grabsPerDay)
    return if (queriesUnit == grabsUnit) "$searches searches, $downloads downloads ${windows.of(queriesUnit)}" else "$searches searches ${windows.of(queriesUnit)}, $downloads downloads ${windows.of(grabsUnit)}"
}

/** Asks one indexer with what is stored for it. Null is good, else it is why not. */
private suspend fun Api.test(ix: IndexerOut): String? = try {
    val r: IndexerTestResult = send("POST", "indexers/test", IndexerTest(allowHttp = ix.allowHttp, apiPath = ix.apiPath, baseUrl = ix.baseUrl, indexerId = ix.id, timeoutS = ix.timeoutS))
    r.said()
} catch (e: IOException) { e.message ?: "The test could not run." }
private fun IndexerTestResult.said() = if (ok) null else code?.let { INDEXER_ERROR[it] } ?: message ?: "The indexer did not answer."

@Composable
fun IndexersPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    val list = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }
    val week = rememberLoaded<StatsOut>("indexer week") { get("indexers/stats", "days" to 7) }.value?.indexers.orEmpty().associateBy { it.id }
    var chosen by remember { mutableStateOf<Set<Long>>(emptySet()) }
    val tests = remember { mutableStateMapOf<Long, String>() }
    var testing by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }
    var more by remember { mutableStateOf(false) }
    val all = list.value.orEmpty()
    fun test(some: List<IndexerOut>) = shell.run {
        testing = true
        try { for (two in some.chunked(2)) coroutineScope { two.map { ix -> async { tests[ix.id] = "Being tested"; tests[ix.id] = shell.api.test(ix)?.let { "Test failed: $it" } ?: "The test passed." } }.awaitAll() } } finally { testing = false }
        shell.app.live.bump(Topic.SETUP)
    }
    TopBar("Indexers", { shell.back() }) {
        IconButton(Icons.Plus, "Add an indexer") { shell.go(Page.OneIndexer()) }
        IconButton(Icons.Menu, "More") { more = true }
    }
    Await(list, Modifier.weight(1f)) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(vertical = Sizes.edge), Arrangement.spacedBy(0.dp)) {
            if (all.isEmpty()) Empty(Icons.Rss, "No indexers yet", "Add one, link it to an instance, then let Index sync put it there.", "Add an indexer") { shell.go(Page.OneIndexer()) }
            all.forEachIndexed { at, ix ->
                val (text, mood) = state(ix.enabled, ix.state)
                CardRow(at == 0, at == all.lastIndex, chosen = if (chosen.isEmpty()) null else ix.id in chosen, onHold = { chosen = chosen + ix.id }, onClick = { if (chosen.isEmpty()) shell.go(Page.OneIndexer(ix.id)) else chosen = if (ix.id in chosen) chosen - ix.id else chosen + ix.id }) {
                    Column(Modifier.weight(1f)) {
                        Text(ix.name, style = Type.row)
                        Muted(parts(if (ix.protocol == "usenet") "Usenet" else "Torrent", "used by ${count(ix.links.count { it.enabled }, "instance")}", ix.used()))
                        week[ix.id]?.let { w -> if (w.queries + w.cacheHits + w.searchesFailed > 0) Muted("In 7 days: ${number(w.queries)} asked, ${number(w.cacheHits)} from the cache, ${number(w.searchesFailed)} failed") }
                        val trouble = ix.limited?.let { limitTexts[it] } ?: ix.lastError?.let { e -> INDEXER_ERROR.of(e) + (ix.backoffUntil?.takeIf { it > now }?.let { " It is asked again ${ago(it, now, true)}." } ?: "") }
                        if (trouble != null && ix.enabled) Text(trouble, color = look.warn, style = Type.small)
                        ix.accountEndsOn?.let { d -> runCatching { LocalDate.parse(d) }.getOrNull()?.let { if (it < LocalDate.now().plusDays(15)) Text(if (it < LocalDate.now()) "The account ended on $d." else "The account ends on $d.", color = look.warn, style = Type.small) } }
                        tests[ix.id]?.let { Text(it, color = if ("failed" in it) look.danger else look.muted, style = Type.small) }
                    }
                    MoodTag(text, mood)
                }
            }
        }
    }
    if (chosen.isNotEmpty()) {
        BackHandler { chosen = emptySet() }
        val ids = chosen.toList()
        fun bulk(action: String) { chosen = emptySet(); shell.bulk(IndexerBulk(action, ids = ids)) }
        ToolBar(listOf(
            Tool(Icons.Check, "On") { bulk("enable") }, Tool(Icons.Hidden, "Off") { bulk("disable") }, Tool(Icons.Pencil, "Edit") { editing = true }, Tool(Icons.Link, "Link", "Link to every instance") { bulk("link_all") },
            Tool(Icons.Trash, "Delete") { shell.question = Question("Delete ${count(ids.size, "indexer")}?", "Their cached answers and links are removed. The entries in your instances follow with the next sync.", "Delete", danger = true) { bulk("delete") } },
        ))
    }
    BulkSheet(editing, chosen.toList(), { editing = false }) { chosen = emptySet() }
    DeedSheet("Indexers".takeIf { more }, { more = false }, listOfNotNull(
        if (all.isNotEmpty() && !testing) Deed(Icons.Refresh, "Test them all", "Asks each one what it can do") { test(all) } else null,
        Deed(Icons.List, "Request log", "Every request and its answer") { shell.go(Page.Requests()) }, Deed(Icons.Key, "Client keys", "For other tools, such as cross-seed") { shell.go(Page.Clients) },
        Deed(Icons.Refresh, "Index sync", "Put them into Radarr and Sonarr") { shell.go(Page.IndexSync) }, Deed(Icons.Upload, "Take over from Prowlarr", "See which ones can move") { shell.go(Page.IndexerImport) },
    ))
}

private fun Shell.bulk(body: IndexerBulk, edit: JsonObject? = null) = run {
    val sent = if (edit == null) whole.encodeToJsonElement(IndexerBulk.serializer(), body).jsonObject else JsonObject(whole.encodeToJsonElement(IndexerBulk.serializer(), body).jsonObject + ("edit" to edit))
    val done: IndexerBulkResult = api.send("POST", "indexers/bulk", sent)
    app.live.bump(Topic.SETUP)
    say(if (body.action == "link_all") (if (done.linksAdded > 0) "${count(done.linksAdded, "new link")} made. Your instances get them with the next sync." else "They were linked to every instance already.") else "${count(done.changed.size, "indexer")} changed.")
}

@Composable
private fun BulkSheet(open: Boolean, ids: List<Long>, onClose: () -> Unit, onDone: () -> Unit) {
    val shell = shell
    BottomSheet(ids.takeIf { open }, { "Change ${count(it.size, "indexer")}" }, onClose) { some ->
        val set = remember { mutableStateMapOf<String, Long>() }
        var noSearches by remember { mutableStateOf(false) }
        var noGrabs by remember { mutableStateOf(false) }
        fun put(key: String): (Long?) -> Unit = { if (it == null) set.remove(key) else set[key] = it }
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Muted("A field that is empty stays as each one has it. The limits count as each one's own do.")
            NumberField(set["priority"], "Priority, 1 to 50", least = 1, most = 50, empty = "", onChange = put("priority"))
            NumberField(set["timeout_s"], "Seconds to wait for an answer", least = 5, most = 25, empty = "", onChange = put("timeout_s"))
            NumberField(set["min_interval_ms"], "Milliseconds between requests", most = 60_000, empty = "", onChange = put("min_interval_ms"))
            NumberField(set["max_concurrent"], "Requests at once", least = 1, most = 10, empty = "", onChange = put("max_concurrent"))
            if (!noSearches) NumberField(set["queries_per_day"], "Limit of searches", least = 1, most = 1_000_000, empty = "", onChange = put("queries_per_day"))
            Toggle("No limit of searches", noSearches) { noSearches = it }
            if (!noGrabs) NumberField(set["grabs_per_day"], "Limit of downloads", least = 1, most = 1_000_000, empty = "", last = true, onChange = put("grabs_per_day"))
            Toggle("No limit of downloads", noGrabs) { noGrabs = it }
            val edit = JsonObject(set.mapValues { JsonPrimitive(it.value) } + (if (noSearches) mapOf("queries_per_day" to JsonNull) else emptyMap()) + (if (noGrabs) mapOf("grabs_per_day" to JsonNull) else emptyMap()))
            Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = edit.isNotEmpty() && !shell.busy) { onClose(); onDone(); shell.bulk(IndexerBulk("edit", ids = some), edit) }
        }
    }
}

// ---- one indexer ----

/** What is typed for an indexer. [proxy] 0 is none. */
@Serializable
private data class Draft(val set: IndexerIn, val key: String = "", val proxy: Long = 0, val end: String = "")

private fun IndexerOut.draft() = Draft(
    IndexerIn(
        allowHttp = allowHttp, apiPath = apiPath, baseUrl = baseUrl, cacheMaxAgeMinutes = cacheMaxAgeMinutes, enabled = enabled, grabsPerDay = grabsPerDay, grabsUnit = grabsUnit, identifyAsSonarr = identifyAsSonarr, ignoresIds = ignoresIds, maxConcurrent = maxConcurrent,
        minIntervalMs = minIntervalMs, multiLanguages = multiLanguages, name = name, priority = priority, protocol = protocol, queriesPerDay = queriesPerDay, queriesUnit = queriesUnit, rssPrefetchMinutes = rssPrefetchMinutes, timeoutS = timeoutS, useReportedLimits = useReportedLimits,
    ), proxy = proxyId ?: 0, end = accountEndsOn.orEmpty(),
)
private val fresh = Draft(IndexerIn(allowHttp = false, apiPath = "/api", baseUrl = "", enabled = true, grabsUnit = "day", identifyAsSonarr = false, ignoresIds = false, linkAll = false, maxConcurrent = 2, minIntervalMs = 0, multiLanguages = emptyList(), name = "", priority = 25, protocol = "usenet", queriesUnit = "day", timeoutS = 20, useReportedLimits = false))

@Composable
fun IndexerPage(id: Long?, from: String?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    if (id == null) {
        // one that Prowlarr has: its name, kind, address and path
        val start = remember { from?.split('\n')?.takeIf { it.size == 4 }?.let { (name, kind, url, path) -> fresh.copy(set = fresh.set.copy(name = name, protocol = kind, baseUrl = url, apiPath = path)) } ?: fresh }
        IndexerForm(null, start)
    } else {
        val loaded = rememberLoaded<IndexerOut>("indexer $id", Topic.SETUP) { get("indexers/$id") }
        val ix = loaded.value
        if (ix == null) { TopBar("Indexer", { shell.back() }); Await(loaded) { } } else IndexerForm(ix, remember(ix.updatedAt) { ix.draft() })
    }
}

/** What an address must be, for every service one connects to. */
internal fun addressFault(url: String, http: Boolean?): String? = when {
    !Regex("(?i)^https?://[^\\s/?#]+.*").matches(url.trim()) -> "An address that begins with https:// or http://."
    http == false && url.trim().startsWith("http:", true) -> "Allow plain HTTP below for this address."
    else -> null
}

@Composable
private fun ColumnScope.IndexerForm(ix: IndexerOut?, start: Draft) {
    val shell = shell
    val now = now
    val spot = spot
    var draft by rememberDraft(ix?.updatedAt) { start }
    var tried by rememberSaveable { mutableStateOf(false) }
    var linking by remember { mutableStateOf<InstanceName?>(null) }
    var result by remember(draft) { mutableStateOf<IndexerTestResult?>(null) }
    val proxies = rememberLoaded<List<Named>>("proxy names", Topic.SETUP) { get("proxies") }.value.orEmpty()
    val instances = rememberInstances()
    val s = draft.set
    fun set(next: IndexerIn) { draft = draft.copy(set = next) }
    val moved = ix != null && (s.baseUrl.trim().trimEnd('/') != ix.baseUrl.trimEnd('/') || s.apiPath != ix.apiPath || s.protocol != ix.protocol)
    val otherProxy = draft.proxy != (ix?.proxyId ?: 0)
    val reproxied = ix != null && s.allowHttp == true && draft.proxy != 0L && (otherProxy || !ix.allowHttp)
    val badName = "At most 64 characters.".takeIf { s.name.trim().length !in 1..64 }
    val badUrl = addressFault(s.baseUrl, s.allowHttp == true)
    val badPath = "Begins with a slash, with letters, digits and _ . - only.".takeIf { !Regex("/[A-Za-z0-9/_.-]{0,63}").matches(s.apiPath ?: "/api") }
    val badKey = when { draft.key.length > 128 -> "At most 128 characters."; draft.key.isNotBlank() -> null; moved -> "Another address, path or kind needs the key again."; reproxied -> "A proxy can read the key over plain HTTP, so enter it again."; ix == null -> "Enter the key of the indexer."; else -> null }
    val badEnd = "Write it like 2027-01-31.".takeIf { draft.end.isNotBlank() && runCatching { LocalDate.parse(draft.end.trim()) }.isFailure }
    val badMulti = "Add the language that comes with the original.".takeIf { s.multiLanguages.orEmpty() == listOf(ORIGINAL) }
    val missing = "Every field needs a number.".takeIf { listOf(s.priority, s.timeoutS, s.minIntervalMs, s.maxConcurrent).any { it == null } }
    val wrong = badName ?: badUrl ?: badPath ?: badKey ?: badEnd ?: badMulti ?: missing
    fun shown(text: String?) = text.takeIf { tried }

    TopBar(ix?.name ?: "New indexer", { shell.back() }) {
        if (ix != null) IconButton(Icons.Trash, "Delete") {
            shell.question = Question("Delete ${ix.name}?", "Its cached answers and links are removed. The shared entry in an instance goes with the next sync, unless another indexer of this kind stays linked.", "Delete", danger = true) { shell.run { shell.api.delete("indexers/${ix.id}"); shell.app.live.bump(Topic.SETUP); shell.leave(spot) } }
        }
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
        if (ix != null) {
            val (text, mood) = state(ix.enabled, ix.state)
            Card(spacing = 4.dp) {
                Row(verticalAlignment = Alignment.CenterVertically) { Lines(ix.used().upper(), ix.lastOkAt?.let { "Last answered ${ago(it, now)}" } ?: "It has not answered yet"); MoodTag(text, mood) }
                ix.limited?.let { limitTexts[it] }?.let { Notice(it) }
                ix.lastError?.let { Notice(INDEXER_ERROR.of(it) + (ix.backoffUntil?.takeIf { t -> t > now }?.let { t -> " It is asked again ${ago(t, now, true)}." } ?: ""), danger = ix.state != "ok") }
                ix.learnedQueriesPerDay?.let { n -> NavRow("It allows ${count(n, "search", "searches")} a day", "Learned from its answers, below the limit set here. Tap to forget it.", Icons.Speed, arrow = false) { shell.run { shell.api.delete("indexers/${ix.id}/learned-limit"); shell.app.live.bump(Topic.SETUP); shell.say("Forgotten. It is learned again if need be.") } } }
                if (ix.rssPrefetchMinutes != null) Muted(if (ix.rssFeeds > 0) "${count(ix.rssFeeds, "feed")} fetched every ${ix.rssPrefetchMinutes} min" else "No instance asks for its feed yet")
                NavRow("Statistics", "Response times, failures, limits", Icons.Chart) { shell.go(Page.IndexerStats) }
                NavRow("Its requests", "Every one, with the answer", Icons.List) { shell.go(Page.Requests(ix.id)) }
            }
            Card(spacing = 0.dp, title = "Instances that use it") {
                if (instances.isEmpty()) Muted("Add a Radarr or Sonarr first.")
                for (one in instances) {
                    val link = ix.links.firstOrNull { it.instanceId == one.id }
                    NavRow(one.name, if (link == null) "Not linked" else if (!link.enabled) "Linked, switched off" else parts("Linked", if (link.categories.isEmpty()) "every category" else count(link.categories.size, "category", "categories"), link.lastSyncError?.let { "the last sync failed" }), Icons.Server, if (link?.enabled == true) look.accent else look.muted) { linking = InstanceName(one.id, one.name, one.kind) }
                }
            }
        }
        Field(s.name, { set(s.copy(name = it)) }, "Name", error = shown(badName))
        Choice("Kind", listOf("usenet" to "Usenet (Newznab)", "torrent" to "Torrent (Torznab)"), s.protocol) { set(s.copy(protocol = it)) }
        Field(s.baseUrl, { set(s.copy(baseUrl = it)) }, "Address", placeholder = "https://indexer.example.com", error = shown(badUrl), typed = Typed.ADDRESS)
        Field(s.apiPath.orEmpty(), { set(s.copy(apiPath = it)) }, "Path of its API", hint = "Usually /api.", error = shown(badPath), typed = Typed.ADDRESS)
        Field(draft.key, { draft = draft.copy(key = it) }, "Key", hint = if (ix?.apiKeySet == true) "One is stored. Enter another to replace it." else "From the account page of the indexer.", error = shown(badKey), typed = Typed.SECRET)
        Toggle("Use this indexer", s.enabled != false) { set(s.copy(enabled = it)) }
        if (ix == null) Toggle("Link it to every instance", s.linkAll == true, hint = "With the usual settings. Each link can be changed later.") { set(s.copy(linkAll = it)) }
        Toggle("Allow plain HTTP", s.allowHttp == true, hint = "It sends the key unencrypted. Only for a network you trust.") { set(s.copy(allowHttp = it)) }
        Button("Test it", Modifier.fillMaxWidth(), Icons.Play, enabled = !shell.busy) {
            val stop = badUrl ?: badPath ?: badKey ?: missing
            if (stop != null) { tried = true; shell.say(stop) }
            else shell.run {
                val body = whole.encodeToJsonElement(IndexerTest.serializer(), IndexerTest(s.allowHttp, draft.key.trim().takeIf { it.isNotEmpty() }, s.apiPath, s.baseUrl.trim(), s.identifyAsSonarr, ix?.id, timeoutS = s.timeoutS)).jsonObject
                result = shell.api.send("POST", "indexers/test", if (otherProxy) JsonObject(body + ("proxy_id" to draft.proxy.orNull())) else body)
                shell.app.live.bump(Topic.SETUP)
            }
        }
        result?.let { r -> Notice(r.said() ?: "${count(r.caps?.categories?.size ?: 0, "category", "categories")}, searches by ${r.caps?.modes.orEmpty().joinToString(", ") { it.removeSuffix("-search").replace('-', ' ') }}.", if (r.ok) Icons.Check else Icons.Alert, danger = !r.ok, title = if (r.ok) "It works" else "The test failed") }
        Card(title = "Limits") {
            Muted("Most indexers allow so many searches and downloads a day. Predatarr counts them and stops when a limit is spent. Stored answers are still given.")
            NumberField(s.queriesPerDay, "Searches", hint = "Fetching the feed counts too.", least = 1, most = 1_000_000, empty = "No limit") { set(s.copy(queriesPerDay = it)) }
            Pick("Searches count for", units, s.queriesUnit ?: "day") { set(s.copy(queriesUnit = it)) }
            NumberField(s.grabsPerDay, "Downloads", least = 1, most = 1_000_000, empty = "No limit") { set(s.copy(grabsPerDay = it)) }
            Pick("Downloads count for", units, s.grabsUnit ?: "day") { set(s.copy(grabsUnit = it)) }
            val r = ix?.reported
            val said = listOfNotNull(r?.apiMax?.let { "${number(it)} searches a day" }, r?.grabMax?.let { "${number(it)} downloads a day" }, r?.rateLimit?.let { "${number(it)} requests at a time" })
            Toggle("Keep to the limits it reports, too", s.useReportedLimits == true, hint = if (said.isEmpty()) "It has not reported any." else "It reports ${said.joinToString(", ")}. The stricter one counts.") { set(s.copy(useReportedLimits = it)) }
            NumberField(s.minIntervalMs, "Milliseconds between requests", most = 60_000) { set(s.copy(minIntervalMs = it)) }
            NumberField(s.maxConcurrent, "Requests at once", least = 1, most = 10) { set(s.copy(maxConcurrent = it)) }
            NumberField(s.timeoutS, "Seconds to wait for an answer", least = 5, most = 25) { set(s.copy(timeoutS = it)) }
        }
        Card(title = "What is stored") {
            NumberField(s.rssPrefetchMinutes, "Fetch its feed every so many minutes", hint = "Then your instances are answered from the cache, and it sees one request however many ask. 5 to 120.", least = 5, most = 120, empty = "Off") { set(s.copy(rssPrefetchMinutes = it)) }
            NumberField(s.cacheMaxAgeMinutes, "Keep answers for so many minutes", hint = "Exactly this long, and nothing older even when it fails.", least = 1, most = 43_200, empty = "As usual") { set(s.copy(cacheMaxAgeMinutes = it)) }
        }
        Card(title = "How it is asked") {
            NumberField(s.priority, "Priority, 1 to 50", hint = "The shared entry of an instance takes the lowest of its indexers.", least = 1, most = 50) { set(s.copy(priority = it)) }
            Pick("Through a proxy", listOf(0L to "None") + proxies.map { it.id to it.name }, draft.proxy, hint = "Then everything goes through it, or fails: never directly instead.") { draft = draft.copy(proxy = it) }
            Toggle("Search by title, not by ids", s.ignoresIds == true, hint = "For one that says it can search by ids, but answers with other titles.") { set(s.copy(ignoresIds = it)) }
            Toggle("Call itself Sonarr", s.identifyAsSonarr == true, hint = "For one that lets only Sonarr in. Check its rules first.") { set(s.copy(identifyAsSonarr = it)) }
            LanguagesField("What MULTi means there", s.multiLanguages.orEmpty(), original = true, hint = badMulti ?: "For one whose MULTi releases always have the same languages. Leave it empty for an international one.", none = "Not said", most = 8) { set(s.copy(multiLanguages = it)) }
            Field(draft.end, { draft = draft.copy(end = it.take(10)) }, "The account ends on", placeholder = "2027-01-31", hint = "You are reminded 14 days before.", error = shown(badEnd), typed = Typed.NUMBER, last = true)
        }
    }
    SaveBar(ix == null || draft != start, if (ix == null) "Add it" else "Save") {
        tried = true
        if (wrong != null) return@SaveBar shell.say(wrong)
        shell.run {
            val body = whole.encodeToJsonElement(IndexerIn.serializer(), s.copy(name = s.name.trim(), baseUrl = s.baseUrl.trim(), apiKey = draft.key.trim().takeIf { it.isNotEmpty() }, accountEndsOn = draft.end.trim().takeIf { it.isNotEmpty() }, linkAll = s.linkAll.takeIf { ix == null && it == true })).jsonObject
            val sent = if (otherProxy) JsonObject(body + ("proxy_id" to draft.proxy.orNull())) else body
            shell.api.change(if (ix == null) "POST" else "PUT", if (ix == null) "indexers" else "indexers/${ix.id}", sent)
            shell.app.live.bump(Topic.SETUP)
            shell.say("Saved.")
            shell.leave(spot)
        }
    }
    BottomSheet(linking, { it.name }, { linking = null }) { one -> if (ix != null) LinkSheet(ix, one) { linking = null } }
}

internal fun Long.orNull() = if (this == 0L) JsonNull else JsonPrimitive(this)
private data class InstanceName(val id: Long, val name: String, val kind: String)

/** How one instance uses an indexer. Saving makes the link. */
@Composable
private fun LinkSheet(ix: IndexerOut, one: InstanceName, onClose: () -> Unit) {
    val shell = shell
    val link = ix.links.firstOrNull { it.instanceId == one.id }
    var set by remember { mutableStateOf(LinkIn(link?.categories.orEmpty(), link?.enableAuto ?: true, link?.enableInteractive ?: true, link?.enableRss ?: true, link?.enabled ?: true, link?.minSeeders ?: 1, link?.priority, link?.tags.orEmpty(), link?.titlesExpand ?: true)) }
    val known = ix.caps?.categories.orEmpty().flatMap { c -> listOf(c.id to c.name) + c.subs.map { it.id to "${c.name} / ${it.name}" } }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
        Toggle("Use ${ix.name} in ${one.name}", set.enabled == true) { set = set.copy(enabled = it) }
        Toggle("For new releases (RSS)", set.enableRss == true) { set = set.copy(enableRss = it) }
        Toggle("For automatic searches", set.enableAuto == true) { set = set.copy(enableAuto = it) }
        Toggle("For searches by hand", set.enableInteractive == true) { set = set.copy(enableInteractive = it) }
        Toggle("For searches by language titles", set.titlesExpand == true, hint = "Off saves searches. What it finds is still renamed.") { set = set.copy(titlesExpand = it) }
        if (ix.protocol == "torrent") NumberField(set.minSeeders, "Seeders, at least", most = 1000) { set = set.copy(minSeeders = it) }
        NumberField(set.priority, "Priority in this instance", least = 1, most = 50, empty = "That of the indexer") { set = set.copy(priority = it) }
        if (known.isEmpty()) Muted("Test the indexer to learn its categories. Until then every one is allowed.")
        else PickMany("Categories", known, set.categories.orEmpty(), hint = if (one.kind == "radarr") "Radarr uses the 2000s." else "Sonarr uses the 5000s.", none = "Every one", most = 64) { set = set.copy(categories = it) }
        ListField(set.tags.orEmpty(), "Tags of its entry", "With commas between. The shared entry has them only if every linked indexer has tags.", last = true) { set = set.copy(tags = it) }
        Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
            if (set.tags.orEmpty().let { t -> t.size > 10 || t.any { !Regex("[a-z0-9-]{1,32}").matches(it) } }) shell.say("At most 10 tags, of a to z, 0 to 9 and hyphens.")
            else if (set.minSeeders == null) shell.say("The seeders need a number.")
            else shell.run { shell.api.change("PUT", "instances/${one.id}/indexers/${ix.id}", set); shell.app.live.bump(Topic.SETUP); shell.say("Saved."); onClose() }
        }
        if (link != null) Button("Remove from ${one.name}", Modifier.fillMaxWidth(), Icons.Trash, danger = true) {
            shell.question = Question("Remove ${ix.name} from ${one.name}?", "Its settings there are lost, and it is not asked for ${one.name} any more.", "Remove", danger = true) { shell.run { shell.api.delete("instances/${one.id}/indexers/${ix.id}"); shell.app.live.bump(Topic.SETUP); onClose() } }
        }
    }
}

// ---- Prowlarr ----

private val unmovable = mapOf("cardigann" to "Prowlarr reads this site by its own definition. Predatarr cannot.", "native" to "It is built into Prowlarr. Predatarr cannot reach it.", "rss" to "A plain feed, not a Newznab or Torznab API.")

@Composable
fun IndexerImportPage() {
    val shell = shell
    var url by rememberSaveable { mutableStateOf("") }
    var key by remember { mutableStateOf("") }
    var http by rememberSaveable { mutableStateOf(false) }
    var found by remember { mutableStateOf<Inventory?>(null) }
    val taken = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty().map { it.name.lowercase() }
    SubPage("From Prowlarr") {
        Muted("This shows which indexers of a Prowlarr can move here. Prowlarr keeps their keys to itself, so you enter each key when you add one.")
        Field(url, { url = it }, "Address of Prowlarr", placeholder = "http://prowlarr:9696", typed = Typed.ADDRESS)
        Field(key, { key = it }, "Its API key", hint = "Used this once and not stored.", typed = Typed.SECRET, last = true)
        Toggle("Allow plain HTTP", http, hint = "It sends the key unencrypted. Only for a network you trust.") { http = it }
        Button("Look", Modifier.fillMaxWidth(), Icons.Search, primary = true, enabled = !shell.busy) {
            val wrong = addressFault(url, http) ?: "Enter the key.".takeIf { key.isBlank() }
            if (wrong != null) shell.say(wrong) else shell.run { found = shell.api.send<InventoryIn, Inventory>("POST", "prowlarr/inventory", InventoryIn(http, key.trim(), url.trim())); key = "" }
        }
        found?.let { f ->
            Muted("${number(f.portable)} of ${number(f.items.size)} can move." + if (f.blocked > 0) " Keep Prowlarr for the others." else "")
            Card(spacing = 0.dp) {
                for (i in f.items) {
                    val here = i.alreadyAdded || i.name.lowercase() in taken
                    NavRow(i.name, if (!i.portable) unmovable.of(i.reason ?: "native") else if (here) "Added already" else parts(if (i.protocol == "usenet") "Usenet" else "Torrent", if (i.enabled) null else "off in Prowlarr"), if (i.portable) Icons.Rss else Icons.Lock, if (i.portable && !here) look.accent else look.muted, arrow = i.portable && !here) {
                        if (i.portable && !here) shell.go(Page.OneIndexer(from = listOf(i.name, if (i.protocol == "usenet") "usenet" else "torrent", i.baseUrl.orEmpty(), i.apiPath ?: "/api").joinToString("\n") { it.replace("\n", " ") }))
                    }
                }
            }
        }
    }
}

// ---- keys of other tools ----

@Composable
fun ClientsPage() {
    val shell = shell
    val now = now
    val list = rememberLoaded<List<ClientOut>>("client keys", Topic.SETUP) { get("client-keys") }
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value
    var editing by remember { mutableStateOf<ClientOut?>(null) }
    var made by remember { mutableStateOf<ClientCreated?>(null) }
    SubPage("Client keys", { IconButton(Icons.Plus, "Add a client") { editing = ClientOut(enabled = true, requestsPerMinute = 60) } }) {
        Muted("For tools other than Radarr and Sonarr, such as cross-seed or autobrr. Each key opens only the indexers chosen for it, with its own limits.")
        Await(list) { all ->
            if (all.isEmpty()) Empty(Icons.Key, "No clients yet", "Add one to give a tool its own key and address.", "Add a client") { editing = ClientOut(enabled = true, requestsPerMinute = 60) }
            else Card(spacing = 0.dp) {
                for (c in all) {
                    val live = c.indexerIds.filter { id -> indexers == null || indexers.any { it.id == id } }
                    NavRow(c.name, parts(
                        if (c.enabled) null else "off", if (c.indexerIds.isEmpty()) "every indexer" else if (live.isEmpty()) "no indexer, all are deleted" else count(live.size, "indexer"), "${number(c.queriesToday)}${c.queriesPerDay?.let { " of ${number(it)}" } ?: ""} searches and ${number(c.grabsToday)}${c.grabsPerDay?.let { " of ${number(it)}" } ?: ""} downloads today",
                        c.lastUsedAt?.let { "used ${ago(it, now)}" } ?: "never used",
                    ), Icons.Key, if (c.enabled) look.accent else look.muted) { editing = c }
                }
            }
        }
    }
    BottomSheet(editing, { if (it.id == 0L) "New client" else it.name }, { editing = null }) { c -> ClientSheet(c, indexers, { made = it }) { editing = null } }
    BottomSheet(made, { "Key of ${it.client.name}" }, { made = null }) { m ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Muted("Enter it as the API key of the tool. It is shown only now.")
            Secret(m.key, "Key")
            val base = shell.home.link.server.trimEnd('/') + m.client.path
            for (ix in indexers.orEmpty().filter { m.client.indexerIds.isEmpty() || it.id in m.client.indexerIds }) { Muted("Address for ${ix.name}, with the path /api"); Secret("$base/${ix.id}", "Address") }
        }
    }
}

@Composable
private fun ClientSheet(c: ClientOut, indexers: List<IndexerOut>?, onKey: (ClientCreated) -> Unit, onClose: () -> Unit) {
    val shell = shell
    val live = c.indexerIds.filter { id -> indexers == null || indexers.any { it.id == id } }
    var set by remember { mutableStateOf(ClientIn(c.categories, c.enabled, c.grabsPerDay, live, c.minSeeders, c.name, c.queriesPerDay, c.requestsPerMinute)) }
    Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
        Field(set.name, { set = set.copy(name = it) }, "Name")
        Toggle("Switched on", set.enabled == true) { set = set.copy(enabled = it) }
        if (live.size < c.indexerIds.size) Notice(if (live.isEmpty()) "Every indexer of this key is deleted, so it reaches none. If you choose none, it opens all of them." else "${count(c.indexerIds.size - live.size, "deleted indexer")} will be taken off this key.")
        Some("Indexers it may use", indexers.orEmpty().map { it.id to it.name }, set.indexerIds.orEmpty().toSet()) { set = set.copy(indexerIds = it.toList()) }
        Muted("None chosen is every one.")
        ListField(set.categories.orEmpty().map { "$it" }, "Categories", "Their numbers, such as 2000, 5000. Empty is every one.") { set = set.copy(categories = it.map { n -> n.toLongOrNull() ?: 0 }) }
        NumberField(set.minSeeders, "Seeders, at least", most = 1000) { set = set.copy(minSeeders = it) }
        NumberField(set.requestsPerMinute, "Requests a minute", least = 1, most = 600) { set = set.copy(requestsPerMinute = it) }
        NumberField(set.queriesPerDay, "Searches a day", hint = "They never use the last fifth of the limit of an indexer, which stays for Radarr and Sonarr.", least = 1, most = 1_000_000, empty = "No limit") { set = set.copy(queriesPerDay = it) }
        NumberField(set.grabsPerDay, "Downloads a day", least = 1, most = 1_000_000, empty = "No limit", last = true) { set = set.copy(grabsPerDay = it) }
        Button(if (c.id == 0L) "Make a key" else "Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
            if (set.name.trim().length !in 1..64) shell.say("Give it a name of at most 64 characters.")
            else if (set.categories.orEmpty().let { it.size > 64 || it.any { n -> n !in 1..999_999 } }) shell.say("Categories are numbers with commas between.")
            else if (set.minSeeders == null || set.requestsPerMinute == null) shell.say("Every field needs a number.")
            else shell.run {
                val body = set.copy(name = set.name.trim())
                if (c.id == 0L) onKey(shell.api.send("POST", "client-keys", body)) else { shell.api.change("PUT", "client-keys/${c.id}", body); shell.say("Saved.") }
                shell.app.live.bump(Topic.SETUP)
                onClose()
            }
        }
        if (c.id != 0L) {
            Button("New key", Modifier.fillMaxWidth(), Icons.Refresh) { shell.question = Question("A new key for ${c.name}?", "The old one stops working at once. The new one is shown once.", "Make a new key") { shell.run { onKey(shell.api.make("POST", "client-keys/${c.id}/rotate")); shell.app.live.bump(Topic.SETUP); onClose() } } }
            Button("Delete", Modifier.fillMaxWidth(), Icons.Trash, danger = true) { shell.question = Question("Delete ${c.name}?", "Its key stops working at once. Its requests stay in the log.", "Delete", danger = true) { shell.run { shell.api.delete("client-keys/${c.id}"); shell.app.live.bump(Topic.SETUP); onClose() } } }
        }
    }
}
