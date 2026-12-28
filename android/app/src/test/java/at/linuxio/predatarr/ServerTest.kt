package at.linuxio.predatarr

import androidx.test.ext.junit.runners.AndroidJUnit4
import at.linuxio.predatarr.data.*
import at.linuxio.predatarr.data.gen.DiscoveryStatus
import at.linuxio.predatarr.data.gen.SendTargets
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Against a predatarr that runs, which is what the invented answers of [Example] have to match. Only with
 * `-Pserver=https://... -PserverUser=... -PserverPassword=...`; docs/development.md says how to start one. It changes nothing
 * but its own key, which it deletes.
 */
@RunWith(AndroidJUnit4::class)
class ServerTest {
    private fun given(name: String) = System.getProperty(name).orEmpty()

    @Test fun `every page finds what it asks for`() = runBlocking {
        assumeTrue("no server was named", given("server").isNotEmpty())
        val server = given("server").toHttpUrl()
        val pin = try { SignIn(server, null).probe(); null } catch (e: Untrusted) { e.seen.pin }
        val way = SignIn(server, pin).apply { probe() }
        val (link, key) = way.password(given("serverUser"), given("serverPassword"), "Test phone")!!
        val api = Api(server, key, pin)
        val live = async { withTimeout(10_000) { api.listen { it.readUtf8Line() } } }
        assertEquals(given("serverUser"), link.user)
        assertEquals("Android app (Test phone)", api.get<Me>("auth/me").name)
        api.get<Status>("system/status")
        api.get<List<Problem>>("system/problems")
        api.get<Pending>("queue/pending")
        api.get<DiscoveryStatus>("discovery/status")
        api.get<Page<Candidate>>("discovery/candidates", "state" to "proposed")
        api.get<List<Hunt>>("hunts", "items" to 1)
        api.get<List<Action>>("queue/actions", "state" to "proposed")
        api.get<List<Entry>>("queue/entries")
        val instances = api.get<List<Instance>>("instances")
        assertTrue("connect a Sonarr or Radarr, so that there is something to read", instances.isNotEmpty())
        api.get<List<Stats>>("stats")
        for (one in instances) assertEquals(one.name, api.get<Instance>("instances/${one.id}").name)
        val findings = api.get<Page<Item>>("items", "status" to "ok,violation,missing,unknown,excluded,ignored", "sort" to "title", "limit" to 50).items
        assertTrue(findings.isNotEmpty())
        for (one in findings) assertEquals(one.title, api.get<ItemDetail>("items/${one.id}").item.title)
        val shelf = api.get<Shelf>("library", "sort" to "-added", "limit" to 60).items
        assertTrue(shelf.isNotEmpty())
        for (one in shelf) assertEquals(one.title, api.get<TitleDetail>("library/${one.id}").title)
        assertEquals(14, api.get<History>("stats/history", "days" to 14).days.size)
        api.get<SendTargets>("send-targets")
        live.await()

        api.delete("api-keys/${link.keyId}")
        assertEquals(401, assertThrows(Refused::class.java) { runBlocking { api.get<Me>("auth/me") } }.status)
    }
}
