package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.*
import kotlinx.coroutines.delay
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonPrimitive

// What goes between the instances and the indexers: the entries that lead here, each request, what is stored, and how it all does.

// ---- the way of a request ----

private val stages = listOf(
    listOf("Request from an instance", "Each instance talks to Predatarr as if it were an indexer, at its own address and with its own key.", "Only known kinds of requests get through; everything else is refused, never passed on.", "Categories are cut down to those the instance was given.") to ("Index sync" to Page.IndexSync),
    listOf("What is stored", "An equal request is answered from the cache, so the indexer is not asked twice.", "Equal requests that arrive together share one call.", "If an indexer fails, an older copy of the answer is given, or an empty page: the instances never get an error.", "Before a hunt the stored searches for its item are dropped, so that it sees fresh results.") to ("Cache and health" to Page.Cache),
    listOf("Call to the indexer", "What is not stored goes to the indexer, within its limits and with a pause between requests.", "An indexer that fails is left alone for a while. Hunts wait while no linked indexer can search.") to ("Indexer statistics" to Page.IndexerStats),
    listOf("Language titles", "The titles of your library in the languages you choose widen what is searched and recognised.", "A search by id can add searches by the other titles of the item.", "A release with a local title is matched to its item, and renamed if you chose so.") to ("Language titles" to Page.Names),
    listOf("Release filter", "Releases the instance would refuse anyway are removed before they reach it.", "Each one is judged by the quality profile and custom formats, and by the file of the item if you chose so.", "Only what is certain is removed. It is off until switched on, and begins by only recording.") to ("Release filter" to Page.ReleaseFilter),
    listOf("Answer", "The result goes back to the instance, marked as from the cache, from the indexer or an older copy.", "Every answer is counted: where it came from and how long it took.") to ("Answer statistics" to Page.AnswerStats),
)

@Composable
fun FlowPage() = SubPage("The way of a request") {
    val shell = shell
    stages.forEachIndexed { at, (words, link) ->
        Card(title = "${at + 1}. ${words[0]}") {
            Text(words[1])
            for (line in words.drop(2)) Muted(line)
            NavRow(link.first) { shell.go(link.second) }
        }
    }
}

// ---- index sync ----

private val levels = listOf("off" to "Off", "add_remove" to "Add and remove", "full" to "Full")
private val levelHints = mapOf(
    "off" to "Nothing is written to the instance.", "add_remove" to "Makes missing entries and deletes those Predatarr made and no longer wants. Entries that are there are not changed.",
    "full" to "Also keeps its entries up to date, with tags, categories, address and key, and repairs those that were changed there.",
)
private val syncErrors = mapOf(
    "proxy_url_required" to "Enter the address at which the instance reaches Predatarr.", "sync_off" to "Index sync is off for this instance.", "sync_confirm_required" to "This sync would delete most of the entries Predatarr made.",
    "kept_until_replaced" to "Kept until the shared entry is saved, so that the instance does not lose its indexers meanwhile.", "arr_schema_missing" to "The instance offers no Newznab or Torznab indexer.", "arr_entry_missing" to "The entry is gone from the instance.",
) + SYNC_ERROR

@Composable
fun IndexSyncPage() = SubPage("Index sync") {
    val shell = shell
    val instances = rememberInstances()
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty()
    Note("Puts the linked indexers into your instances as entries that lead to Predatarr. It changes only the entries it made.")
    if (instances.isEmpty()) Empty(Icons.Server, "No instances yet", "Add an instance first.", "To the instances") { shell.go(Page.Instances) }
    for (one in instances) SyncCard(one, indexers)
}

@Composable
private fun SyncCard(one: Instance, indexers: List<IndexerOut>) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<SyncSettingsOut>("index sync ${one.id}", Topic.SETUP) { get("instances/${one.id}/indexer-sync") }
    val key = rememberLoaded<ProxyKeyStatus>("proxy key ${one.id}", Topic.SETUP) { get("instances/${one.id}/proxy-key") }
    var plan by remember { mutableStateOf<SyncPreview?>(null) }
    var done by remember { mutableStateOf<SyncResultOut?>(null) }
    var fresh by remember { mutableStateOf<String?>(null) }
    Card(title = one.name) {
        Await(loaded) { was ->
            var set by remember(was) { mutableStateOf(SyncSettingsIn(was.driftCheckHours, was.level, was.proxyUrl.orEmpty(), was.purgeBeforeHunt)) }
            val dirty = set != SyncSettingsIn(was.driftCheckHours, was.level, was.proxyUrl.orEmpty(), was.purgeBeforeHunt)
            Guard(dirty)
            fun sync(sure: Boolean): kotlinx.coroutines.Job = shell.run {
                try { done = shell.api.send<SyncRun, SyncResultOut>("POST", "instances/${one.id}/indexer-sync", SyncRun(sure)); plan = null; shell.app.live.bump(Topic.SETUP) }
                catch (e: Refused) {
                    if (e.code != "sync_confirm_required") throw e
                    val p: SyncPreview = shell.api.get("instances/${one.id}/indexer-sync/preview")
                    plan = p
                    shell.question = Question("Remove these entries from ${one.name}?", "This sync would delete most of the entries Predatarr made: ${p.actions.filter { it.action == "delete" }.joinToString(", ") { it.name }}. It can add them again, but not what was changed in them there.", "Remove", danger = true) { sync(true) }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Choice("How much", levels, set.level) { set = set.copy(level = it) }
                Muted(levelHints.of(set.level))
                Field(set.proxyUrl.orEmpty(), { set = set.copy(proxyUrl = it) }, "Address of Predatarr, as the instance sees it", placeholder = "http://predatarr:9797", typed = Typed.ADDRESS)
                if (set.proxyUrl.orEmpty().trim().startsWith("http:")) Muted("Plain HTTP works only from private networks, and only for the indexers.")
                NumberField(set.driftCheckHours, "Look for changes every so many hours", least = 1, most = 168) { set = set.copy(driftCheckHours = it) }
                Toggle("Drop stored searches before a hunt", set.purgeBeforeHunt == true, hint = "So a hunt asks the indexers, not an answer an hour old.") { set = set.copy(purgeBeforeHunt = it) }
                if (dirty) Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
                    val url = set.proxyUrl.orEmpty().trim()
                    if (set.level != "off" && addressFault(url, null) != null) shell.say("Enter the address, for example http://predatarr:9797.")
                    else if (set.driftCheckHours == null) shell.say("The hours need a number.")
                    else shell.run { loaded.value = shell.api.send<SyncSettingsIn, SyncSettingsOut>("PUT", "instances/${one.id}/indexer-sync", set.copy(proxyUrl = url.takeIf { it.isNotEmpty() })); plan = null; done = null; shell.app.live.bump(Topic.SETUP); shell.say("Saved.") }
                } else Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Button("Preview", Modifier.weight(1f), Icons.Search, enabled = !shell.busy) { shell.run { plan = shell.api.get("instances/${one.id}/indexer-sync/preview"); done = null } }
                    if (was.level != "off") Button("Sync now", Modifier.weight(1f), Icons.Refresh, primary = true, enabled = !shell.busy) { sync(false) }
                }
                plan?.let { p ->
                    if (p.actions.isEmpty()) Muted("Nothing to change. ${count(p.inSync, "entry is", "entries are")} as wanted.")
                    for (a in p.actions) Fact(when (a.action) { "create" -> "Add"; "update" -> "Change"; else -> "Remove" }, a.name)
                    if (p.level == "off") Muted("It is off: this is what Full would do.")
                    if (p.unmanaged.isNotEmpty()) Muted("Not made by Predatarr, so never touched: ${p.unmanaged.joinToString(", ")}.")
                }
                done?.let { r ->
                    Muted("${number(r.created)} added, ${number(r.updated)} changed, ${number(r.deleted)} removed" + if (r.failed > 0) ", ${number(r.failed)} failed." else ".")
                    for (e in r.entries.filter { !it.ok }) Notice(e.error?.let { syncErrors[it] ?: it } ?: "It failed.", danger = true, title = e.name)
                } ?: was.lastRunAt?.let { Muted("Last sync ${ago(it, now)}.") }
            }
        }
        val linked = indexers.mapNotNull { ix -> ix.links.firstOrNull { it.instanceId == one.id }?.let { ix to it } }
        if (linked.isEmpty()) NavRow("No indexer is linked", "Link one on its page", Icons.Rss) { shell.go(Page.Indexers) }
        for ((ix, l) in linked) NavRow(ix.name, l.lastSyncError?.let { syncErrors[it] ?: it } ?: parts(if (!l.enabled) "switched off" else if (l.arrIndexerId != null) "in entry ${l.arrIndexerId}" else "not added yet", l.lastSyncedAt?.let { "synced ${ago(it, now)}" }), Icons.Rss, hintColor = if (l.lastSyncError != null) look.warn else look.muted) { shell.go(Page.OneIndexer(ix.id)) }
        key.value?.let { k ->
            val full = loaded.value?.level == "full"
            val off = loaded.value?.level == "off"
            val rest = if (full || !k.configured && !off) "The next sync, in a few seconds, puts it into ${one.name}." else "Enter it by hand in the entries of Predatarr in ${one.name}, or they stop working."
            NavRow(if (k.configured) "Its key here" else "No key here yet", if (k.configured) parts("made ${ago(k.rotatedAt ?: 0, now)}", k.lastUsedAt?.let { "used ${ago(it, now)}" } ?: "not used yet") else if (off) "Make one for entries you enter by hand" else "The next sync makes one", Icons.Key, arrow = false) {
                shell.question = Question(if (k.configured) "A new key for ${one.name}?" else "Make a key for ${one.name}?", (if (k.configured) "The old key stops working at once. " else "It is shown once. ") + rest, if (k.configured) "Make a new key" else "Make a key", danger = k.configured) {
                    shell.run { fresh = shell.api.send<ProxyKeyRotate, ProxyKeyOut>("POST", "instances/${one.id}/proxy-key/rotate", ProxyKeyRotate(!k.configured)).proxyKey; key.again() }
                }
            }
            fresh?.let { Secret(it, "Key"); Muted("Shown once. $rest") }
        }
    }
}

// ---- the request log ----

private val requestKinds = mapOf("search" to "Search", "rss" to "RSS poll", "grab" to "Download", "caps" to "Capabilities")
internal val answered = mapOf("hit" to "From the cache", "miss" to "From the indexer", "coalesced" to "Shared a call", "stale" to "Older copy, indexer failed", "error" to "Failed")
private fun mood3(origin: String) = when (origin) { "hit" -> Mood.GOOD; "stale" -> Mood.WARN; "error" -> Mood.BAD; else -> Mood.QUIET }
private val askers = listOf("" to "Anyone", "arr" to "Instances", "prefetch" to "Fetching feeds", "manual" to "Manual search", "client" to "Client keys")
private val requestErrors = mapOf(
    "indexer_backing_off" to "The indexer was left alone after earlier failures.", "indexer_disabled" to "The indexer is switched off or refused the key.", "grab_limit_reached" to "The limit of downloads for the day was spent.", "link_expired" to "The download link had expired.",
    "release_incomplete" to "The release is incomplete at your Usenet providers, so it was said to be gone.", "grab_other_film" to "The release is another film, so it was said to be gone.", "grab_not_an_upgrade" to "The release cannot improve its item, so it was said to be gone.",
    "grab_audio_missing" to "Its audio lacks the wanted language, so it was said to be gone.", "not_supported" to "The indexer does not offer this kind of search.", "internal_error" to "Predatarr could not ask the indexer.",
) + INDEXER_ERROR
private val modes = mapOf("search" to "Search by text", "tvsearch" to "Search for a series", "music" to "Search for music", "book" to "Search for a book", "movie" to "Search for a movie", "caps" to "Capabilities")
private val params = mapOf("q" to "text", "cat" to "categories", "season" to "season", "ep" to "episode", "imdbid" to "IMDb", "tmdbid" to "TMDB", "tvdbid" to "TVDB", "tvmazeid" to "TVmaze", "rid" to "TVRage", "artist" to "artist", "album" to "album", "author" to "author", "title" to "title", "year" to "year", "genre" to "genre", "offset" to "from", "limit" to "up to", "maxage" to "days at most")

/** "Search for a movie · IMDb 0133093": what the log holds as `t=movie&imdbid=0133093`, in words. The text comes as it was, with its ampersands. */
internal fun queryText(query: String?): String {
    if (query.isNullOrEmpty()) return ""
    val pairs = query.split(Regex("&(?=(?:t|extended|${params.keys.joinToString("|")})=)")).map { it.substringBefore('=') to it.substringAfter('=', "") }
    return parts(pairs.firstOrNull { it.first == "t" }?.second?.let { modes[it] ?: it }, *pairs.filter { it.first !in listOf("t", "extended") }.map { (k, v) -> if (k == "q") "“$v”" else "${params[k] ?: k} ${if (k == "cat") v.replace(",", ", ") else v}" }.toTypedArray())
}

@Serializable private data class LogView(val indexer: Long? = null, val instance: Long? = null, val kind: String = "", val origin: String = "", val source: String = "", val release: String = "")

@Composable
fun RequestsPage(indexer: Long?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var view by rememberDraft { LogView(indexer) }
    var text by remember { mutableStateOf(view.release) }
    LaunchedEffect(view.release) { if (text != view.release) { delay(400); text = view.release } }
    val asked = view.copy(release = text.trim())
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty()
    var one by remember { mutableStateOf<RequestOut?>(null) }
    TopBar("Request log", { shell.back() }) { IconButton(Icons.Refresh, "Look again") { shell.app.live.bump(Topic.NZBS) } }
    SearchBar(view.release, "Requests that brought a release") { view = view.copy(release = it.take(200)) }
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        PickChip("Indexer", listOf<Pair<Long?, String>>(null to "Every indexer") + indexers.map { it.id to it.name }, view.indexer, null) { view = view.copy(indexer = it) }
        InstanceChip(view.instance) { view = view.copy(instance = it) }
        PickChip("Kind", listOf("" to "Every kind") + requestKinds.toList(), view.kind, "") { view = view.copy(kind = it) }
        PickChip("Answer", listOf("" to "Every answer") + answered.toList(), view.origin, "") { view = view.copy(origin = it) }
        PickChip("Asked by", askers, view.source, "") { view = view.copy(source = it) }
    }
    val list = rememberPaged<RequestOut>("requests $asked", Topic.NZBS, id = { it.id }) { after ->
        get<RequestsOut>("indexers/requests", "indexer" to asked.indexer, "instance" to asked.instance, "kind" to asked.kind, "origin" to asked.origin, "source" to asked.source, "release" to asked.release, "before" to after, "limit" to 100).let { Chunk(it.requests, it.nextBefore?.toString()) }
    }
    LongList(list, { it.id }, { if (asked == LogView()) Empty(Icons.List, "No requests yet", "They show up here once an instance searches through Predatarr.") else Empty(Icons.Filter, "Nothing fits", "No request fits these filters.") }, Modifier.weight(1f)) { r, first, last ->
        CardRow(first, last, onClick = { one = r }) {
            Lines(if (r.source == "manual") "Search by hand" else r.title ?: queryText(r.query).ifEmpty { requestKinds.of(r.kind) }, parts(requestKinds.of(r.kind), r.asker(), r.indexerName, ago(r.at, now)), r.error?.let { requestErrors.of(it) })
            MoodTag(answered.of(r.origin), mood3(r.origin))
        }
    }
    BottomSheet(one, { requestKinds.of(it.kind) }, { one = null }) { r ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(2.dp)) {
            r.error?.let { Notice(requestErrors.of(it)) }
            Fact("Asked by", r.asker()); Fact("Indexer", r.indexerName); Fact("Answer", answered.of(r.origin)); Fact("At", moment(r.at)); Fact("Took", millis(r.ms))
            FactIf("Release", r.title); if (r.source == "manual") Muted("The text of a search by hand is not logged.") else FactIf("Asked for", queryText(r.query))
            if (r.kind in listOf("search", "rss")) Fact("Releases", number(r.releases))
            if (r.filtered > 0) Fact("Filtered out", number(r.filtered))
            if (r.extras > 0) Fact("Searches by other titles", number(r.extras))
            r.arrRequestId?.let { id -> Button("What ${r.instanceName ?: "the instance"} got", Modifier.fillMaxWidth().padding(top = 12.dp), Icons.List) { one = null; shell.go(Page.ArrRequest(id)) } }
        }
    }
}

private fun RequestOut.asker() = instanceName ?: when (source) { "manual" -> "Manual search"; "client" -> client ?: "A client key"; "prefetch" -> "Fetching feeds"; else -> "An instance" }

private val skips = mapOf(
    "rss_off" to "RSS is switched off for it in the instance.", "search_off" to "Searches are switched off for it in the instance.", "categories" to "It is linked without any of the categories asked for.", "unsupported" to "It offers no such search.",
    "no_title" to "It cannot search by these ids, and the item is not in the library to search by its title.",
)
private val fates = mapOf("sent" to ("Sent" to Mood.GOOD), "filtered" to ("Filtered out" to Mood.WARN), "min_seeders" to ("Too few seeders" to Mood.WARN), "no_link" to ("No link" to Mood.BAD))
private val notes = mapOf(
    "would_filter" to "The filter only records; it would have removed this.", "kept_guard" to "The filter would remove it, but a feed always keeps one release, so that it is never empty.", "unsure" to "The filter was not sure about every rule, so it kept it.",
    "multi_languages" to "Sent with the languages MULTi stands for at this indexer.", "filter_failed" to "The filter could not judge this page, so it was sent as it was.",
)

private fun ReleaseOut.why(): String {
    val by = rule?.let { RULES.of(it) + (profileName ?: profileId?.let { id -> "profile $id" })?.let { " ($it)" }.orEmpty() }
    return when (decision) {
        "filtered" -> by ?: "The release filter removed it."
        "min_seeders" -> "Fewer seeders than this indexer needs in the instance."
        "no_link" -> "Predatarr could not make a download link for it."
        else -> listOfNotNull(note?.let { notes.of(it) }, by.takeIf { note != "filter_failed" }, "Its title fits several items, so it was not renamed.".takeIf { titleAmbiguous }).joinToString(" ")
    }
}

@Composable
fun ArrRequestPage(id: Long) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val loaded = rememberLoaded<ArrRequestOut>("arr request $id") { get("indexers/requests/arr/$id") }
    var show by remember { mutableStateOf("") }
    TopBar(loaded.value?.let { "${requestKinds.of(it.kind)} by ${it.instanceName}" } ?: "Request", { shell.back() })
    Await(loaded, Modifier.weight(1f)) { d ->
        val rows = d.releases.filter { r -> when (show) { "sent" -> r.decision == "sent"; "not" -> r.decision != "sent"; "renamed" -> r.sentTitle != null || r.wouldTitle != null; else -> true } }
        PlainList(rows, head = {
            Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(12.dp)) {
                Card(spacing = 2.dp) {
                    Text(queryText(d.query))
                    Fact("Asked", moment(d.at)); Fact("Came back", count(d.received, "release")); Fact("Sent to ${d.instanceName}", number(d.sent)); Fact("Filtered out", number(d.filtered)); Fact("Renamed", number(d.renamed)); Fact("Too few seeders, or no link", number(d.dropped)); Fact("Took", millis(d.ms))
                }
                if (d.note == "later_page") Muted("A later page of a search. The whole search went with the first page, so nothing was asked.")
                if (d.answers.isNotEmpty()) Card(spacing = 0.dp, title = "Indexers asked") { for (a in d.answers) NavRow(a.indexerName, parts(answered.of(a.origin), count(a.releases + a.filtered, "release"), millis(a.ms), a.error?.let { requestErrors.of(it) }), Icons.Rss) { shell.go(Page.Requests(a.indexerId)) } }
                if (d.skipped.isNotEmpty()) Card(spacing = 4.dp, title = "Not asked") { for (s in d.skipped) Lines(s.indexerName ?: "A deleted indexer", skips.of(s.reason)) }
                if (d.kind != "caps" && d.releases.isNotEmpty()) Segments(listOf("" to "All", "sent" to "Sent", "not" to "Not sent", "renamed" to "Renamed").map { it.second }, listOf("", "sent", "not", "renamed").indexOf(show)) { show = listOf("", "sent", "not", "renamed")[it] }
                if (d.releases.isEmpty() && d.kind != "caps") Muted("No release came back.") else if (rows.isEmpty() && d.kind != "caps") Muted("No release of this request fits.")
                if (d.truncated) Muted("More came back than are kept. The numbers above count all of them.")
            }
        }) { r, first, last ->
            CardRow(first, last) {
                Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                    Text(r.sentTitle ?: r.title)
                    if (r.sentTitle != null) Muted("Renamed from ${r.title}")
                    if (r.wouldTitle != null) Muted("Would be renamed to ${r.wouldTitle}")
                    Muted(parts(r.indexerName ?: "a deleted indexer", size(r.size), r.seeders?.let { "${number(it)} seeding" }))
                    r.why().takeIf { it.isNotEmpty() }?.let { Muted(it) }
                }
                fates[r.decision]?.let { (text, mood) -> MoodTag(text, mood) }
            }
        }
    }
}

// ---- the cache ----

private val stored = listOf("" to "Everything", "rss" to "RSS polls", "search" to "Searches", "caps" to "Capabilities")

@Composable
fun CachePage() = SubPage("Cache and health") {
    val shell = shell
    val loaded = rememberLoaded<CacheOut>("cache", Topic.SETUP) { get("cache") }
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty()
    var of by remember { mutableStateOf<Long?>(null) }
    var kind by remember { mutableStateOf("") }
    Await(loaded) { c ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Card {
                Tile("Answers stored", number(c.entries))
                Tile("Answers given from them", number(c.hits), "Requests your indexers did not get.")
                Meter("Room", c.bytes, c.maxBytes, text = "${size(c.bytes)} of ${size(c.maxBytes)}")
            }
            Card(title = "Clear it") {
                Pick("Of", listOf<Pair<Long?, String>>(null to "Every indexer") + indexers.map { it.id to it.name }, of) { of = it }
                Choice("What", stored, kind) { kind = it }
                Button("Clear", Modifier.fillMaxWidth(), Icons.Trash, danger = true, enabled = !shell.busy) {
                    val what = "${if (kind.isEmpty()) "Everything stored" else stored.first { it.first == kind }.second} of ${indexers.firstOrNull { it.id == of }?.name ?: "every indexer"}"
                    shell.question = Question("Clear the cache?", "$what is deleted. The next requests go to the indexers, and count against their limits.", "Clear", danger = true) { shell.run { val r: PurgeOut = shell.api.send("POST", "cache/purge", PurgeIn(of, kind.takeIf { it.isNotEmpty() })); loaded.again(); shell.say("${count(r.removed, "answer")} deleted.") } }
                }
            }
            var age by remember(c.maxAgeMinutes) { mutableStateOf(c.maxAgeMinutes) }
            val ages = (listOf(15L, 30, 60, 180, 360, 720, 1440, 4320, 10_080, 43_200) + listOfNotNull(c.maxAgeMinutes)).distinct().sorted()
            Card(title = "Oldest answer kept") {
                Pick("Delete answers older than", listOf<Pair<Long?, String>>(null to "As usual, for each kind") + ages.map { it to duration(it * 60) }, age, hint = "Older ones are deleted, and asked for again.") { age = it }
                if (age != c.maxAgeMinutes) Button("Save", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = !shell.busy) {
                    shell.run { val r: CacheSettingsOut = shell.api.send("PUT", "cache/settings", mapOf("max_age_minutes" to (age?.let { JsonPrimitive(it) } ?: JsonNull))); loaded.again(); shell.say(if (r.removed > 0) "Saved, and ${count(r.removed, "old answer")} deleted." else "Saved.") }
                }
            }
        }
    }
    if (indexers.isNotEmpty()) Card(spacing = 8.dp, title = "Health of the indexers") {
        for (ix in indexers) {
            val (text, mood) = state(ix.enabled, ix.state)
            Row(Modifier.fillMaxWidth().tap { shell.go(Page.OneIndexer(ix.id)) }.padding(vertical = 4.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) { Lines(ix.name, ix.used(), ix.lastError?.let { INDEXER_ERROR.of(it) }); MoodTag(text, mood) }
        }
    }
}

// ---- how each indexer does ----

@Serializable private data class StatsView(val days: Int = 30, val hours: Int? = null, val indexer: Long? = null)

private val callKinds = mapOf("search" to "Searches", "rss" to "RSS polls", "caps" to "Capabilities", "grab" to "Downloads")
private val failures = mapOf(
    "timeout" to "Took too long", "indexer_unreachable" to "Not reachable", "indexer_rate_limited" to "Too many requests", "indexer_auth_failed" to "Key refused", "indexer_error" to "Answered with an error", "indexer_response_too_large" to "Answer too large",
    "indexer_invalid_response" to "No Newznab or Torznab answer", "indexer_link_refused" to "Download link refused",
)

/** The limit an indexer seems to have, and what says so. */
internal fun IndexerLimitOut.said(what: String): Pair<String, String> {
    val own = configured?.let { " The limit set here is ${number(it)} a day." }.orEmpty()
    return when {
        estimate != null -> "about ${number(estimate)}" to "Reached ${count(hits, "time")}, after ${if (low != null && high != null && low != high) "${number(low)} to ${number(high)}" else number(estimate)} $what in the 24 hours before.$own"
        hits > 0 -> "reached" to "Reached ${count(hits, "time")}, too soon after the count began.$own"
        peak24h > 0 -> "at least ${number(peak24h)}" to "Up to ${number(peak24h)} $what in 24 hours went through.$own"
        else -> "not known" to "No $what yet.$own"
    }
}
private fun part(of: Long, all: Long) = if (all > 0) share(of.toDouble() / all) else "none"
private fun time(ms: Long?) = ms?.let(::millis) ?: "none"

@Composable
fun IndexerStatsPage() {
    val shell = shell
    val now = now
    var view by rememberDraft { StatsView() }
    val loaded = rememberLoaded<StatsOut>("indexer stats ${view.days} ${view.hours}") { if (view.hours != null) get("indexers/stats", "hours" to view.hours) else get("indexers/stats", "days" to view.days) }
    SubPage("Indexer statistics") {
        ChipLine(inset = 0.dp) {
            PickChip("Period", listOf(StatsView(7), StatsView(30), StatsView(90), StatsView(365), StatsView(hours = 24), StatsView(hours = 72), StatsView(hours = 168)).map { it to (it.hours?.let { h -> "$h hours, by the hour" } ?: "${it.days} days") }, view.copy(indexer = null), StatsView()) { view = it.copy(indexer = view.indexer) }
            PickChip("Indexer", listOf<Pair<Long?, String>>(null to "Every indexer") + loaded.value?.indexers.orEmpty().map { it.id to it.name }, view.indexer, null) { view = view.copy(indexer = it) }
        }
        Await(loaded) { s ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val one = s.indexers.firstOrNull { it.id == view.indexer }
                if (s.indexers.isEmpty()) Empty(Icons.Chart, "No indexers yet", "The statistics begin with the first search that is passed on.")
                else if (one != null) OneIndexerStats(one, view, now)
                else {
                    val searches = s.indexers.sumOf { it.searchesOk + it.searchesFailed }
                    val failed = s.indexers.sumOf { it.searchesFailed }
                    val timed = s.indexers.filter { it.latency.avgMs != null && it.searchesOk > 0 }
                    val hits = s.indexers.sumOf { it.cacheHits }
                    val all = hits + s.indexers.sumOf { it.queries }
                    Card {
                        Tile("Searches sent to indexers", number(searches), if (failed > 0) "${number(failed)} failed, ${part(failed, searches)}." else "None failed.")
                        Tile("Answered in", time(timed.sumOf { it.searchesOk }.takeIf { it > 0 }?.let { n -> timed.sumOf { (it.latency.avgMs ?: 0) * it.searchesOk } / n }), "On average, of those that worked.")
                        Tile("From the cache", part(hits, all), "${number(hits)} of ${count(all, "answer")}.")
                        Tile("Downloads", number(s.indexers.sumOf { it.grabs }))
                    }
                    Card(spacing = 0.dp, title = "Each indexer") {
                        for (i in s.indexers) NavRow(i.name, parts("${number(i.searchesOk + i.searchesFailed)} searches", "${part(i.searchesOk, i.searchesOk + i.searchesFailed)} worked", time(i.latency.avgMs), "${part(i.cacheHits, i.cacheHits + i.queries)} from the cache", count(i.grabs, "download"), "limit ${i.limits.searches.said("searches").first}"), Icons.Rss) { view = view.copy(indexer = i.id) }
                    }
                    Overlap(view.hours?.let { (it + 23) / 24 } ?: view.days)
                }
                if (s.indexers.isNotEmpty()) Muted("Limits are worked out from the last ${count(s.limitDays, "day")}: from what was asked in the 24 hours before an indexer said its limit was reached. Other apps with the same key are not counted. Days and hours are UTC.", Modifier.padding(horizontal = Sizes.pad))
            }
        }
    }
}

@Composable
private fun OneIndexerStats(i: IndexerStatsOut, view: StatsView, now: Long) {
    val shell = shell
    val unit = if (view.hours != null) "hour" else "day"
    val searches = i.searchesOk + i.searchesFailed
    val answers = i.cacheHits + i.queries
    val (text, mood) = state(i.enabled, i.state)
    Card {
        Row(Modifier.tap { shell.go(Page.OneIndexer(i.id)) }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) { Lines(i.name, i.lastOkAt?.let { "Last answered ${ago(it, now)}" } ?: "No answer yet"); MoodTag(text, mood) }
        if (i.state != "ok") i.lastError?.let { Notice(INDEXER_ERROR.of(it)) }
        Tile("Answered in", time(i.latency.avgMs), "Half within ${time(i.latency.p50Ms)}, 95% within ${time(i.latency.p95Ms)}, the slowest ${time(i.latency.maxMs)}.")
        Tile("Searches that worked", part(i.searchesOk, searches), "${number(i.searchesOk)} of ${number(searches)}.")
        Tile("From the cache", part(i.cacheHits, answers), "${number(i.cacheHits)} of ${count(answers, "answer")}" + if (i.staleServed > 0) ", ${number(i.staleServed)} older copies while it failed." else ".")
        Tile("Results of a search", if (i.answers > 0) "%.1f".format(i.results.toDouble() / i.answers) else "none", if (i.answers > 0) "${part(i.emptyAnswers, i.answers)} of the answers were empty." else null)
        Tile("Downloads", number(i.grabs), if (i.grabCheck.checked > 0 || i.grabsElsewhere > 0) parts("${number(i.grabCheck.checked)} checked", "${number(i.grabCheck.incomplete)} refused as incomplete", "${number(i.grabCheck.unchecked)} let through unchecked", "${number(i.grabsElsewhere)} by another indexer") else null)
    }
    Card(title = "Limits in 24 hours") {
        i.limits.searches.said("searches").let { (value, why) -> Tile("Searches", value, why + (i.limits.searches.lastHitAt?.let { " Last ${ago(it, now)}." } ?: "")) }
        i.limits.downloads.said("downloads").let { (value, why) -> Tile("Downloads", value, why + (i.limits.downloads.lastHitAt?.let { " Last ${ago(it, now)}." } ?: "")) }
    }
    val dates = i.days.map { it.date }
    if (i.days.any { it.avgMs != null }) Card { TimeChart("Time to answer, each $unit", dates, listOf(Series("Average", inks[0], i.days.map { it.avgMs?.toDouble() }), Series("95% within", inks[1], i.days.map { it.p95Ms?.toDouble() }, dashed = true)), Drawn.LINES, format = { millis(it.toLong()) }) }
    if (answers > 0) Card { TimeChart("Answers each $unit", dates, listOf(Series("From the indexer", inks[0], i.days.map { it.queries.toDouble() }), Series("From the cache", inks[1], i.days.map { it.cacheHits.toDouble() }))) }
    if (i.days.any { it.failed > 0 }) Card { TimeChart("Failures each $unit", dates, listOf(Series("Failed searches", inks[3], i.days.map { it.failed.toDouble() }))) }
    if (view.hours == null) DailyUse(i.id, view.days)
    if (i.byKind.isNotEmpty()) Card(spacing = 4.dp, title = "Kinds of calls") { for (k in i.byKind) Lines(callKinds.of(k.kind), "${number(k.ok)} worked, ${number(k.failed)} failed", "${time(k.latency.avgMs)} on average, half within ${time(k.latency.p50Ms)}, 95% within ${time(k.latency.p95Ms)}") }
    if (i.errors.isNotEmpty()) Card(title = "Why calls failed") { Shares(i.errors.map { Triple(failures.of(it.code), it.count.toDouble(), count(it.count, "call")) }) }
}

/** Each day against the limits that count by the day. */
@Composable
private fun DailyUse(id: Long, days: Int) {
    var open by remember { mutableStateOf(false) }
    Card(spacing = 4.dp) {
        NavRow("Day by day", "Against the limits set here", Icons.Calendar, arrow = false, trailing = { Pic(if (open) Icons.Up else Icons.Down, look.muted, 18.dp) }) { open = !open }
        if (!open) return@Card
        val ix = rememberLoaded<IndexerOut>("indexer $id", Topic.SETUP) { get("indexers/$id") }.value
        Await(rememberLoaded<UsageOut>("usage $id $days") { get("indexers/$id/usage", "days" to days) }) { u ->
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                fun of(n: Long, most: Long?, unit: String?) = number(n) + if (most != null && unit == "day") " of ${number(most)}${if (n >= most) ", the limit" else ""}" else ""
                if (u.days.isEmpty()) Muted("Nothing used this indexer in this time.")
                for (d in u.days.reversed()) Fact(day(d.dayStart), parts("${of(d.queries, u.queriesPerDay, ix?.queriesUnit)} searches", "${of(d.grabs, u.grabsPerDay, ix?.grabsUnit)} downloads", "${number(d.cacheHits)} from the cache", if (d.errors > 0) "${number(d.errors)} failed" else null, if (d.grabIncomplete > 0) "${number(d.grabIncomplete)} incomplete" else null))
            }
        }
    }
}

/** What each indexer alone brought: which account one could do without. */
@Composable
private fun Overlap(days: Int) {
    val loaded = rememberLoaded<OverlapOut>("overlap $days") { get("indexers/overlap", "days" to days) }
    Card(spacing = 8.dp, title = "What each one alone brought") {
        Await(loaded) { o ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (o.since == null) return@Await Muted("No downloads are noted yet. Each release an instance downloads from now on is, with the other indexers that offered it.")
                val idle = o.indexers.filter { it.enabled && it.grabs == 0L }.map { it.name }
                val twice = o.indexers.filter { it.grabs > 0 && it.onlyHere == 0L && it.unknown == 0L }.map { it.name }
                if (idle.isNotEmpty()) Text("Nothing was downloaded from ${idle.joinToString(", ")}.")
                if (twice.isNotEmpty()) Text("Everything downloaded from ${twice.joinToString(", ")} was at another indexer too.")
                for (i in o.indexers.filter { it.grabs > 0 }) Lines(i.name, parts(count(i.grabs, "download"), "${number(i.onlyHere)} only here", "${number(i.elsewhere)} elsewhere too", if (i.unknown > 0) "${number(i.unknown)} not known" else null, if (i.fixed > 0) "${number(i.fixed)} fixed something, ${number(i.fixedOnlyHere)} only here" else null), i.with.takeIf { it.isNotEmpty() }?.joinToString(", ", "Also at ") { "${it.name ?: "a deleted indexer"} (${number(it.grabs)})" })
                Muted("Only here means that no stored answer of another indexer has a release of that name. One that names releases in its own way looks like the only one, so take it as a hint.${if (o.since > System.currentTimeMillis() / 1000 - (days - 1) * 86_400L) " Noted since ${day(o.since)}." else ""}")
            }
        }
    }
}

// ---- how requests were answered ----

@Serializable private data class AnswersView(val hours: Int = 24, val instance: Long? = null, val indexer: Long? = null)

@Composable
fun AnswerStatsPage() {
    val shell = shell
    var view by rememberDraft { AnswersView() }
    val loaded = rememberLoaded<AnswersOut>("answers $view") { get("indexers/answers", "hours" to view.hours, "instance" to view.instance, "indexer" to view.indexer) }
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty()
    SubPage("Answer statistics") {
        ChipLine(inset = 0.dp) {
            PickChip("Period", listOf(24 to "24 hours", 72 to "3 days", 168 to "7 days", 720 to "30 days"), view.hours, 24) { view = view.copy(hours = it) }
            InstanceChip(view.instance) { view = view.copy(instance = it) }
            PickChip("Indexer", listOf<Pair<Long?, String>>(null to "Every indexer") + indexers.map { it.id to it.name }, view.indexer, null) { view = view.copy(indexer = it) }
        }
        Await(loaded) { a ->
            val t = a.totals
            if (t.answers == 0L) return@Await Empty(Icons.Chart, "No answers in this time", "They are counted once an instance searches through Predatarr.", "Index sync") { shell.go(Page.IndexSync) }
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Card {
                    Tile("Answers", number(t.answers), "About ${number(t.answers / view.hours)} an hour.")
                    Tile("From the cache", part(t.hits, t.answers), "${number(t.hits)} of ${number(t.answers)}" + if (t.coalesced > 0) ", and ${number(t.coalesced)} more shared a call." else ".")
                    Tile("Answered in", time(t.latency.avgMs), "Half within ${time(t.latency.p50Ms)}, 95% within ${time(t.latency.p95Ms)}.")
                    Tile("From the cache in", time(t.cachedLatency.avgMs), if (t.misses + t.coalesced > 0) "Waiting for the indexer took ${time(t.upstreamLatency.avgMs)}." else "None waited for an indexer.")
                    Tile("Errors and older copies", part(t.errors + t.stale, t.answers), "${count(t.errors, "error")}, ${count(t.stale, "older copy", "older copies")}.")
                    Tile("Releases sent", number(t.releases), "${number(t.filtered)} removed by the filter, ${count(t.extras, "more search", "more searches")} by other titles.")
                }
                val dates = a.series.map { it.date }
                Card { TimeChart("Answers each hour", dates, listOf(Series("From the cache", inks[0], a.series.map { it.hits.toDouble() }), Series("From the indexer", inks[1], a.series.map { (it.misses + it.coalesced).toDouble() }), Series("Older copy", inks[2], a.series.map { it.stale.toDouble() }), Series("Errors", inks[3], a.series.map { it.errors.toDouble() }))) }
                Card { TimeChart("Time to answer, each hour", dates, listOf(Series("From the cache", inks[0], a.series.map { it.cachedAvgMs?.toDouble() }), Series("From the indexer", inks[1], a.series.map { it.upstreamAvgMs?.toDouble() }, dashed = true), Series("95% of all within", inks[2], a.series.map { it.p95Ms?.toDouble() }, dashed = true)), Drawn.LINES, format = { millis(it.toLong()) }) }
                Card(title = "Where answers came from") { Shares(a.byOrigin.map { Triple(answered.of(it.origin), it.answers.toDouble(), "${number(it.answers)}, in ${time(it.latency.avgMs)}") }) }
                Card(spacing = 4.dp, title = "Kinds of requests") { for (k in a.byKind) Lines(callKinds.of(k.kind), "${count(k.answers, "answer")}, ${part(k.hits, k.answers)} from the cache, in ${time(k.latency.avgMs)}") }
                if (view.instance == null && a.byInstance.isNotEmpty()) Card(spacing = 0.dp, title = "Each instance") { for (g in a.byInstance) NavRow(g.name, g.said(), Icons.Server) { view = view.copy(instance = g.id) } }
                if (view.indexer == null && a.byIndexer.isNotEmpty()) Card(spacing = 0.dp, title = "Each indexer") { for (g in a.byIndexer) NavRow(g.name, g.said(), Icons.Rss) { view = view.copy(indexer = g.id) } }
                Muted("Hours are UTC. Requests that were refused, with a wrong key for example, are not counted.", Modifier.padding(horizontal = 6.dp))
            }
        }
    }
}

private fun AnswerGroupOut.said() = parts(count(answers, "answer"), "${part(hits, answers)} from the cache", "in ${time(latency.avgMs)}", if (errors > 0) count(errors, "error") else null, count(releases, "release"), if (filtered > 0) "${number(filtered)} filtered out" else null)
