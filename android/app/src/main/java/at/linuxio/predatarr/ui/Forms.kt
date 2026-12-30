package at.linuxio.predatarr.ui

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.border
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.Unreachable
import java.io.IOException
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import okhttp3.HttpUrl

// Parts of the pages on which something is set.

/** A field that opens its choices from below. */
@Composable
fun <T> Pick(label: String, options: List<Pair<T, String>>, value: T, modifier: Modifier = Modifier, hint: String? = null, enabled: Boolean = true, onPick: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }
    PickField(label, options.firstOrNull { it.first == value }?.second ?: value?.toString().orEmpty(), modifier, hint, enabled) { open = true }
    BottomSheet(options.takeIf { open }, { label }, { open = false }) { all ->
        Options(all) { option ->
            OptionRow(option.second, option.first == value) { open = false; onPick(option.first) }
        }
    }
}

/** The same for any number of them. */
@Composable
fun <T> PickMany(label: String, options: List<Pair<T, String>>, value: List<T>, modifier: Modifier = Modifier, hint: String? = null, none: String = "None", most: Int = Int.MAX_VALUE, onPick: (List<T>) -> Unit) {
    var open by remember { mutableStateOf(false) }
    PickField(label, value.joinToString(", ") { one -> options.firstOrNull { it.first == one }?.second ?: "$one" }.ifEmpty { none }, modifier, hint) { open = true }
    BottomSheet(options.takeIf { open }, { label }, { open = false }) { all ->
        Options(all) { option ->
            val on = option.first in value
            OptionRow(option.second, on) { if (on) onPick(value - option.first) else if (value.size < most) onPick(value + option.first) }
        }
        Button("Done", Modifier.fillMaxWidth().padding(horizontal = Sizes.pad, vertical = 8.dp), primary = true) { open = false }
    }
}

/** With a field to search in if there are many. */
@Composable
private fun <T> ColumnScope.Options(all: List<Pair<T, String>>, row: @Composable (Pair<T, String>) -> Unit) {
    var q by remember { mutableStateOf("") }
    if (all.size > 12) Field(q, { q = it }, "Search", Modifier.padding(horizontal = Sizes.pad).padding(bottom = 8.dp), last = true)
    val shown = if (q.isBlank()) all else all.filter { q.trim().lowercase() in it.second.lowercase() || "${it.first}".lowercase() == q.trim().lowercase() }
    // the first ones are enough to look at; the search finds the others
    for (option in shown.take(80)) row(option)
    if (shown.isEmpty()) Muted("Nothing is called that.", Modifier.padding(Sizes.pad)) else if (shown.size > 80) Muted("Search to see the other ${number(shown.size - 80)}.", Modifier.padding(Sizes.pad))
}

@Composable
private fun OptionRow(text: String, chosen: Boolean, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(horizontal = Sizes.edge).heightIn(min = 50.dp).tap(ground = if (chosen) look.accentSoft else null, onTap = onClick).semantics { selected = chosen }.padding(horizontal = 14.dp, vertical = 8.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Text(text, Modifier.weight(1f), if (chosen) look.accentText else look.text)
    if (chosen) Pic(Icons.Check, look.accentText, 20.dp)
}

@Composable
private fun PickField(label: String, value: String, modifier: Modifier, hint: String?, enabled: Boolean = true, onClick: () -> Unit) = Column(modifier, Arrangement.spacedBy(4.dp)) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).tap(Shapes.radius, if (LocalOnCard.current) look.surface2 else look.surface, enabled = enabled, onTap = onClick).border(1.dp, look.border, Shapes.radius)
            .semantics { contentDescription = "$label: $value" }.padding(horizontal = 14.dp, vertical = 8.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(label, color = look.muted, style = Type.name)
            Text(value, maxLines = 3, overflow = TextOverflow.Ellipsis)
        }
        if (enabled) Pic(Icons.Down, look.muted, 18.dp)
    }
    if (hint != null) Muted(hint, Modifier.padding(horizontal = 14.dp))
}

/** A field for a number. An empty one is null. What is no number stays to be seen, and [onChange] is told NaN never. */
@Composable
fun NumberField(value: Double?, label: String, modifier: Modifier = Modifier, hint: String? = null, whole: Boolean = true, least: Double = 0.0, most: Double = Double.MAX_VALUE, empty: String? = null, last: Boolean = false, onChange: (Double?) -> Unit) {
    var text by rememberSaveable { mutableStateOf(value?.let(::plain).orEmpty()) }
    fun read(typed: String) = typed.trim().replace(',', '.').toDoubleOrNull()?.takeIf { !whole || it % 1 == 0.0 }
    // set from elsewhere, e.g. back to how it was
    LaunchedEffect(value) { if (read(text) != value && (value != null || text.isNotBlank() && read(text) != null)) text = value?.let(::plain).orEmpty() }
    val number = read(text)
    val wrong = when {
        text.isBlank() -> if (empty == null) "A number is needed here" else null
        number == null -> if (whole) "This has to be a whole number" else "This is no number"
        number < least -> "At least ${plain(least)}"
        number > most -> "At most ${plain(most)}"
        else -> null
    }
    Field(text, { text = it; if (it.isBlank()) onChange(null) else read(it)?.let(onChange) }, label, modifier, placeholder = empty.orEmpty(), hint = hint, error = wrong, typed = Typed.NUMBER, last = last)
}

@Composable
fun NumberField(value: Long?, label: String, modifier: Modifier = Modifier, hint: String? = null, least: Long = 0, most: Long = Long.MAX_VALUE, empty: String? = null, last: Boolean = false, onChange: (Long?) -> Unit) =
    NumberField(value?.toDouble(), label, modifier, hint, true, least.toDouble(), most.toDouble(), empty, last) { onChange(it?.toLong()) }

fun plain(number: Double) = if (number % 1 == 0.0) number.toLong().toString() else number.toString()

/** All languages the server knows, by their code. */
@Serializable data class LanguageName(val code: String, val name: String)

@Composable
fun rememberLanguages(from: String = "languages"): List<Pair<String, String>> {
    val known = rememberLoaded<List<LanguageName>>(from) { get(from) }.value.orEmpty()
    return remember(known) { known.map { it.code to it.name } }
}

const val ORIGINAL = "\$original"

@Composable
fun LanguagesField(label: String, value: List<String>, modifier: Modifier = Modifier, original: Boolean = false, hint: String? = null, none: String = "None", most: Int = 16, onChange: (List<String>) -> Unit) {
    val all = rememberLanguages()
    val options = if (original) listOf(ORIGINAL to "Original language") + all else all
    PickMany(label, options, value, modifier, hint, none, most, onChange)
}

@Composable
fun LanguageField(label: String, value: String?, modifier: Modifier = Modifier, hint: String? = null, none: String? = null, onChange: (String?) -> Unit) {
    val all: List<Pair<String?, String>> = rememberLanguages()
    Pick(label, (if (none != null) listOf(null to none) else emptyList()) + all, value, modifier, hint, onPick = onChange)
}

@Composable
fun rememberInstances(): List<Instance> = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty()

@Composable
fun InstancePick(value: Long?, modifier: Modifier = Modifier, label: String = "Instance", all: String = "All", onPick: (Long?) -> Unit) =
    Pick(label, listOf<Pair<Long?, String>>(null to all) + rememberInstances().map { it.id to it.name }, value, modifier, onPick = onPick)

/** The same among the chips above a list. With one instance there is nothing to choose. */
@Composable
fun InstanceChip(value: Long?, onPick: (Long?) -> Unit) {
    val all = rememberInstances()
    var open by remember { mutableStateOf(false) }
    if (all.size > 1 || value != null) Chip(all.firstOrNull { it.id == value }?.name ?: "Instance", value != null, more = true) { open = true }
    BottomSheet(all.takeIf { open }, { "Instance" }, { open = false }) { some ->
        OptionRow("All", value == null) { open = false; onPick(null) }
        for (one in some) OptionRow(one.name, one.id == value) { open = false; onPick(one.id) }
    }
}

/** One of some among the chips above a list. */
@Composable
fun <T> PickChip(name: String, options: List<Pair<T, String>>, value: T, usual: T, onPick: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Chip(if (value == usual) name else options.firstOrNull { it.first == value }?.second ?: "$value", value != usual, more = true) { open = true }
    BottomSheet(options.takeIf { open }, { name }, { open = false }) { some -> Options(some) { one -> OptionRow(one.second, one.first == value) { open = false; onPick(one.first) } } }
}

/** A field for a day, which the phone lets one choose. */
@Composable
fun DateField(label: String, value: java.time.LocalDate, least: java.time.LocalDate? = null, modifier: Modifier = Modifier, onChange: (java.time.LocalDate) -> Unit) {
    val context = LocalContext.current
    val zone = java.time.ZoneId.systemDefault()
    PickField(label, dateForm.format(value), modifier, null) {
        android.app.DatePickerDialog(context, { _, year, month, day -> onChange(java.time.LocalDate.of(year, month + 1, day)) }, value.year, value.monthValue - 1, value.dayOfMonth)
            .apply { if (least != null) datePicker.minDate = least.atStartOfDay(zone).toInstant().toEpochMilli() }.show()
    }
}

/** A field for a time of day, in minutes after midnight. */
@Composable
fun ClockField(label: String, minutes: Int?, modifier: Modifier = Modifier, hint: String? = null, onChange: (Int) -> Unit) {
    val context = LocalContext.current
    PickField(label, minutes?.let { "%02d:%02d".format(Locale.ROOT, it / 60, it % 60) }.orEmpty(), modifier, hint) {
        android.app.TimePickerDialog(context, { _, hour, minute -> onChange(hour * 60 + minute) }, (minutes ?: 0) / 60, (minutes ?: 0) % 60, android.text.format.DateFormat.is24HourFormat(context)).show()
    }
}

/** A field for a stretch of time, in seconds, with the unit beside it. Null is told if there is no number. */
@Composable
fun SpanField(seconds: Long?, label: String, hint: String? = null, error: String? = null, onChange: (Long?) -> Unit) {
    var unit by rememberSaveable { mutableStateOf(spans.last { (seconds ?: 0) > 0 && (seconds ?: 0) % it.first == 0L || it.first == 60L }.first) }
    var text by rememberSaveable { mutableStateOf(seconds?.let { plain(it / unit.toDouble()) }.orEmpty()) }
    fun read(typed: String, unit: Long) = typed.trim().replace(',', '.').toDoubleOrNull()?.takeIf { it >= 0 && it < 1e9 }?.let { Math.round(it * unit) }
    // set from elsewhere, e.g. back to how it was
    LaunchedEffect(seconds) { if (seconds != null && read(text, unit) != seconds) text = plain(seconds / unit.toDouble()) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Field(text, { text = it; onChange(read(it, unit)) }, label, Modifier.weight(1f), error = error, typed = Typed.NUMBER)
            Pick("Unit", spans, unit, Modifier.weight(0.7f)) { unit = it; onChange(read(text, it)) }
        }
        if (hint != null) Muted(hint, Modifier.padding(horizontal = 14.dp))
    }
}

private val spans = listOf(60L to "minutes", 3600L to "hours", 86400L to "days")

private val dateForm get() = java.time.format.DateTimeFormatter.ofLocalizedDate(java.time.format.FormatStyle.MEDIUM).withLocale(Locale.getDefault(Locale.Category.FORMAT))

/** Asks before a page with something unsaved is left. */
@Composable
fun Guard(dirty: Boolean) {
    val shell = shell
    val key = spot.key
    DisposableEffect(dirty, key) {
        if (dirty) shell.unsaved = key
        onDispose { if (shell.unsaved == key) shell.unsaved = null }
    }
}

/** What is sent where a null means something else than nothing: empty it, or keep it for ever. */
fun body(vararg pairs: Pair<String, Any?>): JsonObject = JsonObject(pairs.associate { (name, value) ->
    name to when (value) {
        null -> JsonNull
        is JsonElement -> value
        is Number -> JsonPrimitive(value)
        is Boolean -> JsonPrimitive(value)
        is List<*> -> JsonArray(value.map { JsonPrimitive(it.toString()) })
        else -> JsonPrimitive(value.toString())
    }
})

/** At the foot of a page with a form. */
@Composable
fun SaveBar(dirty: Boolean, text: String = "Save", enabled: Boolean = true, onSave: () -> Unit) {
    Guard(dirty)
    val busy = shell.busy
    Row(Modifier.fillMaxWidth().background(look.bg).padding(Sizes.edge)) { Button(text, Modifier.weight(1f), Icons.Check, primary = true, enabled = dirty && enabled && !busy, onClick = onSave) }
}

/** What can be done with something, from below. */
class Deed(val icon: ImageVector, val text: String, val hint: String? = null, val danger: Boolean = false, val onClick: () -> Unit)

@Composable
fun DeedSheet(title: String?, onClose: () -> Unit, deeds: List<Deed>) = BottomSheet(title, { it }, onClose) {
    val shown = remember { deeds }.takeIf { title == null } ?: deeds
    Column(Modifier.padding(horizontal = Sizes.pad)) {
        for (deed in shown) NavRow(deed.text, deed.hint, deed.icon, if (deed.danger) look.danger else look.accent, arrow = false) { onClose(); deed.onClick() }
    }
}

/** Asks for one word or two. */
@Composable
fun AskText(open: Boolean, title: String, label: String, initial: String = "", yes: String = "Save", hint: String? = null, typed: Typed = Typed.TEXT, may: (String) -> Boolean = { it.isNotBlank() }, onClose: () -> Unit, onYes: (String) -> Unit) = Over(title.takeIf { open }, title, onClose) {
    var text by remember { mutableStateOf(initial) }
    fun done() { if (may(text)) { onClose(); onYes(text.trim()) } }
    Column(Modifier.fillMaxWidth().background(look.surface, Shapes.dialog).padding(20.dp), Arrangement.spacedBy(12.dp)) {
        Text(title, style = Type.title)
        Field(text, { text = it }, label, hint = hint, typed = typed, last = true, now = true, onDone = ::done)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button("Cancel", Modifier.weight(1f), onClick = onClose)
            Button(yes, Modifier.weight(1f), primary = true, enabled = may(text), onClick = ::done)
        }
    }
}

/** A key or a code that is shown once, to be copied. */
@Composable
fun Secret(text: String, name: String) {
    val shell = shell
    @Suppress("DEPRECATION") val board = LocalClipboardManager.current
    Row(Modifier.fillMaxWidth().tap(Shapes.radius, look.surface2, label = "Copy") { board.setText(AnnotatedString(text)); shell.say("$name copied.") }.padding(14.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), style = Type.muted)
        Text("Copy", color = look.accentText, style = Type.muted.strong())
    }
}

@Composable
fun rememberCopy(): (String, String) -> Unit {
    val shell = shell
    @Suppress("DEPRECATION") val board = LocalClipboardManager.current
    return { text, said -> board.setText(AnnotatedString(text)); shell.say(said) }
}

// ---- files ----

/** What shall be saved on the phone, and from where. */
private class Fetching(val url: HttpUrl)

/** Asks where a file of the server shall go on the phone, and writes it there. */
@Composable
fun rememberSaver(kind: String = "application/octet-stream"): (name: String, url: HttpUrl) -> Unit {
    val shell = shell
    val context = LocalContext.current
    var wanted by remember { mutableStateOf<Fetching?>(null) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(kind)) { to ->
        val from = wanted
        wanted = null
        if (to != null && from != null) shell.run {
            shell.say("Saving. Keep the app open until it is done.")
            shell.api.pull(from.url) { context.contentResolver.openOutputStream(to, "wt") ?: throw Unreachable("The phone does not let the app write there.") }
            shell.say("Saved on the phone.")
        }
    }
    return { name, url -> wanted = Fetching(url); ask.launch(name.replace(Regex("[\\\\/:*?\"<>|\\p{Cc}]"), "_").take(180)) }
}

/** The same for a text the app has already. */
@Composable
fun rememberTextSaver(kind: String = "application/json"): (name: String, text: String) -> Unit {
    val shell = shell
    val context = LocalContext.current
    var wanted by remember { mutableStateOf<String?>(null) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(kind)) { to ->
        val text = wanted
        wanted = null
        if (to != null && text != null) shell.run {
            withContext(Dispatchers.IO) { (context.contentResolver.openOutputStream(to, "wt") ?: throw Unreachable("The phone does not let the app write there.")).use { it.write(text.toByteArray()) } }
            shell.say("Saved on the phone.")
        }
    }
    return { name, text -> 
        wanted = text
        // a text may arrive when its page is gone, and nobody waits for it there any more
        try { ask.launch(name) } catch (_: IllegalStateException) { wanted = null }
    }
}

/** A file somebody has chosen on the phone. */
class Chosen(val name: String, val bytes: ByteArray)

/** Lets somebody choose a file of the phone, of at most [most] bytes. */
@Composable
fun rememberChooser(vararg kinds: String, most: Int = 32 * 1024 * 1024, onFile: suspend (Chosen) -> Unit): () -> Unit {
    val shell = shell
    val context = LocalContext.current
    val latest by rememberUpdatedState(onFile)
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { from ->
        if (from != null) shell.run { latest(context.chosen(from, most)) }
    }
    return { ask.launch(arrayOf(*kinds)) }
}

private suspend fun Context.chosen(from: Uri, most: Int): Chosen = withContext(Dispatchers.IO) {
    val name = contentResolver.query(from, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } ?: from.lastPathSegment ?: "file"
    val bytes = try {
        contentResolver.openInputStream(from)?.use { source ->
            val out = java.io.ByteArrayOutputStream()
            val part = ByteArray(64 * 1024)
            while (true) {
                val n = source.read(part)
                if (n < 0) break
                out.write(part, 0, n)
                if (out.size() > most) throw Unreachable("The file is too large. At most ${size(most.toLong())} are possible.")
            }
            out.toByteArray()
        }
    } catch (e: SecurityException) {
        throw IOException("The phone does not let the app read this file.", e)
    } ?: throw IOException("The file cannot be read.")
    Chosen(name, bytes)
}

// ---- words for the pages of settings ----

fun percent(part: Number, all: Number): String = if (all.toDouble() > 0) "${Math.round(part.toDouble() / all.toDouble() * 100)}%" else "none"

fun millis(ms: Double?): String = when {
    ms == null -> "none"
    ms < 1000 -> "${Math.round(ms)} ms"
    ms < 10_000 -> "${plain(Math.round(ms / 100) / 10.0)} s"
    else -> "${Math.round(ms / 1000)} s"
}

fun millis(ms: Long?) = millis(ms?.toDouble())

fun number(n: Long): String = java.text.NumberFormat.getIntegerInstance().format(n)
fun count(n: Long, one: String, many: String = "${one}s") = "${number(n)} ${if (n == 1L) one else many}"

/** 90 is "1 min 30 s", 86400 is "1 day". */
fun duration(seconds: Long): String {
    if (seconds <= 0) return "0 s"
    val days = seconds / 86400
    val hours = seconds % 86400 / 3600
    val minutes = seconds % 3600 / 60
    val rest = seconds % 60
    return listOfNotNull(
        if (days > 0) count(days, "day") else null, if (hours > 0) "$hours h" else null, if (minutes > 0) "$minutes min" else null, if (rest > 0 && days == 0L && hours == 0L) "$rest s" else null,
    ).take(2).joinToString(" ")
}

/** 3725 is "1:02:05". */
fun clock(seconds: Long): String = if (seconds >= 3600) "%d:%02d:%02d".format(Locale.ROOT, seconds / 3600, seconds % 3600 / 60, seconds % 60) else "%d:%02d".format(Locale.ROOT, seconds.coerceAtLeast(0) / 60, seconds.coerceAtLeast(0) % 60)

private val momentForm get() = java.time.format.DateTimeFormatter.ofLocalizedDateTime(java.time.format.FormatStyle.MEDIUM, java.time.format.FormatStyle.SHORT).withLocale(Locale.getDefault(Locale.Category.FORMAT))

/** The day and the time of it. */
fun moment(seconds: Long): String = momentForm.format(java.time.Instant.ofEpochSecond(seconds).atZone(java.time.ZoneId.systemDefault()))

fun String.upper() = replaceFirstChar(Char::uppercase)
