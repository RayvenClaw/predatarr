package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.Unreachable
import at.linuxio.predatarr.data.gen.*
import at.linuxio.predatarr.data.whole
import at.linuxio.predatarr.data.wire
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

// Targets: what a file must have, and what the hunt does about it.

private const val PRESET = "predatarr-target-preset"
private val pretty = Json(whole) { prettyPrint = true }

private fun rule(any: List<String>?, all: List<String>?) = (all?.takeIf { it.isNotEmpty() } ?: any.orEmpty()).joinToString(if (all.isNullOrEmpty()) " or " else " and ") { wanted(it) }

/** "Audio German or English, subtitles English". */
private fun Alternative.said() = listOfNotNull(audio?.let { "audio ${rule(it.anyOf, it.allOf)}" }, subtitles?.let { "subtitles ${rule(it.anyOf, it.allOf)}" }).joinToString(", ").upper()

@Composable
fun TargetsPage() {
    val shell = shell
    val now = now
    val targets = rememberLoaded<List<TargetOut>>("targets", Topic.SETUP) { get("targets") }
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    val save = rememberTextSaver()
    var file by remember { mutableStateOf<PresetFile?>(null) }
    var result by remember { mutableStateOf<ImportOut?>(null) }
    var chosen by remember { mutableStateOf<TargetOut?>(null) }
    val choose = rememberChooser("application/json", "text/plain", "application/octet-stream", most = 64 * 1024) { file = preset(it.bytes.decodeToString()); result = null }
    fun export(one: TargetOut?) = shell.run {
        val out: PresetFile = shell.api.get("targets/export", "ids" to one?.id)
        save(if (one == null) "predatarr-presets.json" else "predatarr-preset-${one.name.replace(Regex("[^A-Za-z0-9]+"), "-").trim('-').take(48).ifEmpty { "target" }}.json", pretty.encodeToString(PresetFile.serializer(), out))
    }
    SubPage("Targets", { IconButton(Icons.Upload, "Import a preset", onClick = choose); IconButton(Icons.Plus, "New target") { shell.go(Page.OneTarget()) } }) {
        Await(targets) { all ->
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (all.isEmpty()) Empty(Icons.Aim, "No targets yet", "A target says what a file must have: the languages of its audio and subtitles, and its quality.", "New target") { shell.go(Page.OneTarget()) }
                for (t in all) Card(spacing = 6.dp, onClick = { chosen = t }) {
                    Text(t.name, style = Type.row)
                    if (t.definition.accept.isEmpty()) Muted("Any language")
                    for ((at, one) in t.definition.accept.withIndex()) Muted(if (at == 0) one.said() else "or ${one.said().replaceFirstChar(Char::lowercase)}")
                    Muted(parts(t.definition.quality?.minResolution?.let { "at least ${it}p" }, "cutoff of the profile".takeIf { t.definition.quality?.useArrCutoff == true }, t.definition.upgradeUntil?.let { if (it == 1L) "hunts until choice 1" else "hunts until one of choices 1 to $it" }).upper())
                    if (t.usedBy.isEmpty()) Tag("Unused") else Muted("Used by ${t.usedBy.joinToString(", ") { id -> instances.firstOrNull { it.id == id }?.name ?: "instance $id" }}, changed ${ago(t.updatedAt, now)}")
                }
                if (all.size in 1..20) TextButton("Export all as a preset") { export(null) }
            }
        }
    }
    DeedSheet(chosen?.name, { chosen = null }, chosen?.let { t ->
        listOf(
            Deed(Icons.Pencil, "Change") { shell.go(Page.OneTarget(t.id)) },
            Deed(Icons.Hunt, "Show its findings") { shell.findings = FindingsView(target = t.id); shell.go(Page.Findings) },
            Deed(Icons.Copy, "New one like it") { shell.go(Page.OneTarget(copy = t.id)) },
            Deed(Icons.Download, "Export as a preset", "To pass on: it holds no instance and no key") { export(t) },
        )
    }.orEmpty())
    BottomSheet(file, { "Import targets" }, { file = null }) { f ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            val done = result
            if (done == null) {
                Muted("A name that is taken gets a free one beside it, and none is given to an instance.")
                for (t in f.targets) Fact(t.name, count(t.accept.size, "choice"))
                Button("Import ${count(f.targets.size, "target")}", Modifier.fillMaxWidth(), Icons.Upload, primary = true, enabled = !shell.busy) {
                    shell.run { result = shell.api.send<PresetFile, ImportOut>("POST", "targets/import", f); shell.app.live.bump(Topic.SETUP) }
                }
            } else {
                Text(if (done.imported) "Imported. Give them to an instance on its page." else "Nothing was imported: these entries need fixing in the file.", style = Type.muted)
                for (t in done.targets) Fact(t.savedAs ?: t.name, t.error ?: t.savedAs?.let { "The name “${t.name}” was taken" } ?: "Fine")
                Button("Done", Modifier.fillMaxWidth(), primary = true) { file = null }
            }
        }
    }
}

/** What a file of targets holds, or why it is none. */
internal fun preset(text: String): PresetFile {
    val file = try { wire.decodeFromString<PresetFile>(text) } catch (_: SerializationException) { throw Unreachable("This is no preset of targets. Choose a file exported from predatarr.") }
    if (file.format != PRESET) throw Unreachable("This is no preset of targets.")
    if (file.version != 1L) throw Unreachable("This preset was made by another version of predatarr and cannot be read.")
    if (file.targets.size !in 1..20) throw Unreachable("A preset holds 1 to 20 targets.")
    return file
}

private val fresh = TargetDef(
    accept = listOf(Alternative(AudioRule(anyOf = listOf("eng")))), name = "", quality = QualityRule(useArrCutoff = true, rejectLowSources = true), undeterminedAudio = "unknown", undeterminedSubtitles = "fail",
)

/** What of [def] the server would refuse, in words: for the whole of it, and by choice. */
internal fun faults(def: TargetDef): Pair<String?, List<String?>> = when {
    def.name.isBlank() -> "Enter a name."
    def.name.trim().codePointCount(0, def.name.trim().length) > 64 -> "The name has at most 64 characters."
    (def.quality?.minCfScore ?: 0) !in -1_000_000..1_000_000 -> "The score is from -1,000,000 to 1,000,000."
    def.accept.size > 8 -> "A target takes at most 8 choices."
    else -> null
} to def.accept.map { a ->
    val audio = a.audio?.let { it.allOf ?: it.anyOf.orEmpty() }
    val subtitles = a.subtitles?.let { it.allOf ?: it.anyOf.orEmpty() }
    if (audio == null && subtitles == null) "Ask for audio, for subtitles, or for both."
    else listOfNotNull("audio".takeIf { audio?.size == 0 }, "subtitle".takeIf { subtitles?.size == 0 }).takeIf { it.isNotEmpty() }?.let { "Pick at least one ${it.joinToString(" and one ")} language." }
}

/** With nothing in it that is only there because of an earlier choice. */
private fun TargetDef.tidy() = copy(name = name.trim(), upgradeUntil = upgradeUntil?.takeIf { it in 1 until accept.size }, hunt = hunt?.takeIf { it != HuntOverrides() })

@Composable
fun TargetPage(id: Long?, copy: Long?) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val from = id ?: copy
    if (from == null) TargetForm(null, fresh)
    else {
        val loaded = rememberLoaded<TargetOut>("target $from") { get("targets/$from") }
        if (loaded.value == null) { TopBar("Target", { shell.back() }); Await(loaded) { } }
        else loaded.value?.let { t -> TargetForm(t.takeIf { id != null }, if (id != null) t.definition else t.definition.copy(name = "${t.name} 2".take(64))) }
    }
}

@Composable
private fun ColumnScope.TargetForm(target: TargetOut?, start: TargetDef) {
    val shell = shell
    val spot = spot
    var saved by rememberDraft { start.tidy() }
    var def by rememberDraft { start }
    val (fault, wrong) = faults(def)
    var tried by remember { mutableStateOf(false) }
    val dirty = target == null || def.tidy() != saved
    fun quality(next: QualityRule) { def = def.copy(quality = next) }
    fun hunt(next: HuntOverrides) { def = def.copy(hunt = next) }
    val q = def.quality ?: QualityRule(useArrCutoff = true)
    val h = def.hunt ?: HuntOverrides()
    TopBar(target?.name ?: "New target", { shell.back() }) {
        if (target != null) IconButton(Icons.Trash, "Delete") {
            if (target.usedBy.isNotEmpty()) shell.say("An instance uses this target. Choose another one there first.")
            else shell.question = Question("Delete “${target.name}”?", "No instance uses it, so no finding changes. This cannot be undone.", "Delete", danger = true) {
                shell.run { shell.api.delete("targets/${target.id}"); shell.app.live.bump(Topic.SETUP); shell.leave(spot) }
            }
        }
    }
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
        Field(def.name, { def = def.copy(name = it) }, "Name", placeholder = "English household", error = if (tried && def.name.isBlank()) "Enter a name." else null, last = true)
        Muted("A file meets the target if any of these choices is met.", Modifier.padding(horizontal = 6.dp))
        val until = def.upgradeUntil?.takeIf { it in 1 until def.accept.size }
        for ((at, one) in def.accept.withIndex()) key(at) {
            Choices(at, def.accept.size, one, wrong[at].takeIf { tried || one != Alternative(AudioRule(anyOf = emptyList())) }, until?.let { at < it }, { def = def.copy(accept = def.accept.toMutableList().apply { this[at] = it }) }, { by ->
                def = def.copy(accept = def.accept.toMutableList().apply { add(at + by, removeAt(at)) })
            }) { def = def.copy(accept = def.accept.filterIndexed { i, _ -> i != at }) }
        }
        if (def.accept.isEmpty()) Note("Files in any language meet the target. Only the quality is judged, which fits music and books.")
        if (def.accept.size < 8) Button(if (def.accept.isEmpty()) "Ask for a language" else "Add another choice", Modifier.fillMaxWidth(), Icons.Plus) { def = def.copy(accept = def.accept + Alternative(AudioRule(anyOf = emptyList()))) }
        if (def.accept.size > 1) Pick(
            "Hunt until", listOf<Pair<Long?, String>>(null to "Any choice is met") + (1L until def.accept.size).map { it to if (it == 1L) "Choice 1 is met" else "One of choices 1 to $it is met" }, until,
            hint = "A file that meets only a later choice is kept, and the hunt keeps searching.",
        ) { def = def.copy(upgradeUntil = it) }
        Card(title = "Quality") {
            Pick("At least", listOf<Pair<Long?, String>>(null to "Any resolution") + listOf(480L, 576L, 720L, 1080L, 2160L).map { it to "${it}p" }, q.minResolution) { quality(q.copy(minResolution = it)) }
            NumberField(q.minCfScore, "Custom format score of at least", hint = "What the instance gives the file.", least = -1_000_000, most = 1_000_000, empty = "No minimum") { quality(q.copy(minCfScore = it)) }
            Toggle("The cutoff of the quality profile", q.useArrCutoff == true, hint = "Below target while the instance says it is not met.") { quality(q.copy(useArrCutoff = it)) }
            Toggle("The cutoff score of the profile", q.meetsCutoffScore == true, hint = "Below target while the score of the file is under it.") { quality(q.copy(meetsCutoffScore = it)) }
            Toggle("No CAM, telesync or screener", q.rejectLowSources == true, hint = "Nor telecine and workprint.") { quality(q.copy(rejectLowSources = it)) }
        }
        Card(title = "When a file does not say") {
            Pick("Audio without a language", listOf("unknown" to "Report as “Can't tell”", "assume_original" to "Take it for the original language", "fail" to "Below target"), def.undeterminedAudio ?: "unknown", hint = "When the name of the release does not help either.") { def = def.copy(undeterminedAudio = it) }
            Pick("Unclear subtitles", listOf("fail" to "Count as missing", "unknown" to "Report as “Can't tell”"), def.undeterminedSubtitles ?: "unknown", hint = "A track without a language, or external files that are not read yet.") { def = def.copy(undeterminedSubtitles = it) }
        }
        Card(title = "Hunting for this target") {
            Muted("Each takes the place of the instance's own setting.")
            val three = listOf<Pair<Boolean?, String>>(null to "As the instance", true to "Yes", false to "No")
            Pick("Search for missing files", three, h.huntMissing) { hunt(h.copy(huntMissing = it)) }
            Pick("Search for better quality", three, h.huntQuality) { hunt(h.copy(huntQuality = it)) }
            Pick("Search for the wanted audio", three, h.huntAudio) { hunt(h.copy(huntAudio = it)) }
            Pick("Only subtitles missing", listOf(null to "As the instance", "report" to "Only report", "search" to "Search, which downloads the file again", "bazarr" to "Ask Bazarr for the subtitle"), h.subtitleFix) { hunt(h.copy(subtitleFix = it)) }
        }
        Preview(def, wrong.all { it == null }, target?.id)
    }
    SaveBar(dirty, if (target == null) "Create the target" else "Save") {
        tried = true
        if (fault != null || wrong.any { it != null }) return@SaveBar shell.say(fault ?: "A choice needs a language.")
        shell.run {
            val body = def.tidy()
            val out: TargetOut = shell.api.send(if (target == null) "POST" else "PUT", if (target == null) "targets" else "targets/${target.id}", body)
            shell.app.live.bump(Topic.SETUP, Topic.ITEMS)
            saved = body
            def = body
            shell.say("“${out.name}” is saved.")
            if (target == null) shell.leave(spot)
        }
    }
}

@Composable
private fun Choices(at: Int, all: Int, one: Alternative, wrong: String?, goal: Boolean?, onChange: (Alternative) -> Unit, onMove: (Int) -> Unit, onRemove: () -> Unit) = Card(title = "Choice ${at + 1}") {
    if (goal != null) Muted(if (goal) "The goal: a file that meets it ends the hunt." else "A fallback: a file that meets only this one is kept, and the hunt goes on.")
    Toggle("Audio", one.audio != null) { onChange(one.copy(audio = if (it) AudioRule(anyOf = emptyList()) else null)) }
    one.audio?.let { rule ->
        Rule("Audio", rule.anyOf, rule.allOf) { any, every -> onChange(one.copy(audio = AudioRule(every, any))) }
    }
    Toggle("Subtitles", one.subtitles != null) { onChange(one.copy(subtitles = if (it) SubtitleRule(anyOf = emptyList(), forced = "exclude", sdh = "include", source = "any") else null)) }
    one.subtitles?.let { rule ->
        Rule("Subtitle", rule.anyOf, rule.allOf) { any, every -> onChange(one.copy(subtitles = rule.copy(allOf = every, anyOf = any))) }
        Pick("Where they are", listOf("any" to "Anywhere", "embedded" to "In the file", "external" to "In files beside it"), rule.source ?: "any") { onChange(one.copy(subtitles = rule.copy(source = it))) }
        Pick("Forced subtitles", listOf("exclude" to "Not counted", "include" to "Counted too", "only" to "Only forced ones"), rule.forced ?: "exclude", hint = "They cover only the parts in another language.") { onChange(one.copy(subtitles = rule.copy(forced = it))) }
        Pick("Subtitles for the hard of hearing", listOf("include" to "Counted", "exclude" to "Not counted"), rule.sdh ?: "include", hint = "They also describe sounds.") { onChange(one.copy(subtitles = rule.copy(sdh = it))) }
    }
    if (wrong != null) Text(wrong, color = look.danger, style = Type.tab)
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        if (all > 1) IconButton(Icons.Up, "Move choice ${at + 1} up", enabled = at > 0) { onMove(-1) }
        if (all > 1) IconButton(Icons.Down, "Move choice ${at + 1} down", enabled = at < all - 1) { onMove(1) }
        Spacer(Modifier.weight(1f))
        IconButton(Icons.Trash, "Remove choice ${at + 1}", tint = look.danger, onClick = onRemove)
    }
}

@Composable
private fun Rule(name: String, any: List<String>?, every: List<String>?, onChange: (any: List<String>?, every: List<String>?) -> Unit) {
    val all = every != null
    val now = every ?: any.orEmpty()
    LanguagesField("$name languages", now, original = true, none = "Choose at least one") { if (all) onChange(null, it) else onChange(it, null) }
    if (now.size > 1) Segments(listOf("Any of them", "All of them"), if (all) 1 else 0) { if (it == 1) onChange(null, now) else onChange(now, null) }
}

/** What this target would find, before it is saved. */
@Composable
private fun Preview(def: TargetDef, valid: Boolean, target: Long?) {
    val shell = shell
    val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()
    var instance by remember { mutableStateOf<Long?>(null) }
    var out by remember { mutableStateOf<PreviewOut?>(null) }
    var trouble by remember { mutableStateOf<String?>(null) }
    var all by remember { mutableStateOf(false) }
    val asked = def.tidy().copy(name = "Preview")
    LaunchedEffect(asked, instance, valid) {
        if (!valid) return@LaunchedEffect
        delay(500)
        try { out = shell.api.send<PreviewRequest, PreviewOut>("POST", "targets/preview", PreviewRequest(asked, instance, target)); trouble = null } catch (e: IOException) { if (e is Refused || !shell.noted(e)) trouble = e.message }
    }
    Card(title = "What it finds now") {
        if (instances.size > 1) Pick("Judged against", listOf<Pair<Long?, String>>(null to "Every instance") + instances.map { it.id to it.name }, instance) { instance = it }
        if (!valid) Muted("Choose the languages above to see it.")
        else if (trouble != null) Text(trouble.orEmpty(), color = look.danger, style = Type.muted)
        val p = out
        if (p == null || !valid) return@Card
        p.change?.takeIf { it.items > 0 }?.let { c ->
            Text("What saving changes", style = Type.row)
            if (c.newFindings + c.cleared + c.changed == 0L) Muted("Nothing: ${count(c.items, "item")} with this target ${if (c.items == 1L) "keeps its" else "keep their"} status.")
            else {
                Chips {
                    if (c.newFindings > 0) MoodTag("${number(c.newFindings)} newly need fixing", Mood.BAD)
                    if (c.cleared > 0) MoodTag("${number(c.cleared)} no longer need it", Mood.GOOD)
                    if (c.changed > 0) MoodTag("${number(c.changed)} for another reason", Mood.QUIET)
                }
                if (c.searchesAdded > 0 || c.searchesSaved > 0) Muted("One round of searches: ${listOfNotNull(if (c.searchesAdded > 0) "up to ${number(c.searchesAdded)} more" else null, if (c.searchesSaved > 0) "up to ${number(c.searchesSaved)} fewer" else null).joinToString(", ")}. Your limits still apply.")
                for (x in c.samples.take(if (all) 100 else 3)) Fact(naming(x.title, x.season, x.episode, x.episodeTitle), "${STATUS.of(x.before)}, then ${STATUS.of(x.after).lowercase()}") { shell.go(Page.OneItem(x.itemId)) }
            }
        }
        Text("${count(p.total, "item")} judged", style = Type.row)
        Chips { for (one in p.statuses) MoodTag("${STATUS.of(one.key)} ${number(one.count)}", mood(one.key)); for (one in p.kinds) Tag("${KIND.of(one.key)} ${number(one.count)}") }
        if (p.subsUnclear > 0) Muted("${count(p.subsUnclear, "item")} decided only by unclear subtitle data.")
        for (x in p.samples.take(if (all) 200 else 5)) Fact(naming(x.title, x.season, x.episode, x.episodeTitle), parts(STATUS.of(x.status), x.audio.joinToString(", ", transform = ::language), if (x.subtitles.isEmpty()) null else "subtitles ${x.subtitles.joinToString(", ", transform = ::language)}")) { shell.go(Page.OneItem(x.itemId)) }
        if (p.samples.size > 5) TextButton(if (all) "Fewer" else "All ${p.samples.size} examples") { all = !all }
        if (p.total == 0L) Muted("There is nothing to judge yet. Sync an instance first.")
    }
}

/** An album or a book has neither season nor number, and a scene no number: their own name tells them apart. */
internal fun naming(title: String, season: Long?, episode: Long?, own: String? = null) = if (episode == null && own != null) parts(title, season?.toString(), own) else if (season == null) title else "$title ${episode(season.toInt(), episode?.toInt())}"
