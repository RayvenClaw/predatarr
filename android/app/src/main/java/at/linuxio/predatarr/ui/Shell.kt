package at.linuxio.predatarr.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import at.linuxio.predatarr.App
import at.linuxio.predatarr.Home
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Found
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.Settings
import at.linuxio.predatarr.data.Untrusted
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

@Serializable
sealed interface Page {
    /** One of the four at the lower edge. */
    @Serializable sealed interface Tab : Page

    @Serializable data object Start : Tab
    @Serializable data object Findings : Tab
    @Serializable data object Downloads : Tab
    @Serializable data object Library : Tab

    @Serializable data class OneItem(val id: Long) : Page
    @Serializable data class OneTitle(val id: Long) : Page
    @Serializable data class OneInstance(val id: Long) : Page
    @Serializable data object Problems : Page
    @Serializable data object Upcoming : Page
    @Serializable data object Activity : Page
    @Serializable data class FindTitle(val kind: String) : Page
    @Serializable data class AddTitle(val found: Found, val presets: List<at.linuxio.predatarr.data.gen.CollectionPreset> = emptyList()) : Page
    @Serializable data class FindRelease(val q: String = "", val kind: String = "search") : Page
    @Serializable data object Menu : Page
    @Serializable data class Nzbs(val folder: Long) : Page
    @Serializable data object Moments : Page
    @Serializable data object Storage : Page
    @Serializable data object Streams : Page
    @Serializable data class Watch(val start: at.linuxio.predatarr.ui.Start) : Page
    @Serializable data class Stuck(val instance: Long? = null) : Page
    @Serializable data object Targets : Page
    @Serializable data class OneTarget(val id: Long? = null, val copy: Long? = null) : Page
    @Serializable data object History : Page
    @Serializable data object Claims : Page
    @Serializable data class FilmSeries(val q: String = "") : Page
    @Serializable data object Rules : Page
    @Serializable data class OneRule(val id: Long? = null) : Page
    @Serializable data object Indexers : Page
    @Serializable data class OneIndexer(val id: Long? = null, val from: String? = null) : Page
    @Serializable data object IndexerImport : Page
    @Serializable data object Clients : Page
    @Serializable data class Requests(val indexer: Long? = null) : Page
    @Serializable data class ArrRequest(val id: Long) : Page
    @Serializable data object IndexSync : Page
    @Serializable data object ReleaseFilter : Page
    @Serializable data object Cache : Page
    @Serializable data object IndexerStats : Page
    @Serializable data object Flow : Page
    @Serializable data object AnswerStats : Page
    @Serializable data object Names : Page
    @Serializable data object Instances : Page
    @Serializable data class EditInstance(val id: Long? = null) : Page
    @Serializable data class InstanceSettings(val id: Long) : Page
    @Serializable data class InstanceTargets(val id: Long) : Page
    @Serializable data class InstanceChecks(val id: Long) : Page
    @Serializable data class InstanceLinks(val id: Long) : Page
    @Serializable data class SettingsGroup(val id: String) : Page
    /** A provider, proxy, download client, channel or media server; a new one without [id]. */
    @Serializable data class Service(val kind: String, val id: Long? = null) : Page
    @Serializable data object Logs : Page
    @Serializable data object Setup : Page
    @Serializable data object Alerts : Page
    @Serializable data object HomeParts : Page
    @Serializable data object PagesShown : Page
    @Serializable data object Server : Page
    @Serializable data object About : Page
    @Serializable data class OneLicence(val at: Int) : Page
}

/** What the player plays. */
@Serializable
sealed interface Start {
    /** One of the NZB library, from [at] on if that is said. */
    @Serializable data class Entry(val id: Long, val at: Long? = null) : Start
    /** A file that a manual search has left. */
    @Serializable data class Kept(val key: String) : Start
    /** A result of a search, and others of the same release to take if it fails. */
    @Serializable data class Result(val indexer: Long, val token: String, val others: List<Copy> = emptyList(), val search: String? = null, val row: Long? = null) : Start
    @Serializable data class Copy(val indexer: Long, val token: String)
    /** A moment of a video. */
    @Serializable data class Moment(val id: Long) : Start
    /** A stream that runs already. */
    @Serializable data class Running(val id: String) : Start
}

/** A page where it lies. The key belongs to what the page remembers, e.g. how far it was scrolled. */
@Serializable
data class Spot(val page: Page, val key: String, val depth: Int = 0)

/** The pages that lie on each other. The start page is always the lowest. */
@Stable
class Nav(spots: List<Spot> = listOf(spot(Page.Start, 0, 0))) {
    private val stack = mutableStateListOf<Spot>().apply { addAll(spots) }
    private var number = spots.size
    val spots: List<Spot> get() = stack
    val top get() = stack.last()
    val depth get() = stack.size

    /** Counts taps on the tab that is shown already: it goes back to its top. */
    var again by mutableIntStateOf(0)
        private set

    fun go(page: Page) {
        if (page is Page.Tab) return choose(page)
        if (page == top.page) return
        stack += spot(page, ++number, stack.size)
    }

    /** Takes the place of the page that is shown, e.g. the new title that of its form. */
    fun swap(page: Page) {
        stack += spot(page, ++number, stack.size - 1)
        stack.removeAt(stack.size - 2)
    }

    fun choose(tab: Page.Tab) {
        if (top.page == tab) {
            again++
            return
        }
        stack.clear()
        stack += spot(Page.Start, 0, 0)
        if (tab != Page.Start) stack += spot(tab, 0, 0)
    }

    fun back(): Boolean {
        if (stack.size < 2) return false
        stack.removeAt(stack.lastIndex)
        return true
    }

    companion object {
        private fun spot(page: Page, number: Int, depth: Int) = Spot(page, if (page is Page.Tab) page.toString() else "$number", depth)
        val saver = Saver<Nav, String>({ Json.encodeToString(it.spots) }, { Nav(Json.decodeFromString<List<Spot>>(it)) })
    }
}

data class Toast(val text: String, val action: String? = null, val onAction: () -> Unit = {})

class Question(
    val title: String, val text: String, val yes: String, val no: String = "Cancel", val danger: Boolean = false,
    /** Something that can be chosen with it, chosen at first. */
    val option: String? = null, val onYes: (option: Boolean) -> Unit,
)

/** What every page needs to do something. */
@Stable
class Shell(val app: App, val nav: Nav, private val scope: CoroutineScope, val clock: () -> Long = { System.currentTimeMillis() / 1000 }) {
    var toast by mutableStateOf<Toast?>(null)
    var question by mutableStateOf<Question?>(null)
    /** A film has the whole screen. */
    var full by mutableStateOf(false)
    /** The sheet behind the plus sign. */
    var adding by mutableStateOf(false)

    /** Goes up whenever the app comes back to the front: what it shows may be old. */
    var returns by mutableIntStateOf(0)

    /** Why the server does not let the app in any more: its key was deleted, or its certificate is another one. */
    var shut by mutableStateOf<IOException?>(null)

    /** What the lists show. They keep it while somebody looks at something else. */
    var findings by mutableStateOf(FindingsView())
    var shelf by mutableStateOf(ShelfView())
    var finding by mutableStateOf(Finding())
    var downloads by mutableIntStateOf(0)
    /** What of the library is shown: the titles, the NZBs or the moments. */
    var place by mutableIntStateOf(0)

    val home: Home get() = app.home.value ?: throw IllegalStateException("nobody has signed in")
    val api: Api get() = home.api

    fun go(page: Page) = nav.go(page)

    /** The page that has something on it which would be lost, by its key. */
    var unsaved by mutableStateOf<String?>(null)

    fun back(): Boolean {
        if (unsaved != nav.top.key) return nav.back()
        question = Question("Leave without saving?", "What you have changed on this page is lost.", "Leave", "Stay", danger = true) { unsaved = null; nav.back() }
        return true
    }

    /** Closes the page [from] a late answer to it, but never the one somebody has gone to meanwhile. */
    fun leave(from: Spot) {
        if (nav.top.key == from.key) { unsaved = null; nav.back() }
    }

    fun say(text: String) { toast = Toast(text) }

    private var works by mutableIntStateOf(0)
    /** Something is being done just now. */
    val busy get() = works > 0

    /** Does something, and says why if it does not work. */
    fun run(work: suspend () -> Unit) = scope.launch {
        works++
        try {
            work()
        } catch (e: IOException) {
            if (!noted(e)) say(e.message ?: "That did not work.")
        } finally {
            works--
        }
    }

    /** Whether it is something that only signing in again helps with. */
    fun noted(e: IOException): Boolean = (e is Untrusted || e is Refused && e.status == 401).also { if (it) shut = e }

    /** What was loaded lately: whoever comes back to a page finds it there at once, and sees it renewed. */
    private val kept = object : LinkedHashMap<String, Any>(32, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Any>) = size > 40
    }

    @Suppress("UNCHECKED_CAST")
    internal fun <T : Any> kept(key: String, make: () -> T): T = kept.getOrPut(key, make) as T

    /** Another server has nothing in common with the last one. */
    fun anew() {
        kept.clear()
        shut = null
        findings = FindingsView()
        shelf = ShelfView()
        finding = Finding()
        downloads = 0
        place = 0
        nav.choose(Page.Start)
    }
}

val LocalShell = staticCompositionLocalOf<Shell> { error("no shell") }
/** The page one is in, also while it leaves. */
val LocalSpot = staticCompositionLocalOf<Spot> { error("no page") }
val LocalSettings = compositionLocalOf { Settings() }

/** The time in seconds, renewed twice a minute. */
val LocalNow = compositionLocalOf<Long> { error("no time") }

val shell: Shell @Composable @ReadOnlyComposable get() = LocalShell.current
val spot: Spot @Composable @ReadOnlyComposable get() = LocalSpot.current
val settings: Settings @Composable @ReadOnlyComposable get() = LocalSettings.current
val now: Long @Composable @ReadOnlyComposable get() = LocalNow.current

/** What is being chosen: it survives a turned phone and an app that was put aside. */
@Composable
inline fun <reified T : Any> rememberDraft(vararg keys: Any?, crossinline initial: () -> T): MutableState<T> = rememberSaveable(
    *keys, stateSaver = Saver<T, String>({ Json.encodeToString(it) }, { Json.decodeFromString<T>(it) }),
) { mutableStateOf(initial()) }
