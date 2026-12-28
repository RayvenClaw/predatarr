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
import java.time.LocalDate
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull

// The release filter: what it removed for each instance, why it was not sure, and what it would say of a name.

private val modes = mapOf("off" to ("Off" to Mood.QUIET), "log" to ("Only recording" to Mood.WARN), "on" to ("Removing" to Mood.GOOD))
private val routes = mapOf(
    "quality_unparsed" to "The quality in the name could not be read", "quality_not_listed" to "The quality is not in a profile", "score" to "The score depends on a format that could not be decided", "upgrade_release_quality" to "Whether the quality is an upgrade",
    "upgrade_file_quality" to "The quality of the file on disk", "upgrade_revision" to "The revision of the file on disk", "upgrade_score" to "Whether the score is an upgrade", "size_runtime" to "The size, as the length of the item is not known",
    "size_quality_not_listed" to "The size, as the instance lists none for the quality", "release_profile_indexer" to "A release profile for one indexer, as the one asking is not known", "release_profile_word" to "A word of a release profile that could not be decided", "no_profiles" to "No profile could judge it",
)
private val scopes = mapOf(
    "rss" to "RSS", "rss_item" to "RSS, by the item named", "text_search" to "Searches by text", "id_not_in_library" to "Ids not in the library", "item_without_profile" to "Items without a known profile", "season_search" to "Searches for a season", "item_without_file" to "Items without a usable file", "item_with_file" to "Items with a file",
)
private val unread = mapOf(
    "versions_differ" to "Versions of Radarr and Sonarr read the name differently", "no_source_no_resolution" to "The name gives no quality that is known", "too_long" to "The name is too long", "control_character" to "The name has a control character",
    "odd_character" to "The name has a character programs read differently", "reversed" to "The name is written backwards",
)
private val tongues = mapOf(
    "multi_setting_unknown" to "It is not known what MULTi means at the indexer", "old_version" to "This version of Radarr or Sonarr reads fewer languages", "no_text" to "The name says nothing about languages", "readings_disagree" to "The name can be read two ways",
    "movie_name_language" to "A word of the title reads as a language", "episode_titles_unknown" to "The episode titles are not known", "episode_title_language" to "An episode title reads as a language", "no_item" to "No library item to compare with", "original_unknown" to "The original language is not known",
)

@Composable
fun ReleaseFilterPage() = SubPage("Release filter") {
    var days by rememberDraft { 30 }
    val shell = shell
    val instances = rememberInstances()
    Muted("Releases an instance would refuse anyway are removed before they reach it. Only those Predatarr is sure about are.")
    if (instances.isEmpty()) Empty(Icons.Filter, "No instances yet", "Add a Radarr or Sonarr first.", "To the instances") { shell.go(Page.Instances) }
    else Segments(listOf("7 days", "30 days", "90 days"), listOf(7, 30, 90).indexOf(days)) { days = listOf(7, 30, 90)[it] }
    for (one in instances) FilterCard(one, days)
}

@Composable
private fun FilterCard(one: Instance, days: Int) {
    val shell = shell
    val now = now
    val loaded = rememberLoaded<FilterReport>("filter ${one.id} $days", Topic.SETUP) { get("instances/${one.id}/release-filter", "days" to days) }
    var lately by remember { mutableStateOf(false) }
    var why by remember { mutableStateOf(false) }
    var rules by remember { mutableStateOf(false) }
    var trying by remember { mutableStateOf(false) }
    Card {
        Row(verticalAlignment = Alignment.CenterVertically) { Text(one.name, Modifier.weight(1f), style = Type.title); modes[loaded.value?.mode]?.let { (text, mood) -> MoodTag(text, mood) } }
        Await(loaded) { r ->
            if (r.mode == "off") return@Await NavRow("Every release reaches it", "Switch the filter on in its settings. It begins by only recording.", Icons.Sliders) { shell.go(Page.InstanceSettings(one.id)) }
            val by = r.days.associateBy { it.day }
            val all = (0 until days).map { r.today - days + 1 + it }
            val judged = all.sumOf { by[it]?.judged ?: 0 }
            val removed = all.sumOf { by[it]?.removed ?: 0 }
            val recording = r.mode == "log"
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Tile("Judged", number(judged), "In the last $days days.")
                Tile(if (recording) "Would be removed" else "Removed", number(removed), if (judged > 0) "${share(removed.toDouble() / judged)} of them." else null)
                Tile("Kept, not sure", number(all.sumOf { by[it]?.keptUnknown ?: 0 }), "Something about them could not be judged for certain.")
                fun line(name: String, at: Int, of: (FilterDay) -> Long) = name to { ink: List<androidx.compose.ui.graphics.Color> -> Series(name, ink[at], all.map { d -> (by[d]?.let(of) ?: 0).toDouble() }) }
                val ink = inks
                if (judged > 0) TimeChart(
                    if (recording) "Would be removed, each day" else "Removed, each day", all.map { LocalDate.ofEpochDay(it).toString() },
                    listOf(line(RULES.of("quality_not_allowed"), 0) { it.qualityNotAllowed }, line(RULES.of("below_min_format_score"), 1) { it.belowMinFormatScore }, line(RULES.of("not_an_upgrade"), 2) { it.notAnUpgrade }, line(RULES.of("size_limit"), 3) { it.sizeLimit }, line(RULES.of("release_profile"), 4) { it.releaseProfile }).map { it.second(ink) },
                )
                r.engine?.let { e ->
                    Muted(listOfNotNull(
                        "It judges with ${count(e.profilesInUse, "quality profile")} of ${number(e.profiles)}, and ${count(e.formats, "custom format")}.", if (r.upgrades) "What is no upgrade of the file is removed too." else "Upgrades are not judged.",
                        "No quality profile is known yet: nothing is removed until the next sync.".takeIf { e.profilesInUse == 0L }, e.unsupported.takeIf { it.isNotEmpty() }?.joinToString(", ", "Never judged, so they count as not sure: ", ".") { "${it.implementation.removeSuffix("Specification")} (${it.count})" },
                        e.broken.takeIf { it.isNotEmpty() }?.joinToString(", ", "Patterns that cannot run are in: ", "."), "${count(e.runawayPatterns, "pattern")} took too long, and wait for the next sync.".takeIf { e.runawayPatterns > 0 },
                    ).joinToString(" "))
                } ?: Muted("The filter is being rebuilt after a change. This takes a moment.")
                Column {
                    if (r.recent.isNotEmpty()) NavRow(if (recording) "What it would have removed" else "What it removed", "The last ${number(r.recent.size)}", Icons.List) { lately = true }
                    NavRow("Try a release", "What it says of a name, and why", Icons.Question) { trying = true }
                    NavRow("Why releases stay unsure", "What could not be decided", Icons.Info) { why = true }
                    NavRow("What it judges with", "Quality profiles, formats and limits", Icons.Shield) { rules = true }
                }
            }
        }
    }
    BottomSheet(loaded.value.takeIf { lately }, { "Lately" }, { lately = false }) { r ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(10.dp)) { for (x in r.recent) Lines(x.title, parts(RULES.of(x.rule), ago(x.at, now)), "Only recorded: judged by the item it names.".takeIf { x.would && r.mode == "on" }) }
    }
    BottomSheet(one.takeIf { trying }, { "Try a release" }, { trying = false }) { TrySheet(it.id, loaded.value?.mode == "log") }
    BottomSheet(one.takeIf { why }, { "Why releases stay unsure" }, { why = false }) { UnsureSheet(it.id) }
    BottomSheet(one.takeIf { rules }, { "What it judges with" }, { rules = false }) { RulesSheet(it.id) }
}

@Composable
private fun TrySheet(id: Long, recording: Boolean) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val shell = shell
    val indexers = rememberLoaded<List<IndexerOut>>("indexers", Topic.SETUP) { get("indexers") }.value.orEmpty()
    var title by remember { mutableStateOf("") }
    var gb by remember { mutableStateOf<Double?>(null) }
    var indexer by remember { mutableStateOf<Long?>(null) }
    var query by remember { mutableStateOf("") }
    var said by remember(title, gb, indexer, query) { mutableStateOf<Explanation?>(null) }
    Field(title, { title = it }, "Name of the release")
    NumberField(gb, "Size in GB", whole = false, empty = "Not said") { gb = it }
    Pick("Indexer", listOf<Pair<Long?, String>>(null to "None in particular") + indexers.map { it.id to it.name }, indexer, hint = "Its kind and what MULTi means there count.") { indexer = it }
    Field(query, { query = it }, "Search it came from", placeholder = "t=tvsearch&tvdbid=1&season=1&ep=2", hint = "As the request log has it. Empty judges it as a new release.", last = true)
    Button("Judge it", Modifier.fillMaxWidth(), Icons.Check, primary = true, enabled = title.isNotBlank() && !shell.busy) {
        if (title.trim().toByteArray().size > 512) shell.say("The name is too long.")
        else shell.run { said = shell.api.get("instances/$id/release-filter/explain", "title" to title.trim(), "size" to gb?.let { (it * (1L shl 30)).toLong() }, "indexer" to indexer, "query" to query.trim()) }
    }
    said?.let { e ->
        val only = recording || e.recorded
        val gone = e.verdict == "remove"
        Notice(parts(e.rule?.let { RULES.of(it) }, "Judged by the item it names. This instance only records that, so the release stays.".takeIf { e.recorded }), if (gone) Icons.Close else Icons.Check, danger = gone && !only, title = if (gone) (if (only) "It would be removed" else "It is removed") else if (e.verdict == "keep_unsure") "It is kept, but not for sure" else "It is kept")
        Card(spacing = 2.dp) {
            fun unsure(names: Map<String, String>, code: String?) = if (code != null) "Not sure. ${names.of(code)}." else "Not looked at: no custom format needs it."
            Fact("Quality", e.quality ?: unsure(unread, e.qualityUnparsed))
            FactIf("Group", e.group)
            Fact("Languages", e.languages?.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: unsure(tongues, e.languagesUnknown))
            FactIf("Library item", e.item)
            FactIf("File on disk", e.file?.let { "${it.quality}, score ${number(it.cfScore)}" })
            FactIf("Sizes taken", e.sizeLimit?.let { l -> (if (l.min != null && l.max != null) "${size(l.min)} to ${size(l.max)}" else if (l.min != null) "at least ${size(l.min)}" else "at most ${size(l.max ?: 0)}") + " for " + (if (l.minutesLow == l.minutesHigh) "" else "${number(l.minutesLow)} to ") + "${number(l.minutesHigh)} minutes" })
            FactIf("Largest taken", e.sizeMaximum?.let { size(it) })
            for (w in e.releaseProfiles) Fact(w.name.ifEmpty { "Release profile ${w.id}" }, if (w.ignored.isNotEmpty()) "Holds ${w.ignored.joinToString(", ")}" else if (w.hasRequired == "fail") "Holds none of ${w.required.joinToString(", ")}" else if (w.refuses == "unknown") "Could not tell" else "Takes it")
        }
        for (p in e.profiles) Card(spacing = 2.dp, title = p.name) {
            Fact("Answer", p.rule?.let { RULES.of(it) } ?: if (p.unsure) "Not sure: ${p.doubts.joinToString(", ") { routes.of(it) }}" else "Takes it")
            Fact("Quality", mapOf("allowed" to "Allowed", "not_allowed" to "Not allowed", "not_listed" to "Not listed", "unknown" to "Could not tell").of(p.quality))
            Fact("Score", (if (p.scoreLow == p.scoreHigh) number(p.scoreLow) else "${number(p.scoreLow)} to ${number(p.scoreHigh)}") + ", needs ${number(p.minFormatScore)}")
            for (f in p.formats.filter { it.matched != "fail" }) Muted("${f.name} (${if (f.score > 0) "+" else ""}${f.score})${if (f.matched == "unknown") ", could not tell" else ""}")
        }
    }
}

@Composable
private fun UnsureSheet(id: Long) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    val now = now
    val none = "Nothing was judged since Predatarr started. These counts begin again with every start."
    val loaded = rememberLoaded<FilterDiagReport>("unsure $id") { try { get<FilterDiagReport>("instances/$id/release-filter/diagnostics", "recent" to 10) } catch (e: Refused) { if (e.status == 404) FilterDiagReport() else throw e } }
    var key by remember { mutableStateOf("") }
    Await(loaded) { d ->
        if (d.scopes.isEmpty()) return@Await Muted(none)
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Muted("${count(d.unsure, "release")} of ${number(d.scopes.values.sumOf { it.judged })} kept since ${ago(d.since, now)}, because something about them could not be judged for sure.")
            Card(spacing = 4.dp, title = "Kinds of searches") { for ((scope, t) in d.scopes) Lines(scopes.of(scope), "${number(t.judged)} judged, ${number(t.removed)} removed, ${number(t.keptSure)} kept for sure, ${number(t.keptUnsure)} kept unsure") }
            val alone = d.only.associate { it.key to it.count }
            Counts("What could not be decided", d.routes) { k -> routes.of(k) + (alone[k]?.takeIf { it > 0 }?.let { ", the only doubt for ${number(it)}" } ?: "") }
            Counts("Why the quality was not read", d.qualityUnparsed) { unread.of(it) }
            Counts("Qualities no profile lists", d.qualityNotListed) { it }
            Counts("Why the languages were not known", d.languagesUnknown) { tongues.of(it) }
            Counts("Why the upgrade was not decided", d.upgrade) { routes.of(it) }
            Counts("Profiles that could not decide", d.profiles.map { FilterDiagCount(it.unsure, it.name ?: "${it.id}") }) { it }
            if (d.formats.isNotEmpty()) Card(spacing = 4.dp, title = "Custom formats left open") { for (f in d.formats) Lines(f.name.ifEmpty { "${f.id}" }, "${number(f.unknown)} times, the only doubt for ${number(f.only)}", f.conditions.take(3).joinToString("; ") { "${it.key} (${number(it.count)})" }) }
            fun said(k: String): String { val rest = k.substringAfter(':'); return when (k.substringBefore(':')) { "route" -> routes.of(rest); "format" -> "Format ${d.formats.firstOrNull { "${it.id}" == rest }?.name ?: rest}"; "quality" -> "Quality not read: ${unread.of(rest)}"; "not_listed" -> "Not in a profile: $rest"; "languages" -> "Languages: ${tongues.of(rest)}"; else -> k } }
            if (d.sampleKeys.isNotEmpty()) {
                Pick("Examples of", listOf("" to "Choose a reason") + d.sampleKeys.map { it.key to "${said(it.key)} (${number(it.count)})" }, key) { key = it }
                if (key.isNotEmpty()) Await(rememberLoaded<FilterDiagReport>("unsure $id $key") { get("instances/$id/release-filter/diagnostics", "recent" to 10, "samples" to key) }) { Samples(it.samples[key].orEmpty()) }
            }
            if (d.recent.isNotEmpty()) { Label("The last kept unsure"); Samples(d.recent) }
        }
    }
}

@Composable
private fun Counts(title: String, rows: List<FilterDiagCount>, text: (String) -> String) { if (rows.isNotEmpty()) Card(title = title) { Shares(rows.map { Triple(text(it.key), it.count.toDouble(), number(it.count)) }) } }

@Composable
private fun Samples(rows: List<FilterDiagSample>) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    val now = now
    if (rows.isEmpty()) Muted("There is no release to show.")
    for (x in rows) Card(spacing = 2.dp) {
        Text(x.title)
        Muted(parts(ago(x.at, now), scopes.of(x.scope), x.quality ?: "quality not read", x.group, x.languages?.joinToString(", ")?.ifEmpty { null } ?: x.languagesUnknown?.let { tongues.of(it).replaceFirstChar(Char::lowercase) }, x.item))
        for (p in x.profiles) Muted("${p.name}: score ${number(p.scoreLow)}${if (p.scoreHigh != p.scoreLow) " to ${number(p.scoreHigh)}" else ""}, needs ${number(p.minFormatScore)}" + (if (p.doubts.isNotEmpty()) "; not sure: ${p.doubts.joinToString("; ") { routes.of(it) }}" else "") + p.formats.joinToString("") { "; ${it.name} (${it.score}): ${it.unknown.joinToString(", ")}" })
    }
}

private operator fun JsonElement.get(key: String): JsonElement = (this as? JsonObject)?.get(key) ?: JsonNull
private val JsonElement.long get() = (this as? JsonPrimitive)?.longOrNull
private val JsonElement.text get() = (this as? JsonPrimitive)?.contentOrNull.orEmpty()
private val JsonElement.all get() = (this as? JsonArray).orEmpty()

@Composable
private fun RulesSheet(id: Long) = Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
    Await(rememberLoaded<FilterRules>("filter rules $id") { get("instances/$id/release-filter/rules") }) { r ->
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (r.profiles.isEmpty()) Muted("No quality profile is known yet.")
            else Card(spacing = 6.dp, title = "Quality profiles") {
                for (p in r.profiles) Lines(p["name"].text, parts(if (p["id"].long in r.inUse) "used" else "not used", if ((p["upgradeAllowed"] as? JsonPrimitive)?.booleanOrNull == true) "upgrades allowed" else "no upgrades"), "Score of at least ${number(p["minFormatScore"].long ?: 0)}, upgrades until ${number(p["cutoffFormatScore"].long ?: 0)}, ${count(p["formatItems"].all.count { (it["score"].long ?: 0) != 0L }, "format")} scored")
            }
            if (r.formats.isNotEmpty()) Card(title = "Custom formats") { Muted(r.formats.joinToString(", ") { "${it["name"].text} (${count(it["specifications"].all.size, "condition")})" }) }
            Card(spacing = 4.dp, title = "Limits") {
                val sizes = r.limits["sizes"] as? JsonArray
                Muted(if (sizes == null) "The size limits are not read yet." else "Size limits for ${count(sizes.count { (it["min"].long ?: 0) > 0 || (it["max"].long ?: 0) > 0 || it["max"].text.isNotEmpty() && it["max"].text != "0" }, "quality", "qualities")}.")
                r.limits["maximum_size"].long?.takeIf { it > 0 }?.let { Muted("No release over ${size(it shl 20)}.") }
                val words = r.limits["release_profiles"] as? JsonArray
                Muted(if (words == null) "The release profiles are not read yet." else "${count(words.size, "release profile")}${if (words.isNotEmpty()) words.joinToString(", ", ": ") { it["name"].text.ifEmpty { "${it["id"].long}" } } else ""}.")
            }
        }
    }
}
