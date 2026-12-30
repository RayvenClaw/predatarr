package at.linuxio.predatarr

import androidx.activity.ComponentActivity
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import at.linuxio.predatarr.data.Item
import at.linuxio.predatarr.data.Named
import at.linuxio.predatarr.data.Shelf
import at.linuxio.predatarr.data.SignIn
import at.linuxio.predatarr.data.Untrusted
import at.linuxio.predatarr.ui.Frame
import at.linuxio.predatarr.ui.Nav
import at.linuxio.predatarr.ui.Page
import at.linuxio.predatarr.ui.Shell
import at.linuxio.predatarr.ui.menu
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import java.io.File
import kotlinx.coroutines.runBlocking
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Opens every page, with answers that have everything in them, and with answers that have as little as the server may send. */
@OptIn(ExperimentalRoborazziApi::class)
@RunWith(AndroidJUnit4::class)
class TourTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val app: App = ApplicationProvider.getApplicationContext()
    private val pictures = System.getProperty("screenshots").orEmpty()

    companion object {
        /** Those of the menu, and what they lead to. */
        val pages = listOf(Page.Start) + menu.flatMap { it.second }.map { it.page } + listOf(
            Page.OneItem(1), Page.OneTitle(1), Page.OneInstance(1), Page.Problems, Page.Nzbs(2), Page.OneTarget(1), Page.OneTarget(), Page.OneRule(1), Page.OneRule(), Page.OneIndexer(1), Page.OneIndexer(),
            Page.ArrRequest(1), Page.EditInstance(1), Page.EditInstance(), Page.InstanceSettings(1), Page.InstanceTargets(1), Page.InstanceChecks(1), Page.InstanceLinks(1),
        ) + listOf("password", "sessions", "usenet", "proxies", "download-clients", "notifications", "media-servers", "users", "api-keys", "ai-keys", "backup", "snapshots", "storage", "retention", "updates", "status", "install", "audit").map { Page.SettingsGroup(it) } +
            listOf("usenet", "proxies", "download-clients", "notifications", "media-servers").flatMap { listOf(Page.Service(it, 1), Page.Service(it)) } + listOf(Page.Alerts, Page.Server, Page.About, Page.HomeParts, Page.PagesShown)
    }

    private fun tour(made: Example.Made, name: String) = Example().use { example ->
        example.made = made
        app.enter(example.link, Example.KEY)
        go(pages, name)
    }

    private fun go(pages: List<Page>, name: String, wait: Int = 6, wrong: List<String> = listOf("was not understood", "Nothing to show", "There is no /")) {
        lateinit var shell: Shell
        rule.setContent {
            val scope = rememberCoroutineScope()
            shell = remember { Shell(app, Nav(), scope) { Example.NOW } }
            Frame(shell)
        }
        val faults = mutableListOf<String>()
        pages.forEachIndexed { i, page ->
            rule.runOnUiThread { shell.go(page) }
            repeat(wait) { Thread.sleep(15); rule.waitForIdle() }
            for (words in wrong) for (node in rule.onAllNodes(hasText(words, substring = true)).fetchSemanticsNodes()) faults += "$page: ${node.config.getOrNull(SemanticsProperties.Text)?.joinToString()}"
            if (pictures.isNotEmpty()) captureScreenRoboImage(File(pictures, "$name-${"%02d".format(i)}-${"$page".replace(Regex("[^A-Za-z0-9]+"), "-").trim('-')}.png").path)
        }
        assertEquals("", faults.distinct().joinToString("\n"))
    }

    @Test fun `every page opens`() = tour(Example.Made.FULL, "full")
    @Test fun `every page opens on a server that is still empty`() = tour(Example.Made.BARE, "bare")

    /** What stands below each other in a card, or in two cards of a page, begins at one edge. */
    @Test fun `words of a page begin at one edge`() = Example().use { example ->
        example.made = Example.Made.FULL
        app.enter(example.link, Example.KEY)
        lateinit var shell: Shell
        rule.setContent {
            val scope = rememberCoroutineScope()
            shell = remember { Shell(app, Nav(), scope) { Example.NOW } }
            Frame(shell)
        }
        val alike = listOf(
            Page.Storage to listOf("3.0 GB in 3 files", "The Glass Harbour"),
            Page.IndexSync to listOf("How much", "Nothing is written to the instance."),
            Page.Claims to listOf("Files compared", "release_title"),
            Page.OneTitle(1) to listOf("overview", "source 0.5 · source 2 1.5"),
        )
        val faults = mutableListOf<String>()
        for ((page, words) in alike) {
            rule.runOnUiThread { shell.go(page) }
            repeat(8) { Thread.sleep(15); rule.waitForIdle() }
            val at = words.associateWith { rule.onAllNodes(hasText(it), useUnmergedTree = true).onFirst().fetchSemanticsNode().positionInRoot.x }
            if (at.values.max() - at.values.min() > 1f) faults += "$page: $at"
        }
        assertEquals("", faults.joinToString("\n"))
    }

    /** With the same server and arguments as [ServerTest]. The key it makes is deleted at the end. */
    @Test fun `every page opens on a server that runs`() {
        fun given(name: String) = System.getProperty(name).orEmpty()
        assumeTrue("no server was named", given("server").isNotEmpty())
        val server = given("server").toHttpUrl()
        val (link, key) = runBlocking {
            val pin = try { SignIn(server, null).probe(); null } catch (e: Untrusted) { e.seen.pin }
            SignIn(server, pin).apply { probe() }.password(given("serverUser"), given("serverPassword"), "Test tour")!!
        }
        app.enter(link, key)
        val api = app.home.value!!.api
        try {
            val there = runBlocking {
                suspend fun ids(path: String) = api.get<List<Named>>(path).take(2).map { it.id }
                api.get<at.linuxio.predatarr.data.Page<Item>>("items", "status" to "ok,violation,missing,unknown,excluded,ignored", "limit" to 8).items.map { Page.OneItem(it.id) } +
                    api.get<Shelf>("library", "limit" to 20).items.map { Page.OneTitle(it.id) } + ids("targets").map { Page.OneTarget(it) } + ids("indexers").map { Page.OneIndexer(it) } + ids("discovery/rules").map { Page.OneRule(it) } +
                    ids("instances").flatMap { listOf(Page.OneInstance(it), Page.EditInstance(it), Page.InstanceSettings(it), Page.InstanceTargets(it), Page.InstanceChecks(it), Page.InstanceLinks(it)) } +
                    listOf("usenet" to "usenet/providers", "proxies" to "proxies", "download-clients" to "download-clients", "notifications" to "notifications", "media-servers" to "media-servers").flatMap { (kind, path) -> ids(path).map { Page.Service(kind, it) } }
            }
            go(pages.filter { page -> Regex("=[1-9]") !in "$page" } + there, "real", 30, listOf("was not understood"))
        } finally { runBlocking { api.delete("api-keys/${link.keyId}") } }
    }

    /** Taps all there is on [some] pages, one after the other, and what then opens over the page too. The example server says what the real one would refuse. */
    private fun poke(some: List<Page>) = Example().use { example ->
        example.made = Example.Made.FULL
        app.enter(example.link, Example.KEY)
        lateinit var shell: Shell
        val nav = Nav()
        rule.setContent {
            val scope = rememberCoroutineScope()
            shell = remember { Shell(app, nav, scope) { Example.NOW } }
            Frame(shell)
        }
        fun settle() = repeat(3) { Thread.sleep(8); rule.waitForIdle() }
        fun things() = rule.onAllNodes(hasClickAction() and isEnabled())
        fun words(at: Int) = things()[at].fetchSemanticsNode().config.let { it.getOrNull(SemanticsProperties.ContentDescription).orEmpty() + it.getOrNull(SemanticsProperties.Text).orEmpty().map { t -> t.text } }.joinToString(" ")
        for (page in some) {
            fun anew() { rule.runOnUiThread { shell.question = null; shell.unsaved = null; shell.go(Page.About); shell.go(page) }; settle(); settle() }
            anew()
            val n = things().fetchSemanticsNodes().size
            for (i in 0 until n) {
                if (i >= things().fetchSemanticsNodes().size) anew()
                if (i >= things().fetchSemanticsNodes().size) break
                val name = words(i)
                // these leave the app
                if (name in setOf("Back", "Sign out")) continue
                try {
                    things()[i].performSemanticsAction(SemanticsActions.OnClick); settle()
                    // a sheet or a question: its last button does the deed
                    val now = things().fetchSemanticsNodes().size
                    if (nav.top.page == page && now > 0 && now != n) { things()[now - 1].performSemanticsAction(SemanticsActions.OnClick); settle() }
                } catch (e: Throwable) { throw AssertionError("$page: tapped \"$name\"", e) }
                anew()
            }
        }
    }

    @Test fun `whatever is tapped, the server understands it (1)`() = poke(pages.filterIndexed { i, _ -> i % 4 == 0 })
    @Test fun `whatever is tapped, the server understands it (2)`() = poke(pages.filterIndexed { i, _ -> i % 4 == 1 })
    @Test fun `whatever is tapped, the server understands it (3)`() = poke(pages.filterIndexed { i, _ -> i % 4 == 2 })
    @Test fun `whatever is tapped, the server understands it (4)`() = poke(pages.filterIndexed { i, _ -> i % 4 == 3 })
}
