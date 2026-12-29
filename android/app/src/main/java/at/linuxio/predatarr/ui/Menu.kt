package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.gen.SavedView
import kotlinx.coroutines.delay

/** A page as the menu lists it. */
class Entry(val name: String, val hint: String, val icon: ImageVector, val words: String = "", val page: Page)

/** All pages, in the order and with the names of the web interface. */
val menu: List<Pair<String, List<Entry>>> = listOf(
    "Media" to listOf(
        Entry("Library", "Movies and series, with their files and episodes", Icons.Library, page = Page.Library),
        Entry("NZB library", "Releases you have saved: watch, download or sort them", Icons.Bookmark, "folder saved stream", Page.Nzbs(0)),
        Entry("Moments", "Spots you saved in videos, with your notes", Icons.Pin, page = Page.Moments),
        Entry("Storage", "What fills your disks", Icons.Disk, "size space", Page.Storage),
        Entry("Streams", "What is playing, and how your Usenet providers are doing", Icons.Screen, "watch play", Page.Streams),
    ),
    "Upgrades" to listOf(
        Entry("Findings", "Every movie and episode that misses its target", Icons.Hunt, page = Page.Findings),
        Entry("Why stuck", "Why findings stay open, and what helps", Icons.Question, page = Page.Stuck()),
        Entry("Targets", "What a good file has: audio, subtitles and quality", Icons.Aim, "language rules profile", Page.Targets),
        Entry("Activity", "Each search and rescan, newest first", Icons.History, "hunts", Page.Activity),
        Entry("History", "Findings, searches and fixes over time", Icons.Chart, "charts forecast compliance outcomes", Page.History),
    ),
    "Downloads" to listOf(
        Entry("Downloads", "What waits for your decision, and the queue", Icons.Download, page = Page.Downloads),
        Entry("Quality claims", "Releases whose files were not what their name said", Icons.Shield, "fake wrong", Page.Claims),
    ),
    "Discover" to listOf(
        Entry("Add a movie", "By its name, to Radarr", Icons.Film, page = Page.FindTitle("movie")),
        Entry("Add a series", "By its name, to Sonarr", Icons.Tv, page = Page.FindTitle("series")),
        Entry("Film series", "Parts missing from the film series you have", Icons.Copy, "collection trilogy", Page.FilmSeries()),
        Entry("Upcoming", "Announced titles that match your rules", Icons.Calendar, page = Page.Upcoming),
        Entry("Discovery", "Rules for the anime, series and films you want", Icons.Sparkles, "rules anilist", Page.Rules),
    ),
    "Indexing" to listOf(
        Entry("Indexers", "Your Newznab and Torznab indexers", Icons.Rss, "limit key priority", Page.Indexers),
        Entry("Manual search", "Search every indexer at once yourself", Icons.Search, "release", Page.FindRelease()),
        Entry("Index sync", "Put your indexers into Radarr and Sonarr", Icons.Refresh, page = Page.IndexSync),
        Entry("Release filter", "Releases removed before Radarr and Sonarr would reject them", Icons.Filter, "reject", Page.ReleaseFilter),
        Entry("Language titles", "Other titles, so releases named by them are found", Icons.Languages, "alias", Page.Names),
        Entry("Cache and health", "The stored answers that spare your indexers", Icons.Database, page = Page.Cache),
        Entry("Indexer statistics", "Response times, failures and what the cache saved", Icons.Columns, page = Page.IndexerStats),
        Entry("Smart indexing flow", "How a search passes through Predatarr", Icons.Flow, page = Page.Flow),
        Entry("Answer statistics", "Where answers came from, and how fast", Icons.Chart, page = Page.AnswerStats),
        Entry("Request log", "Every search and download Radarr and Sonarr sent", Icons.List, page = Page.Requests()),
        Entry("Client keys", "For cross-seed, autobrr and other tools", Icons.Key, page = Page.Clients),
        Entry("Prowlarr import", "Take over the indexers of a Prowlarr", Icons.Upload, page = Page.IndexerImport),
    ),
    "Setup" to listOf(
        Entry("Instances", "Connect Radarr and Sonarr, and choose what each hunts for", Icons.Server, "add", Page.Instances),
        Entry("Account", "Your password, second step, passkeys and sessions", Icons.User, "two-factor 2fa login", Page.SettingsGroup("account")),
        Entry("Connections", "Usenet providers, proxies, download clients, notifications, media servers", Icons.Plug, "vpn sabnzbd nzbget jellyfin plex emby ntfy telegram email webhook", Page.SettingsGroup("connections")),
        Entry("Users and keys", "Who can sign in, API keys and AI keys", Icons.Users, "token", Page.SettingsGroup("access")),
        Entry("Data and backups", "Backups, database, how long records are kept", Icons.Archive, "restore snapshot retention", Page.SettingsGroup("data")),
        Entry("System", "Status, jobs, certificate and the audit log", Icons.Gauge, "version", Page.SettingsGroup("system")),
        Entry("Logs", "Predatarr's own log, live", Icons.Log, "error", Page.Logs),
        Entry("The app", "What it shows, look, notifications and the server", Icons.Gear, "theme dark sign out hide home pages start", Page.Setup),
    ),
)

fun Shell.open(page: Page) = if (page == Page.Nzbs(0)) { place = 1; go(Page.Library) } else go(page)

/** Every page there is, and a search over them, the titles of the library, the instances and the targets. */
@Composable
fun MenuPage() = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val settings = settings
    var q by rememberSaveable { mutableStateOf("") }
    TopBar("All pages", { shell.back() })
    SearchBar(q, "Go to a page or a title") { q = it }
    val asked = q.trim().lowercase()
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
        val views = rememberLoaded<List<SavedView>>("views", Topic.SETUP) { get("views") }.value.orEmpty().filter { if (asked.isEmpty()) it.sidebar else asked in it.name.lowercase() }
        if (views.isNotEmpty()) Card(spacing = 0.dp, title = "Your views") { for (one in views) NavRow(one.name, null, Icons.Bookmark) { shell.findings = FindingsView.of(one.query); shell.go(Page.Findings) } }
        if (asked.isEmpty()) {
            for ((name, entries) in menu) entries.filter { settings.shows(it.page) }.let { shown -> if (shown.isNotEmpty()) Card(spacing = 0.dp, title = name) { for (entry in shown) EntryRow(entry) } }
            TextButton("Choose which pages are shown") { shell.go(Page.PagesShown) }
        } else {
            val all = menu.flatMap { it.second }
            val found = all.filter { it.name.lowercase().startsWith(asked) } + all.filter { !it.name.lowercase().startsWith(asked) && "${it.name} ${it.hint} ${it.words}".lowercase().split(' ', ',').any { word -> word.startsWith(asked) } }
            if (found.isNotEmpty()) Card(spacing = 0.dp, title = "Pages") { for (entry in found) EntryRow(entry) }
            val instances = rememberLoaded<List<Instance>>("instances", Topic.INSTANCES) { get("instances") }.value.orEmpty().filter { asked in it.name.lowercase() }
            val targets = rememberLoaded<List<Named>>("target names", Topic.SETUP) { get("targets") }.value.orEmpty().filter { asked in it.name.lowercase() }
            if (instances.isNotEmpty() || targets.isNotEmpty()) Card(spacing = 0.dp, title = "Instances and targets") {
                for (one in instances) NavRow(one.name, app(one.kind), Icons.Server) { shell.go(Page.OneInstance(one.id)) }
                for (one in targets) NavRow(one.name, "Target", Icons.Aim) { shell.go(Page.OneTarget(one.id)) }
            }
            var settled by remember { mutableStateOf("") }
            LaunchedEffect(asked) { delay(250); settled = asked }
            if (settled.length >= 2) {
                val titles = rememberLoaded<Shelf>("matches $settled") { get("library", "q" to settled, "sort" to "match", "limit" to 6) }.value
                if (titles != null && titles.items.isNotEmpty()) Card(spacing = 0.dp, title = "Library") {
                    for (title in titles.items) NavRow(title.title + (title.year?.let { " ($it)" } ?: ""), title.instanceName, mediaIcon(title.media)) { shell.go(Page.OneTitle(title.id)) }
                    if (titles.total > titles.items.size) NavRow("All ${number(titles.total)} in the library", null, Icons.Library) { shell.place = 0; shell.shelf = ShelfView(q = settled); shell.go(Page.Library) }
                }
            }
            Card(spacing = 0.dp) { NavRow("Search the findings for “${q.trim()}”", null, Icons.Hunt) { shell.findings = FindingsView(q = q.trim()); shell.go(Page.Findings) } }
        }
    }
}

@Composable
private fun EntryRow(entry: Entry) {
    val shell = shell
    NavRow(entry.name, entry.hint, entry.icon) { if (entry.page == Page.Library) shell.place = 0; shell.open(entry.page) }
}

/** The page of the app for an address of the web interface, which is what the server speaks of. */
fun pageOf(address: String): Page {
    val path = address.substringBefore('#').substringBefore('?').trim('/')
    val steps = path.split('/')
    val id = steps.getOrNull(1)?.toLongOrNull()
    val asked = address.substringAfter('?', "").substringBefore('#').split('&').associate { it.substringBefore('=') to it.substringAfter('=', "") }
    return when (steps[0]) {
        "library" -> if (id != null) Page.OneTitle(id) else Page.Library
        "nzb-library" -> Page.Nzbs(0)
        "moments" -> Page.Moments
        "storage" -> Page.Storage
        "streams" -> Page.Streams
        "findings" -> asked["item"]?.toLongOrNull()?.let { Page.OneItem(it) } ?: Page.Findings
        "stuck" -> Page.Stuck(asked["instance"]?.toLongOrNull())
        "targets" -> if (id != null) Page.OneTarget(id) else Page.Targets
        "activity" -> Page.Activity
        "history" -> Page.History
        "downloads" -> if (steps.size > 1) Page.Claims else Page.Downloads
        "film-series" -> Page.FilmSeries()
        "upcoming" -> Page.Upcoming
        "discovery" -> Page.Rules
        "add" -> Page.FindTitle("movie")
        "indexers" -> when (steps.getOrNull(1)) {
            "search" -> Page.FindRelease()
            "sync" -> Page.IndexSync
            "filter" -> Page.ReleaseFilter
            "cache" -> Page.Cache
            "stats" -> Page.IndexerStats
            "requests" -> Page.Requests()
            "clients" -> Page.Clients
            "import" -> Page.IndexerImport
            else -> Page.Indexers
        }
        "titles" -> Page.Names
        "smart-indexing" -> if (steps.size > 1) Page.AnswerStats else Page.Flow
        "instances" -> if (id == null) Page.Instances else when {
            asked["edit"] == "1" -> Page.EditInstance(id)
            asked["tab"] == "assignments" -> Page.InstanceTargets(id)
            asked["tab"] == "settings" -> Page.InstanceSettings(id)
            asked["tab"] == "preflight" -> Page.InstanceChecks(id)
            else -> Page.OneInstance(id)
        }
        "settings" -> Page.SettingsGroup(address.substringAfter("#settings-", "").ifEmpty { steps.getOrNull(1) ?: "" })
        "logs" -> Page.Logs
        else -> Page.Start
    }
}
