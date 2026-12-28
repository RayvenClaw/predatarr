package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Settings

// What of the app somebody wants to see. It hides, and never locks: what is hidden is still found by the search of all pages,
// and whatever leads to it still does.

/** A part of the start page, from top to bottom. Its [name] is what the phone remembers. */
enum class HomePart(val title: String, val hint: String) {
    SEARCH("Search", "The field at the top"),
    NUMBERS("To fix and to review", "The two big numbers"),
    SHORTCUTS("Shortcuts", "Add, find a release, upcoming and activity"),
    PROBLEMS("Needs attention", "Shown only when there is a problem"),
    UPCOMING("Upcoming titles", "Shown only when some wait for you"),
    WATCHING("Continue watching", "Videos you have not finished"),
    VIEWS("Your views", "Those you have put on the dashboard"),
    INSTANCES("Sonarr and Radarr", "How much of each meets its target"),
    LATEST("Latest in the library", "What was added last"),
}

/** Titles to review are not spoken of where their page is hidden. */
private fun Settings.has(part: HomePart) = part != HomePart.UPCOMING || shows(Page.Upcoming)

fun Settings.shows(part: HomePart) = part.name !in hiddenParts && has(part)

/** One of the pages at the lower edge. */
class Main(val name: String, val icon: ImageVector, val page: Page.Tab)

val mains = listOf(Main("Home", Icons.Home, Page.Start), Main("Findings", Icons.Hunt, Page.Findings), Main("Downloads", Icons.Download, Page.Downloads), Main("Library", Icons.Library, Page.Library))

private val names by lazy { menu.flatMap { it.second }.associate { it.page to it.name } }

/** Whether the bars, lists and shortcuts have [page] in them. One that the menu does not list cannot be hidden. */
fun Settings.shows(page: Page) = names[page] !in hiddenPages

/** The page the app begins with. If it was hidden since, that is the start page. */
val Settings.first: Page.Tab get() = mains.firstOrNull { it.name == opens && shows(it.page) }?.page ?: Page.Start

/** The only way back to these settings has to stay. */
private val Entry.fixed get() = page == Page.Setup

private fun hidden(n: Int) = if (n == 0) "Everything is shown" else "$n hidden"
internal fun Settings.partsHidden() = hidden(HomePart.entries.count { has(it) && !shows(it) })
internal fun Settings.pagesHidden() = hidden(names.keys.count { !shows(it) })

@Composable
fun HomePartsPage() = SubPage("Home page") {
    val store = shell.app.store
    val settings = settings
    Card(spacing = 4.dp, title = "Shown on it", action = "Show all".takeIf { settings.hiddenParts.isNotEmpty() }, onAction = { store.settings { it.copy(hiddenParts = emptySet()) } }) {
        for (part in HomePart.entries) if (settings.has(part)) Toggle(part.title, settings.shows(part), hint = part.hint) { on -> store.settings { it.copy(hiddenParts = if (on) it.hiddenParts - part.name else it.hiddenParts + part.name) } }
        Toggle("First steps", settings.guide, hint = "Shown only until Predatarr is set up") { on -> store.settings { it.copy(guide = on) } }
    }
    Muted("This is about this phone only. Nothing changes on the server or in the web interface.", Modifier.padding(horizontal = 6.dp))
}

@Composable
fun PagesShownPage() = SubPage("Pages") {
    val shell = shell
    val store = shell.app.store
    val settings = settings
    Muted("A hidden page leaves the bar at the bottom, the list of all pages, the tabs of the library and the shortcuts. The search in “All pages” still finds it.", Modifier.padding(horizontal = 6.dp))
    if (settings.hiddenPages.isNotEmpty()) Button("Show all pages", icon = Icons.Refresh) { store.settings { it.copy(hiddenPages = emptySet()) } }
    for ((group, entries) in menu) Card(spacing = 4.dp, title = group) {
        for (entry in entries) if (!entry.fixed) Toggle(entry.name, settings.shows(entry.page)) { on ->
            store.settings { it.copy(hiddenPages = if (on) it.hiddenPages - entry.name else it.hiddenPages + entry.name) }
            // the library may not stay on a tab that is gone
            if (!on) shell.place = 0
        }
    }
}
