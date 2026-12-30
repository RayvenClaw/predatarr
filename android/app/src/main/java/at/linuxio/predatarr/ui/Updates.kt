package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.BuildConfig
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.UpdateNotes
import at.linuxio.predatarr.data.gen.Updates
import at.linuxio.predatarr.data.gen.VersionNotes
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

// Whether a newer version is out, and what the installed one brought.

private val why = mapOf(
    "unreachable" to "the server could not reach GitHub", "rate_limited" to "GitHub takes no more questions from its address for now",
    "unexpected_answer" to "GitHub answered something else than a list of versions",
)

@Composable
internal fun ColumnScope.UpdateSettings() {
    val shell = shell
    val now = now
    val context = LocalContext.current
    val loaded = rememberLoaded<Updates>("updates", Topic.SETUP) { get("system/updates") }
    val notes = rememberLoaded<UpdateNotes>("update notes") { get("system/updates/notes") }
    Await(loaded) { d ->
        // what is new was here to be read
        LaunchedEffect(d.current) { shell.app.store.settings { it.copy(newsSeen = d.current) } }
        suspend fun check() { loaded.value = shell.api.make("POST", "system/updates/check"); notes.again() }
        val available = d.available
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Card {
                Fact("Server", d.current)
                Fact("This app", BuildConfig.VERSION_NAME)
                if (available != null) {
                    Text("Version $available is available", color = look.accentText, style = Type.row)
                    Button("How to update the server", Modifier.fillMaxWidth(), Icons.Outside) { shell.web(context, "${BuildConfig.SOURCE_URL}/blob/v$available/docs/upgrading.md") }
                }
                // the app comes with each version of the server, so that is where a newer one is
                val app = available ?: d.current.takeIf { d.released }
                if (app != null && older(BuildConfig.VERSION_NAME, app)) Button("Get version $app of this app", Modifier.fillMaxWidth(), Icons.Download) { shell.web(context, "${BuildConfig.SOURCE_URL}/releases/tag/v$app") }
            }
            Card {
                Toggle("Check for new versions", d.enabled, hint = "Your server asks GitHub once a day which versions are out. GitHub sees its internet address and the version that asks, nothing else. Nothing updates itself.") { on ->
                    shell.run {
                        loaded.value = shell.api.send("PUT", "system/updates", body("enabled" to on))
                        if (on) check() else notes.again()
                    }
                }
                Button("Check now", Modifier.fillMaxWidth(), Icons.Refresh, enabled = !shell.busy) { shell.run { check() } }
                val error = d.lastError
                if (error != null) Muted("The check ${ago(d.lastRunAt, now)} failed: ${why[error] ?: "see the log"}.")
                else if (d.lastOkAt != null) Muted("Checked ${ago(d.lastOkAt, now)}." + if (!d.released) " The server is no release, so it cannot tell whether one is newer." else if (available == null) " You have the newest version." else "")
            }
        }
    }
    val all = notes.value ?: return
    for (one in all.available) Notes(one, "New in ${one.version}")
    for (one in all.installed) Notes(one, "What ${one.version} brought")
    TextButton("All versions") { shell.web(context, "${BuildConfig.SOURCE_URL}/blob/main/CHANGELOG.md") }
}

@Composable
private fun Notes(of: VersionNotes, title: String) = Card(spacing = 8.dp, title = title) {
    of.date?.let { day -> runCatching { LocalDate.parse(day) }.getOrNull() }?.let { Muted(it.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM))) }
    for (line in noteLines(of.notes)) when (line.mark) {
        "#" -> BasicText(spoken(line.text), Modifier.padding(top = 4.dp).semantics { heading() }, Type.row.copy(color = look.text))
        "" -> BasicText(spoken(line.text), style = Type.muted.copy(color = look.text))
        else -> Row(Modifier.padding(start = (line.depth * 14).dp), Arrangement.spacedBy(8.dp)) {
            Muted(line.mark)
            BasicText(spoken(line.text), Modifier.weight(1f), Type.muted.copy(color = look.text))
        }
    }
}

/** Whether version [a] came before [b]. A version that is not three numbers is not compared. */
internal fun older(a: String, b: String): Boolean {
    fun numbers(of: String) = of.substringBefore('-').split('.').map { it.toIntOrNull() }.takeIf { it.size == 3 }?.filterNotNull()?.takeIf { it.size == 3 }
    val one = numbers(a) ?: return false
    val other = numbers(b) ?: return false
    return one.zip(other).firstOrNull { (x, y) -> x != y }?.let { (x, y) -> x < y } ?: false
}

/** A line of release notes: a heading ("#"), an item (its mark), or a paragraph (no mark). */
internal data class NoteLine(val mark: String, val text: String, val depth: Int = 0)

private val heading = Regex("^#{1,6}\\s+(.*)$")
private val item = Regex("^(\\s*)([-*+]|\\d{1,3}[.)])\\s+(.*)$")

/** Release notes are Markdown. What is wrapped there is one line here. */
internal fun noteLines(notes: String): List<NoteLine> {
    val out = mutableListOf<NoteLine>()
    var open = false
    for (raw in notes.lines()) {
        val title = heading.find(raw)
        val point = item.find(raw)
        when {
            raw.isBlank() || raw.trim().startsWith("```") -> open = false
            title != null -> { out += NoteLine("#", title.groupValues[1]); open = false }
            point != null -> { val (indent, mark, text) = point.destructured; out += NoteLine(if (mark[0].isDigit()) mark else "•", text, indent.length / 2); open = true }
            open -> out[out.lastIndex] = out.last().run { copy(text = "$text ${raw.trim()}") }
            else -> { out += NoteLine("", raw.trim()); open = true }
        }
    }
    return out
}

// a lone star, as in "the *arr", begins nothing; of a link its words are left
private val inline = Regex("`([^`]+)`|!?\\[([^\\[\\]]*)]\\([^()]*\\)|\\*\\*(?!\\s)(.+?)(?<!\\s)\\*\\*|(?<!\\w)\\*(?![\\s*])([^*]+?)(?<![\\s*])\\*(?!\\w)")

internal fun spoken(text: String): AnnotatedString = buildAnnotatedString {
    var at = 0
    for (found in inline.findAll(text)) {
        append(text, at, found.range.first)
        at = found.range.last + 1
        val (code, link, bold, italic) = found.destructured
        when {
            code.isNotEmpty() -> withStyle(SpanStyle(fontFamily = FontFamily.Monospace)) { append(code) }
            bold.isNotEmpty() -> withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(spoken(bold)) }
            italic.isNotEmpty() -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(spoken(italic)) }
            else -> append(link)
        }
    }
    append(text, at, text.length)
}
