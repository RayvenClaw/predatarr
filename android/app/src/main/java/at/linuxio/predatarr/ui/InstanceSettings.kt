package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.DelayOut
import at.linuxio.predatarr.data.gen.FormatsOut
import java.io.IOException
import java.time.ZoneId
import java.util.Locale
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

// Everything that can be set for an instance. SettingsTable.kt says what there is.

private val JsonElement?.text get() = (this as? JsonPrimitive)?.contentOrNull.orEmpty()
private val JsonElement?.whole get() = (this as? JsonPrimitive)?.longOrNull
private val JsonElement?.list get() = (this as? JsonArray)?.map { it.text }.orEmpty()

/** What is wrong with a value, or null. */
internal fun Setting.fault(value: JsonElement?): String? {
    val number = (value as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull
    return when (kind) {
        Kind.SWITCH, Kind.ONE, Kind.ZONE -> null
        Kind.LANGUAGES -> if (value.list.isEmpty()) "Pick at least one language." else null
        Kind.DAYS -> if (number == null || number !in 1.0..127.0) "Pick at least one day." else null
        Kind.CLOCK -> if (number == null || number !in 0.0..1439.0) "Choose a time." else null
        Kind.OFFSET -> if (number == null || number !in -720.0..840.0) "Between UTC−12:00 and UTC+14:00." else null
        else -> {
            fun said(n: Double) = if (kind == Kind.SPAN) duration(n.toLong()) else plain(n)
            if (number == null) "A number is needed here." else if (number == 0.0 && zero || number in least..most) null
            else "${if (zero && least > 0) "0, or between" else "Between"} ${if (least == 0.0) "0" else said(least)} and ${said(most)}."
        }
    }
}

/** All that is wrong with a set of settings for this [kind] of instance, by the name of the setting. */
internal fun faults(set: Map<String, JsonElement>, kind: String): Map<String, String> = buildMap {
    for (group in settingGroups) if (fits(group.only, kind)) for (one in group.all) if (fits(one.only, kind)) one.fault(set[one.key])?.let { put(one.key, it) }
    if ("window_end" !in this && set["window_start"] == set["window_end"]) put("window_end", "It has to end at another time than it starts.")
}

/** A time zone, by how far it is ahead of UTC. */
internal fun offset(minutes: Long) = "UTC%s%02d:%02d".format(Locale.ROOT, if (minutes < 0) "−" else "+", Math.abs(minutes) / 60, Math.abs(minutes) % 60)

private val days = listOf("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun").mapIndexed { bit, name -> bit to name }

/** What a section wrote into the instance, which stays there when it is switched off. */
private class Written(val key: String, val what: String, val path: String)
// the delay goes first, as its score comes from the formats
private val writers = listOf(Written("delay_mode", "Predatarr's delay profile", "delay"), Written("formats_mode", "Predatarr's language formats and profile changes", "formats"))
private suspend fun Api.left(id: Long, one: Written): Boolean = try {
    if (one.path == "delay") get<DelayOut>("instances/$id/delay").managed else get<FormatsOut>("instances/$id/formats").managed
} catch (_: IOException) { true } // better to ask once too often

@Composable
fun InstanceSettingsPage(id: Long) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val loaded = rememberLoaded<JsonObject>("instance settings $id", Topic.INSTANCES) { get("instances/$id") }
    // only what differs from what is stored, so that a change made elsewhere comes through
    var changes by rememberDraft { emptyMap<String, JsonElement>() }
    var at by rememberSaveable { mutableIntStateOf(1) }
    var all by rememberSaveable { mutableStateOf(false) }
    var keep by remember { mutableStateOf<List<Written>>(emptyList()) }
    val one = loaded.value
    val kind = one?.get("kind").text
    val app = app(kind)
    val sections = sections.filter { fits(it.only, kind) }
    val stored = (one?.get("settings") as? JsonObject).orEmpty()
    val bazarr = ((one?.get("bazarr") as? JsonObject)?.get("configured")).text == "true"
    val set = stored + changes
    val faults = remember(set, kind) { if (one == null) emptyMap() else faults(set, kind) }
    fun put(key: String, value: JsonElement) { changes = if (stored[key] == value) changes - key else changes + (key to value) }
    fun save(remove: List<Written> = emptyList()) = shell.run {
        val sent = changes
        loaded.value = shell.api.send("PATCH", "instances/$id", JsonObject(mapOf("settings" to JsonObject(sent))))
        if (changes == sent) changes = emptyMap()
        shell.app.live.bump(Topic.INSTANCES)
        try { for (w in remove) shell.api.order("instances/$id/${w.path}/remove"); shell.say(if (remove.isEmpty()) "Saved." else "Saved, and what Predatarr wrote is gone.") }
        catch (e: IOException) { shell.say("Saved, but what Predatarr wrote could not be taken out. The checks page can do it. ${e.message.orEmpty()}") }
    }
    TopBar("Settings", { shell.back() }) {
        if (changes.isNotEmpty()) IconButton(Icons.Replace, "Undo the changes") { changes = emptyMap() }
        IconButton(Icons.Sliders, if (all) "Show the main settings only" else "Show every setting", tint = if (all) look.accent else look.text) { all = !all; shell.say(if (all) "Every setting is shown." else "Only the main settings are shown.") }
    }
    Tabs(sections.map { it.title }, at) { at = it }
    Await(loaded, Modifier.weight(1f)) {
        val section = sections[at]
        val on = section.key == null || set[section.key].text != section.off
        key(section.id) {
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(Sizes.edge), Arrangement.spacedBy(12.dp)) {
                Muted(section.text.replace("the *arr", app))
                if (section.key != null) Card {
                    Toggle(section.label, on) { now ->
                        val before = stored[section.key]
                        // a fault in a section that is off could not be mended any more
                        if (!now) changes = changes - settingGroups.filter { it.section == section.id }.flatMap { it.all }.map { it.key }.filter { it in faults }.toSet() - if ("window_end" in faults) setOf("window_start") else emptySet()
                        val value = if (now && before.text != section.off) before!! else if (now) section.on.json() else section.off.json()
                        put(section.key, value)
                    }
                    if (!on) Muted(section.without.replace("the *arr", app))
                }
                if (on) for (group in settingGroups.filter { it.section == section.id && fits(it.only, kind) }) {
                    val shown = group.all.filter { s -> fits(s.only, kind) && s.key != section.key.takeIf { s.kind == Kind.SWITCH } && (all || !s.more || s.key in faults || s.key in changes) && (s.used(set) || s.key in faults) }
                    if (shown.isNotEmpty()) Card(title = group.title.takeIf { it != section.title }) {
                        Muted(group.text.replace("the *arr", app))
                        for (s in shown) key(s.key) { SettingField(s, set[s.key], app, faults[s.key], section, bazarr) { put(s.key, it) } }
                    }
                }
                val hidden = settingGroups.filter { it.section == section.id }.flatMap { it.all }.count { it.more }
                if (on && !all && hidden > 0) TextButton("Show the fine tuning too") { all = true }
            }
        }
    }
    SaveBar(changes.isNotEmpty(), if (faults.isNotEmpty() && changes.isNotEmpty()) "${count(faults.size, "field")} to mend first" else if (changes.size > 1) "Save ${changes.size} changes" else "Save", faults.isEmpty()) {
        val off = writers.filter { changes[it.key].text == "off" }
        if (off.isEmpty()) save() else shell.run { val some = off.filter { shell.api.left(id, it) }; if (some.isEmpty()) save() else keep = some }
    }
    DeedSheet("Keep what Predatarr wrote in $app?".takeIf { keep.isNotEmpty() }, { keep = emptyList() }, listOf(
        Deed(Icons.Check, "Keep it", "${keep.joinToString(" and ") { it.what }.upper()} stay in use, and are picked up again when you switch this on.") { save() },
        Deed(Icons.Trash, "Take it out", "What it replaced comes back, unless someone changed it since.", danger = true) { save(keep) },
    ))
}

private fun String.json() = if (this == "true" || this == "false") JsonPrimitive(toBoolean()) else JsonPrimitive(this)

/** Whether a setting matters with what else is set: the times of the window do not while a hunt may run at any time. */
internal fun Setting.used(set: Map<String, JsonElement>) = when {
    !key.startsWith("window_") || key == "window_mode" -> true
    set["window_mode"].text == "always" -> false
    else -> key != "window_utc_offset" || set["window_time_zone"].text.isEmpty()
}

@Composable
private fun SettingField(s: Setting, value: JsonElement?, app: String, fault: String?, section: Section, bazarr: Boolean, onChange: (JsonElement) -> Unit) {
    val label = s.label.replace("the *arr", app)
    val hint = s.hint.replace("the *arr", app).takeIf { it.isNotEmpty() }
    fun number(n: Number?) = onChange(if (n == null) JsonNull else JsonPrimitive(n))
    when (s.kind) {
        Kind.SWITCH -> Toggle(label, value.text == "true", hint = hint) { onChange(JsonPrimitive(it)) }
        Kind.ONE -> {
            val now = value.text
            // the switch above is what turns the section off
            val some = s.options.filter { (code, _) -> !(s.key == section.key && code == section.off) && !(s.key == "subtitle_fix" && code == "bazarr" && !bazarr && now != code) }
            Pick(label, some.map { it.first to it.second.replace("the *arr", app) }, now, hint = hint) { onChange(JsonPrimitive(it)) }
        }
        Kind.WHOLE -> NumberField(value.whole, label, hint = hint, least = s.least.toLong(), most = s.most.toLong()) { number(it) }
        Kind.SHARE -> NumberField((value as? JsonPrimitive)?.doubleOrNull, label, hint = hint, whole = false, least = s.least, most = s.most) { number(it) }
        Kind.SPAN -> SpanField(value.whole, label, hint, fault) { number(it) }
        Kind.LANGUAGES -> PickMany(label, rememberLanguages("titles/languages"), value.list, hint = hint, none = "Pick at least one") { some -> onChange(JsonArray(some.map { JsonPrimitive(it) })) }
        Kind.CLOCK -> ClockField(label, value.whole?.toInt(), hint = hint) { number(it.toLong()) }
        Kind.DAYS -> {
            val mask = value.whole ?: 0
            Some(label, days, days.map { it.first }.filter { mask shr it and 1 == 1L }.toSet()) { some -> number(some.fold(0L) { all, bit -> all or (1L shl bit) }) }
            if (hint != null) Muted(hint)
        }
        Kind.ZONE -> {
            ZoneField(label, value.text, "The window follows its daylight saving time.") { onChange(JsonPrimitive(it)) }
        }
        Kind.OFFSET -> OffsetField(label, value.whole ?: 0) { number(it) }
    }
    if (fault != null && s.kind !in listOf(Kind.SPAN, Kind.WHOLE, Kind.SHARE)) Text(fault, color = look.danger, style = Type.small)
}

/** A field for a time zone by its city. "" is none, but an offset that is the same all year. */
@Composable
fun ZoneField(label: String, value: String, hint: String, onChange: (String) -> Unit) {
    val zones = remember { ZoneId.getAvailableZoneIds().filter { '/' in it && !it.startsWith("SystemV/") && !it.startsWith("Etc/") }.sorted() }
    Pick(label, listOf("" to "None, a fixed offset") + zones.map { it to it.replace('_', ' ') }, value, hint = hint, onPick = onChange)
}

@Composable
fun OffsetField(label: String, minutes: Long, onChange: (Long) -> Unit) =
    Pick(label, ((-720L..840L step 30).toList() + minutes).distinct().sorted().map { it to offset(it) }, minutes, hint = "The same all year.", onPick = onChange)
