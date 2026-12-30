package at.linuxio.predatarr.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.History
import at.linuxio.predatarr.data.Hunt
import at.linuxio.predatarr.data.HuntItem
import androidx.compose.runtime.saveable.rememberSaveable
import at.linuxio.predatarr.data.Topic

// ---- what was done ----

@Composable
fun ActivityPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val now = now
    var instance by rememberSaveable { mutableStateOf<Long?>(null) }
    var states by rememberDraft { emptySet<String>() }
    var opened by remember { mutableStateOf<Hunt?>(null) }
    TopBar("Activity", { shell.back() })
    ChipLine(Modifier.padding(vertical = 8.dp)) {
        InstanceChip(instance) { instance = it }
        for ((code, word) in HUNT_RECORD) Chip(word, code in states) { states = if (code in states) states - code else states + code }
    }
    val history = rememberLoaded<History>("history", Topic.HUNTS) { get("stats/history", "days" to 14) }.value
    val list = rememberPaged<Hunt>("hunts $instance $states", Topic.HUNTS, id = { it.id }) { after ->
        val page = get<List<Hunt>>("hunts", "before" to after, "limit" to 50, "instance" to instance, "state" to states.joinToString(","))
        Chunk(page, page.lastOrNull()?.takeIf { page.size == 50 }?.id?.toString())
    }
    val all = instance == null && states.isEmpty()
    LongList(
        list, { it.id }, { if (all) Empty(Icons.History, "Nothing yet", "The searches predatarr sends are listed here.") else Empty(Icons.Search, "Nothing found", "No hunt fits the chips above.", "Clear them") { instance = null; states = emptySet() } }, Modifier.weight(1f),
        head = {
            if (all && history != null && history.days.isNotEmpty()) item("days") {
                Column(Modifier.padding(horizontal = Sizes.edge), Arrangement.spacedBy(12.dp)) {
                    Card {
                        Bars("Fixed in the last 14 days", history.days.map { it.fixed })
                        Bars("Searches", history.days.map { it.searches })
                        TextButton("More in the history") { shell.go(Page.History) }
                    }
                    CardTitle("Searches", Modifier.padding(bottom = 8.dp))
                }
            }
        },
    ) { hunt, first, last ->
        val item = hunt.items.firstOrNull()
        CardRow(first, last, onClick = { opened = hunt }) {
            val mood = when (hunt.state) { "completed" -> Mood.GOOD; "dispatching", "dispatched" -> Mood.BUSY; "failed", "dispatch_failed" -> Mood.BAD; else -> Mood.QUIET }
            Sign(Icons.Hunt, mood)
            Lines(
                (item?.let { if (hunt.command == "SeasonSearch") "${it.title} ${episode(it.season, null)}" else it.said() } ?: COMMAND.of(hunt.command)) + if (hunt.itemCount > 1 && hunt.command != "SeasonSearch") " and ${hunt.itemCount - 1} more" else "",
                hunt.result(), parts(COMMAND.of(hunt.command), hunt.instanceName, ago(hunt.createdAt, now)),
            )
            if (mood != Mood.GOOD) MoodTag(HUNT_RECORD.of(hunt.state), mood)
        }
    }
    BottomSheet(opened, { COMMAND.of(it.command) }, { opened = null }) { hunt ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(2.dp)) {
            Fact("State", parts(HUNT_RECORD.of(hunt.state), if (hunt.trigger == "manual") "started by hand" else "by itself"))
            FactIf("Result", hunt.result().upper())
            Fact("Where", parts(hunt.instanceName, hunt.season?.let { if (it == 0) "specials" else season(it).lowercase() }))
            Fact("Searches", number(hunt.searchUnits))
            Fact("Created", moment(hunt.createdAt))
            FactIf("Sent", hunt.dispatchedAt?.let(::moment))
            FactIf("Finished", hunt.finishedAt?.let(::moment))
            for (one in hunt.items) NavRow(one.said()) { opened = null; shell.go(Page.OneItem(one.id)) }
            (hunt.itemCount - hunt.items.size - hunt.removed).takeIf { it > 0 }?.let { Muted("and ${number(it)} more") }
            if (hunt.removed > 0) Muted("${number(hunt.removed)} removed from the library since")
        }
    }
}

/** An album or a book has only its own name beside the one of who made it. */
private fun HuntItem.said() = if (season != null) "$title ${episode(season, episode)}" else title

/** One bar a day, the last one today. Its words say what is seen, for those who hear it. */
@Composable
private fun Bars(name: String, days: List<Int>) = Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
    val most = days.maxOrNull()?.coerceAtLeast(1) ?: 1
    Row(verticalAlignment = Alignment.CenterVertically) {
        Label(name, Modifier.weight(1f))
        Bubble(number(days.sum()), style = Type.small)
    }
    Row(Modifier.fillMaxWidth().height(56.dp).semantics { contentDescription = "$name: ${days.joinToString(", ")}" }, Arrangement.spacedBy(4.dp), Alignment.Bottom) {
        for (day in days) Box(Modifier.weight(1f).fillMaxHeight(), Alignment.BottomCenter) {
            Box(Modifier.fillMaxWidth().fillMaxHeight((day.toFloat() / most).coerceAtLeast(0.04f)).background(if (day == 0) look.surface2 else look.accent, RoundedCornerShape(3.dp)))
        }
    }
}
