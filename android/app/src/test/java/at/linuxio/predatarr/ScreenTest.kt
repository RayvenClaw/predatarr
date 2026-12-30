package at.linuxio.predatarr

import androidx.activity.ComponentActivity
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.filterToOne
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import at.linuxio.predatarr.data.Theme
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.ui.Frame
import at.linuxio.predatarr.ui.Kind
import at.linuxio.predatarr.ui.Nav
import at.linuxio.predatarr.ui.Page
import at.linuxio.predatarr.ui.Shell
import at.linuxio.predatarr.ui.Start
import at.linuxio.predatarr.ui.first
import at.linuxio.predatarr.ui.menu
import at.linuxio.predatarr.ui.sections
import at.linuxio.predatarr.ui.settingGroups
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import java.io.File
import java.util.Locale
import java.util.TimeZone
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RuntimeEnvironment

/** The app as somebody uses it: by what can be read on the screen, and by touching it, with a server that answers. */
@OptIn(ExperimentalRoborazziApi::class, ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class ScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val app: App = ApplicationProvider.getApplicationContext()
    private val pictures = System.getProperty("screenshots").orEmpty()
    private val example = Example()
    private lateinit var shell: Shell
    private val nav = Nav()

    @Before fun start() {
        Locale.setDefault(Locale.forLanguageTag("en-GB"))
        TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
    }

    @After fun end() = example.close()

    private fun open(signedIn: Boolean = true) {
        if (signedIn) app.enter(example.link, Example.KEY)
        rule.setContent {
            val scope = rememberCoroutineScope()
            shell = remember { Shell(app, nav, scope) { Example.NOW } }
            Frame(shell)
        }
        rule.waitForIdle()
    }

    private fun shot(name: String) {
        settle()
        if (pictures.isNotEmpty()) captureScreenRoboImage(File(pictures, "$name.png").path)
    }

    /** Answers and posters come from another thread. */
    private fun settle() {
        rule.waitForIdle()
        repeat(8) { Thread.sleep(25); rule.waitForIdle() }
    }

    private fun go(page: Page) {
        rule.runOnUiThread { shell.go(page) }
        settle()
    }

    private fun see(text: String) = rule.waitUntilAtLeastOneExists(hasText(text, substring = true), 5000)
    private fun gone(text: String) = rule.waitUntilDoesNotExist(hasText(text, substring = true), 5000)

    private fun tap(text: String, last: Boolean = false) {
        see(text)
        val nodes = rule.onAllNodes(hasText(text, substring = true) and hasClickAction())
        (if (last) nodes.onLast() else nodes.onFirst()).let { runCatching { it.performScrollTo() }; it.performClick() }
        rule.waitForIdle()
    }

    private fun press(description: String) { rule.onAllNodesWithContentDescription(description).onLast().performClick(); rule.waitForIdle() }

    private fun type(field: String, text: String) {
        rule.onNode(hasSetTextAction() and hasContentDescription(field)).performTextReplacement(text)
        rule.waitForIdle()
    }

    private fun ordered(what: String): String {
        rule.waitUntil("nobody has sent $what, only ${example.orders}", 5000) { example.orders.any { it.first == what } }
        return example.orders.last { it.first == what }.second
    }

    @Test fun `from an address to the start page`() {
        open(signedIn = false)
        see("Connect to your Predatarr")
        shot("01-connect")
        type("Address", "http://${example.address.substringAfter("//")}")
        tap("Continue")
        see("only connects over https")
        type("Address", example.address)
        tap("Continue")
        see("Is this your server?")
        see("whether ${example.address.toHttpUrl().host} is really yours")
        assertEquals("nothing may be sent before somebody has compared", 0, example.asked.size)
        shot("02-certificate")
        tap("It is the same")
        see("Sign in")
        type("User name", "bert")
        type("Password", "wrong")
        shot("03-sign-in")
        tap("Sign in")
        see("The name or the password is not right.")
        type("Password", "right")
        tap("Sign in")
        see("Second step")
        type("Code", "123456")
        shot("04-code")
        tap("Continue")
        see("downloads to review")
        assertEquals(3L, app.store.account!!.link.keyId)
        assertFalse("the key may not lie there open", app.store.account!!.sealed.contains(Example.KEY))
    }

    @Test fun `a synced library of skipped titles does not count as never synced`() {
        example.stats = """[{"instance_id":1,"total":13,"statuses":{"excluded":13}}]"""
        open()
        see("Nothing to check, every title is skipped")
    }

    @Test fun `the start page leads to what it counts`() {
        open()
        see("to fix, 35 without a file")
        shot("10-home")
        rule.onNode(hasText("Latest in the library")).performScrollTo()
        shot("11-home-below")
        tap("downloads to review")
        see("Import a better download")
        shot("20-downloads")
        tap("Home")
        press("Add")
        shot("12-add")
    }

    @Test fun `a proposal is approved after a question, and dismissed`() {
        open()
        go(Page.Downloads)
        see("Better: has the wanted audio language")
        tap("Import", last = true)
        see("imports the selected files")
        shot("21-question")
        assertTrue("nothing may happen before the answer", example.orders.isEmpty())
        tap("Import", last = true)
        ordered("POST /queue/actions/7/approve")
        see("It will be imported in a moment.")
        tap("Dismiss")
        tap("Dismiss", last = true)
        ordered("POST /queue/actions/7/dismiss")
    }

    @Test fun `a download in the queue is removed, and a dismissal taken back`() {
        open()
        go(Page.Downloads)
        tap("Queue")
        see("Not better than the current file")
        tap("All", last = true)
        see("3.0 GB")
        shot("22-queue")
        tap("Salt.and.Starlight")
        see("Not better than the current file")
        shot("23-queue-entry")
        tap("Remove")
        see("Remove this download?")
        tap("Remove", last = true)
        assertEquals("""{"decision":"remove"}""", ordered("POST /queue/entries/1/73/decide"))
        tap("Past")
        see("Remove a failed download")
        shot("24-past")
        tap("Copper.Valley")
        tap("Undo the dismissal")
        ordered("POST /queue/actions/4/undismiss")
    }

    @Test fun `findings are filtered, chosen and hunted`() {
        open()
        go(Page.Findings)
        see("A Letter from the North")
        shot("30-findings")
        tap("Meets target")
        see("Night Train to Trieste")
        type("Search the findings", "glass")
        gone("Night Train to Trieste")
        see("The Glass Harbour (2024)")
        type("Search the findings", "")
        see("Paper Moons over Vienna")
        rule.onAllNodes(hasText("Paper Moons over Vienna", substring = true) and hasClickAction()).onFirst().performTouchInput { longClick() }
        tap("The Glass Harbour")
        shot("31-chosen")
        press("Hunt the 2 chosen")
        assertEquals("""{"action":"hunt","item_ids":[13,12]}""", ordered("POST /items/actions"))
        see("2 items queued to be searched.")
        tap("Filter")
        shot("32-filter")
        rule.onNode(hasText("Audio") and hasClickAction()).performClick()
        rule.waitUntil("the kind is asked for", 5000) { example.asked.any { it.url.queryParameter("kind") == "audio" } }
    }

    @Test fun `an item says why, and can be ignored and not ignored`() {
        open()
        go(Page.OneItem(11))
        see("Choice 2: subtitles, all of")
        shot("33-item")
        see("German: no")
        see("original (Swedish): yes")
        rule.onNode(hasText("Is a better release out there?")).performScrollTo()
        shot("34-item-below")
        see("A fix is out there.")
        tap("Take this release")
        ordered("POST /items/11/release-check/take")
        see("The release was taken. The timeline follows the download.")
        press("Ignore")
        tap("Ignore", last = true)
        assertEquals("""{"action":"ignore","item_ids":[11]}""", ordered("POST /items/actions"))
        tap("Undo")
        rule.waitUntil("it is taken back", 5000) { example.orders.last().second == """{"action":"unignore","item_ids":[11]}""" }
    }

    @Test fun `the library is searched, and a season hunted`() {
        open()
        go(Page.Library)
        see("10 titles")
        shot("40-library")
        tap("Movies")
        see("5 titles")
        type("Search the library", "lighthouse")
        see("Not in the library")
        tap("Movies")
        see("1 title")
        tap("The Lighthouse Keepers")
        see("Two sisters keep")
        shot("41-series")
        tap("Season 2")
        see("6. The Ice")
        rule.onNode(hasText("Hunt this season")).performScrollTo()
        shot("42-season")
        tap("Hunt this season")
        see("That takes 1 search of your limit.")
        assertTrue("\"dry_run\":true" in ordered("POST /items/group-hunt"))
        tap("Hunt", last = true)
        rule.waitUntil("the hunt itself", 5000) { example.orders.last { it.first == "POST /items/group-hunt" }.second == """{"instance_id":2,"series_arr_id":1,"season":2}""" }
        go(Page.OneTitle(22))
        see("The Glass Harbour")
        shot("43-movie")
    }

    @Test fun `a movie is added with what was chosen`() {
        open()
        go(Page.FindTitle("movie"))
        type("Name of the movie", "glass harbour")
        rule.mainClock.advanceTimeBy(1000)
        see("The Glass Harbour Returns")
        shot("50-lookup")
        tap("The Glass Harbour Returns")
        see("Quality profile")
        tap("Ultra HD")
        shot("51-add-title")
        rule.onAllNodes(hasText("Add") and hasClickAction()).onLast().let { runCatching { it.performScrollTo() }; it.performClick() }
        assertEquals("""{"instance_id":1,"quality_profile_id":6,"root_folder":"/media/one","minimum_availability":"released","search_on_add":true,"tmdb_id":9002}""", ordered("POST /lookup/add"))
        see("was added")
    }

    @Test fun `a release is found and sent on`() {
        open()
        go(Page.FindRelease())
        type("Search your indexers", "glass harbour")
        rule.onNode(hasSetTextAction()).performImeAction()
        see("1 failed")
        see("34 seeding")
        shot("52-releases")
        tap("1080p.WEB.H264-OTHER")
        see("Copy the name")
    }

    @Test fun `a release of Usenet goes to the client by its token`() {
        open()
        go(Page.FindRelease())
        type("Search your indexers", "glass harbour")
        rule.onNode(hasSetTextAction()).performImeAction()
        tap("GERMAN.DL.1080p")
        tap("Send on")
        see("SABnzbd")
        shot("53-send")
        tap("SABnzbd")
        assertEquals("""{"indexer":5,"target":{"kind":"client","id":1},"token":"tok.en-1"}""", ordered("POST /search/send"))
        see("Sent.")
    }

    @Test fun `upcoming titles are approved`() {
        open()
        go(Page.Upcoming)
        see("Moonlit Cartographers")
        shot("60-upcoming")
        tap("Moonlit Cartographers")
        see("Adds the series")
        shot("61-candidate")
        tap("Add to Sonarr")
        assertEquals("""{"action":"approve","ids":[501]}""", ordered("POST /discovery/actions"))
    }

    @Test fun `a newer version is told on the start page, and the check is switched off`() {
        example.other["GET /system/updates"] = Example.json(Example.UPDATES.format("\"6.5.0\""))
        example.other["GET /system/updates/notes"] = Example.json("""{"available":[{"version":"6.5.0","date":"2026-12-28","url":"https://example.org","notes":"## New\n\n- **A thing** for the *arr"}],"installed":[]}""")
        example.other["PUT /system/updates"] = Example.json(Example.UPDATES.format("null"))
        open()
        tap("Version 6.5.0 is available")
        see("New in 6.5.0")
        see("A thing for the *arr")
        tap("Check for new versions")
        assertEquals("""{"enabled":false}""", ordered("PUT /system/updates"))
    }

    @Test fun `an instance is paused, and the other pages open`() {
        open()
        go(Page.OneInstance(1))
        see("Searches this hour")
        see("4 of 20")
        shot("70-instance")
        tap("Pause")
        ordered("POST /instances/1/pause")
        go(Page.Activity)
        see("Fixed in the last 14 days")
        shot("71-activity")
        go(Page.Problems)
        see("Example indexer is failing")
        shot("72-problems")
        go(Page.Setup)
        see("Notifications")
        shot("80-settings")
        go(Page.Alerts)
        shot("81-notifications")
        go(Page.About)
        see("Lucide, ISC")
        shot("82-about")
        tap("Predatarr: GPL")
        see("GNU GENERAL PUBLIC LICENSE")
    }

    @Test fun `signing out deletes the key the app has made`() {
        open()
        go(Page.Server)
        see("signing out deletes it")
        shot("83-server")
        tap("Sign out")
        tap("Sign out", last = true)
        ordered("DELETE /api-keys/3")
        see("Connect to your Predatarr")
        assertNull(app.store.account)
    }

    @Test fun `a key that was deleted leads back to signing in`() {
        open()
        see("downloads to review")
        example.other["GET /items/11"] = Example.fault(401, "unauthorized", "Authentication required.")
        go(Page.OneItem(11))
        see("The key this app had does not work any more.")
        shot("05-signed-out")
    }

    @Test fun `without a connection the last answer stays`() {
        open()
        see("downloads to review")
        example.other["GET /instances"] = Example.fault(500, "internal", "Something broke.")
        app.live.bump(Topic.INSTANCES)
        see("What you see is from before.")
        see("downloads to review")
        example.other["GET /instances/9"] = Example.fault(404, "not_found", "There is no instance 9.")
        go(Page.OneInstance(9))
        see("Nothing to show")
        shot("06-trouble")
    }

    @Test fun `what the server says is shown without asking for it`() {
        open()
        go(Page.Downloads)
        see("To review · 2")
        example.other["GET /queue/actions"] = Example.json("[]")
        app.live.bump(Topic.QUEUE)
        see("Nothing to review")
    }

    @Test fun `dark, and with large letters`() {
        app.store.settings { it.copy(theme = Theme.DARK) }
        open()
        see("downloads to review")
        shot("90-dark-home")
        go(Page.Downloads)
        shot("91-dark-downloads")
        go(Page.OneItem(11))
        shot("92-dark-item")
    }

    @Test fun `parts of the start page are hidden, and are not even asked for`() {
        example.other["GET /watch/continue"] = Example.json("""[{"library_id":4,"name":"Harbour Lights","seconds":600,"duration":3000,"resume_key":"r1","updated_at":1}]""")
        open()
        see("Continue watching")
        tap("Edit this page")
        shot("84-home-parts")
        tap("Continue watching")
        tap("Latest in the library")
        val before = example.asked.size
        press("Back")
        see("downloads to review")
        gone("Harbour Lights")
        gone("Latest in the library")
        settle()
        assertEquals(emptyList<String>(), example.asked.drop(before).map { it.url.encodedPath }.filter { it.endsWith("/watch/continue") || it.endsWith("/library") })
        shot("85-home-shorter")
        go(Page.Setup)
        see("2 hidden")
        shot("86-what-it-shows")
        go(Page.HomeParts)
        tap("Show all")
        press("Back")
        press("Back")
        see("Harbour Lights")
    }

    @Test fun `a hidden page leaves the lists and the bar, and is still found`() {
        open()
        go(Page.Library)
        tap("Moments")
        go(Page.PagesShown)
        for (name in listOf("Moments", "Findings", "Add a movie")) rule.onNode(hasText(name) and hasClickAction()).performScrollTo().performClick()
        shot("87-pages")
        go(Page.Library)
        see("10 titles")
        gone("Moments")
        gone("Findings")
        see("NZB library")
        shot("88-library-without-moments")
        press("Add")
        see("To Sonarr")
        gone("To Radarr")
        rule.runOnUiThread { shell.adding = false }
        go(Page.Menu)
        see("NZB library")
        gone("Spots you saved in videos")
        type("Go to a page or a title", "mome")
        tap("Spots you saved in videos")
        assertEquals(Page.Moments, nav.top.page)
        // everything but the settings themselves can go
        rule.runOnUiThread { app.store.settings { it.copy(hiddenPages = menu.flatMap { (_, entries) -> entries.map { entry -> entry.name } }.toSet() - "The app") } }
        go(Page.Start)
        see("downloads to review")
        gone("Library")
        shot("89-only-home")
        go(Page.Menu)
        see("The app")
    }

    @Test fun `the app opens with the page that was chosen, unless that is hidden`() {
        open()
        go(Page.Setup)
        tap("Library", last = true)
        assertEquals(Page.Library, app.store.settings.value.first)
        app.store.settings { it.copy(hiddenPages = setOf("Library")) }
        assertEquals(Page.Start, app.store.settings.value.first)
        assertEquals("a name stands for one page", menu.flatMap { it.second }.size, menu.flatMap { it.second }.map { it.name }.toSet().size)
    }

    @Test fun `a problem that the start page hides is still told`() {
        app.store.settings { it.copy(watch = true, hiddenParts = setOf("PROBLEMS")) }
        open()
        see("downloads to review")
        rule.waitUntil("the rest counts as seen", 5000) { app.store.told.upcoming == 3 }
        assertEquals(emptySet<String>(), app.store.told.problems)
    }

    @Test fun `large letters`() {
        RuntimeEnvironment.setFontScale(1.8f)
        open()
        see("downloads to review")
        shot("93-large-home")
        go(Page.Findings)
        shot("94-large-findings")
        go(Page.Downloads)
        shot("95-large-downloads")
        go(Page.Library)
        shot("96-large-library")
    }

    @Test fun `only what was changed of an instance is sent, and only once it is right`() {
        open()
        val right = settingGroups.flatMap { it.all }.associate { it.key to when (it.kind) { Kind.SWITCH -> "true"; Kind.ONE -> "\"${it.options.first().first}\""; Kind.ZONE -> "\"\""; Kind.LANGUAGES -> "[\"deu\"]"; Kind.DAYS -> "127"; Kind.CLOCK, Kind.OFFSET -> "0"; else -> "${maxOf(it.least, 1.0).toLong()}" } } +
            sections.mapNotNull { it.key }.associateWith { "true" } + ("window_end" to "60")
        example.other["GET /instances/1"] = Example.json("""{"id":1,"name":"Movies","kind":"radarr","enabled":true,"settings":{${right.entries.joinToString { "\"${it.key}\":${it.value}" }}}}""")
        go(Page.InstanceSettings(1))
        tap("Hunting")
        type("Searches per hour", "5000")
        rule.onNode(hasText("1 field to mend first", substring = true)).assertIsNotEnabled()
        type("Searches per hour", "12")
        tap("Save")
        assertEquals("""{"settings":{"hourly_search_cap":12}}""", ordered("PATCH /instances/1"))
    }

    @Test fun `leaving a form asks first`() {
        open()
        go(Page.OneTarget())
        type("Name", "German")
        press("Back")
        see("Leave without saving?")
        tap("Stay")
        tap("Create the target")
        assertTrue("\"name\":\"German\"" in ordered("POST /targets"))
    }

    @Test fun `a new user has a name and a long password`() {
        open()
        go(Page.SettingsGroup("users"))
        tap("Add a user")
        type("User name", "vera")
        type("Password", "too short")
        rule.onNode(hasText("Add") and hasClickAction()).assertIsNotEnabled()
        type("Password", "a long pass phrase")
        rule.onNode(hasText("Add") and hasClickAction()).performClick()
        assertEquals("""{"password":"a long pass phrase","role":"viewer","username":"vera"}""", ordered("POST /users"))
    }

    @Test fun `a record is kept for ever if the field is empty`() {
        open()
        go(Page.SettingsGroup("retention"))
        see("At most 20,000 of them.")
        example.other["GET /retention"] = Example.json("""{"request_log_days":30,"arr_request_days":7,"indexer_stats_days":365,"filter_stats_days":365,"history_days":365,"outcome_days":365,"hunt_days":90,"queue_action_days":90,"audit_days":365,"log_days":30}""")
        app.live.bump(Topic.SETUP)
        see("90")
        rule.onNode(hasSetTextAction() and hasContentDescription("Hunts, in days")).performScrollTo()
        type("Hunts, in days", "")
        tap("Save")
        val sent = ordered("PUT /retention")
        assertTrue(sent, "\"hunt_days\":null" in sent && "\"audit_days\":365" in sent)
    }

    @Test fun `the password is changed by a person, not by the key`() {
        open()
        go(Page.SettingsGroup("password"))
        type("Password", "right")
        tap("Go on")
        see("Change the password")
        rule.waitUntil("the second step is asked for", 5000) { example.asked.any { it.url.encodedPath.endsWith("/auth/2fa") } }
        val asked = example.asked.last { it.url.encodedPath.endsWith("/auth/2fa") }
        assertEquals("predatarr_session=abc", asked.headers["Cookie"])
        assertNull("the key must not go along", asked.headers["X-Api-Key"])
        go(Page.About)
        ordered("POST /auth/logout")
    }

    @Test fun `a stream that ended is started again, and the app is not busy for ever`() {
        fun stream(phase: String) = Example.json(Sample.answer("POST", "/nzb-library/5/stream", true)!!.second!!.let { text ->
            JsonObject(Json.parseToJsonElement(text).jsonObject + mapOf("id" to JsonPrimitive("s9"), "phase" to JsonPrimitive(phase))).toString()
        })
        example.other["POST /nzb-library/5/stream"] = Example.fault(502, "indexer_unreachable", "The indexer is away.")
        example.other["GET /stream/s9"] = Example.fault(404, "not_found", "No such stream.")
        open()
        go(Page.Watch(Start.Entry(5)))
        see("The indexer is away.")
        example.other["POST /nzb-library/5/stream"] = stream("opening")
        tap("Try again")
        see("This stream has ended")
        example.other["GET /stream/s9"] = stream("opening")
        tap("Start it again")
        see("Preparing the stream")
        settle()
        assertFalse("following the stream is no work that others wait for", shell.busy)
    }

    @Test fun `problems lead to where they can be solved`() {
        open()
        go(Page.Problems)
        tap("Example indexer is failing")
        see("Indexers")
        assertEquals(Page.Indexers, nav.top.page)
    }
}
