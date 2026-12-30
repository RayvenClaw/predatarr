package at.linuxio.predatarr

import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Item
import at.linuxio.predatarr.data.LastSync
import at.linuxio.predatarr.data.gen.Assignments
import at.linuxio.predatarr.data.gen.LogEntry
import at.linuxio.predatarr.data.gen.TagRule
import at.linuxio.predatarr.data.gen.TargetDef
import at.linuxio.predatarr.ui.*
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/** What the pages work out by themselves. */
class RulesTest {
    private fun setting(key: String) = settingGroups.flatMap { it.all }.first { it.key == key }

    @Test fun `a setting keeps to its limits`() {
        val cap = setting("hourly_search_cap")
        assertNull(cap.fault(JsonPrimitive(1000)))
        assertEquals("Between 1 and 1000.", cap.fault(JsonPrimitive(1001)))
        assertEquals("A number is needed here.", cap.fault(null))
        assertEquals("a window without a length", "It has to end at another time than it starts.", faults(mapOf("window_start" to JsonPrimitive(60), "window_end" to JsonPrimitive(60)), "radarr")["window_end"])
    }

    @Test fun `an address needs its scheme, and plain HTTP a yes`() {
        assertNull(addressFault("https://radarr.lan:7878/radarr", false))
        assertNotNull(addressFault("radarr.lan:7878", true))
        assertNotNull(addressFault("http://radarr.lan", false))
        assertNull(addressFault("http://radarr.lan", true))
    }

    @Test fun `versions are compared by their numbers`() {
        assert(older("6.9.9", "6.10.0") && older("6.10.0", "7.0.0"))
        for ((a, b) in listOf("7.0.0" to "7.0.0", "7.0.1" to "7.0.0", "0.1" to "7.0.0", "x.y.z" to "7.0.0")) assert(!older(a, b))
    }

    @Test fun `release notes lose their marks, but the arr keeps its star`() {
        val lines = noteLines("## Added\n\n- **One** that\n  goes on\n  - inner\n\nThe *arr waits, see\n[the docs](docs/x.md) for *all* of `it`.")
        assertEquals(listOf(NoteLine("#", "Added"), NoteLine("•", "**One** that goes on"), NoteLine("•", "inner", 1), NoteLine("", "The *arr waits, see [the docs](docs/x.md) for *all* of `it`.")), lines)
        assertEquals(listOf("Added", "One that goes on", "inner", "The *arr waits, see the docs for all of it."), lines.map { spoken(it.text).text })
    }

    @Test fun `offsets of the time are written as people do`() {
        assertEquals(listOf("UTC+00:00", "UTC+05:30", "UTC−03:30"), listOf(offset(0), offset(330), offset(-210)))
    }

    @Test fun `recipients come with any kind of break`() = assertEquals(listOf("a@example.org", "b@example.org", "c@example.org"), recipients(" a@example.org,\nb@example.org; c@example.org "))

    @Test fun `a request of the log reads as words, with the ampersand of its title`() {
        assertEquals("“Salt & Light”", queryText("q=Salt & Light").substringAfter("· "))
    }

    @Test fun `only a configuration of predatarr is sent back`() {
        assertNotNull(configuration("""{"format":"predatarr-config","version":1}"""))
        for (other in listOf("", "[]", "not json", """{"format":"else","version":1}""", """{"format":"predatarr-config","version":2}""")) assertNull(other, configuration(other))
    }

    @Test fun `the audit log speaks in words`() {
        assertEquals(listOf("API key deleted", "NZB library: folder delete", "Login failed"), listOf("api_key_revoked", "nzb_library.folder_delete", "login_failed").map(::auditAction))
        assertEquals(listOf("Usenet provider 3", "API key 7", "anna"), listOf("usenet_provider:3", "api_key:7", "anna").map(::auditTarget))
    }

    @Test fun `new lines of the log go on top, and all are new after a restart`() {
        fun lines(vararg seq: Long) = seq.map { LogEntry(seq = it) }
        fun List<LogEntry>.numbers() = map { it.seq }
        assertEquals(listOf(5L, 4L, 3L, 2L), joined(lines(3, 2), lines(3, 4, 5), false).numbers())
        assertEquals(listOf(2L, 1L), joined(lines(900, 899), lines(1, 2), true).numbers())
    }

    @Test fun `a view of the findings survives its address`() {
        val view = FindingsView(status = setOf("violation"), kind = setOf("audio"), instance = 2, languages = mapOf("audio_lacks" to "deu"), q = "salt & light", sort = "-added", group = true)
        assertEquals(view, FindingsView.of(view.query()))
    }

    @Test fun `the first steps are ticked by how things are`() {
        fun done(instances: List<Instance>, targets: Int, assigned: Map<Long, Assignments>) = stepsOf(instances, targets, assigned).map { it.done }
        val one = Instance(1, "Movies", "radarr")
        assertEquals(listOf(false, false, false, false), done(emptyList(), 0, emptyMap()))
        assertEquals(listOf(true, true, false, false), done(listOf(one), 1, mapOf(1L to Assignments())))
        assertEquals("a tag is enough", listOf(true, true, true, true), done(listOf(one.copy(lastSync = LastSync(at = 5))), 1, mapOf(1L to Assignments(overrides = listOf(TagRule(targetId = 4))))))
    }

    @Test fun `each app calls its library by its own words`() {
        assertEquals("series, artists and authors", wordsOf(listOf("sonarr", "chaptarr", "lidarr", "readarr")) { it.titles })
        assertEquals("", wordsOf(emptyList()) { it.items })
        assertEquals("album", appOf("lidarr").item)
        assertEquals("an instance that is not loaded yet", "movie", appOf(null, "movie").item)
        val book = Item(1, media = "episode", title = "An Author", episodeTitle = "A Book")
        assertEquals("a book has no number", "An Author", book.name())
        assertEquals("a scene has its year", "A Site 2021", book.copy(title = "A Site", season = 2021).name())
        assertEquals("An episode", "A Show S01E02", book.copy(title = "A Show", season = 1, episode = 2).name())
        assertEquals("2021", season(2021))
    }

    @Test fun `a setting is shown only where it does something`() {
        val shown = { kind: String -> settingGroups.filter { fits(it.only, kind) }.flatMap { it.all }.filter { fits(it.only, kind) }.map { it.key } }
        assertEquals("a language of music", emptyList<String>(), shown("lidarr").filter { it in listOf("hunt_audio", "subtitle_fix", "season_pack_threshold", "bazarr_wait") })
        assertEquals(true, "season_pack_threshold" in shown("whisparr") && "release_wait" in shown("readarr"))
        assertEquals("a target may ask for no language", null, faults(TargetDef(accept = emptyList(), name = "Music", undeterminedAudio = "unknown", undeterminedSubtitles = "fail")).first)
    }

    @Test fun `every address the server names has its page`() {
        val known = mapOf(
            "/indexers" to Page.Indexers, "/instances/3?edit=1" to Page.EditInstance(3), "/instances/3?tab=assignments" to Page.InstanceTargets(3), "/settings/connections#settings-usenet" to Page.SettingsGroup("usenet"),
            "/settings" to Page.SettingsGroup(""), "/library/7" to Page.OneTitle(7), "/logs" to Page.Logs, "/" to Page.Start,
        )
        for ((address, page) in known) assertEquals(address, page, pageOf(address))
    }
}
