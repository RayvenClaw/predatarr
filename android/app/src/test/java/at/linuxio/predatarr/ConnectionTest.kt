package at.linuxio.predatarr

import androidx.test.ext.junit.runners.AndroidJUnit4
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Health
import at.linuxio.predatarr.data.Instance
import at.linuxio.predatarr.data.Live
import at.linuxio.predatarr.data.Refused
import at.linuxio.predatarr.data.SignIn
import at.linuxio.predatarr.data.Topic
import at.linuxio.predatarr.data.Unreachable
import at.linuxio.predatarr.data.Untrusted
import at.linuxio.predatarr.data.address
import at.linuxio.predatarr.data.seen
import java.io.IOException
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import mockwebserver3.MockResponse
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.tls.HeldCertificate
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** Which server the app speaks with, and whom it gives the key. */
@RunWith(AndroidJUnit4::class)
class ConnectionTest {
    private val held = Example.certificate()
    private val example = Example(held)
    private val url get() = example.address.toHttpUrl()

    @After fun end() = example.close()

    private inline fun <reified T : Throwable> refuses(crossinline ask: suspend () -> Unit): T = assertThrows(T::class.java) { runBlocking { ask() } }

    @Test fun `an address is read as people type it`() {
        assertEquals("https://192.168.1.10:9797/", address(" 192.168.1.10:9797 ").toString())
        assertEquals("https://example.org/predatarr", address("https://example.org/predatarr/").toString())
        assertEquals("https://example.org/", address("https://user:secret@example.org/?a=b#c").toString())
        for (wrong in listOf("", "https://", "a b", "ftp://example.org")) assertThrows(wrong, Unreachable::class.java) { address(wrong) }
        assertTrue(assertThrows(Unreachable::class.java) { address("http://192.168.1.10:9797") }.message!!.contains("https"))
    }

    @Test fun `a server under a path is asked there`() {
        assertEquals("https://example.org/predatarr/api/v1/items?q=a%20b", Api("https://example.org/predatarr".toHttpUrl(), null, null).url("items", "q" to "a b", "kind" to null, "sort" to "").toString())
    }

    @Test fun `a certificate nobody knows is shown before anything is sent`() {
        val e = refuses<Untrusted> { SignIn(url, null).probe() }
        assertEquals(held.certificate.seen(), e.seen)
        assertEquals(95, e.seen.fingerprint.length)
        assertEquals(0, example.asked.size)
    }

    @Test fun `the key counts that somebody has compared, also in a new certificate, and no other one`() {
        runBlocking { SignIn(url, example.pin).probe() }
        Example(HeldCertificate.Builder().commonName("renewed").keyPair(held.keyPair).build()).use { renewed -> runBlocking { SignIn(renewed.address.toHttpUrl(), example.pin).probe() } }
        Example().use { stranger ->
            refuses<Untrusted> { Api(stranger.address.toHttpUrl(), Example.KEY, example.pin).get<Health>("health") }
            assertEquals("the key went to a stranger", 0, stranger.asked.size)
        }
    }

    @Test fun `a password becomes a key, and the session ends`() = runBlocking {
        val (link, key) = SignIn(url, example.pin).password(" anna ", "right", "Test phone")!!
        assertEquals(Example.KEY, key)
        assertEquals(3L, link.keyId)
        assertEquals("anna", link.user)
        assertEquals("""{"username":"anna","password":"right"}""", example.orders.first().second)
        assertTrue(example.orders.any { it.first == "POST /api-keys" && it.second == """{"name":"Android app (Test phone)"}""" })
        assertEquals("POST /auth/logout", example.orders.last().first)
    }

    @Test fun `a second step is asked for`() = runBlocking {
        val way = SignIn(url, example.pin)
        assertNull(way.password("bert", "right", "Test phone"))
        assertTrue(runCatching { way.code("000000", "Test phone") }.exceptionOrNull()!!.message!!.contains("not right"))
        assertEquals(Example.KEY, way.code(" 123456 ", "Test phone").second)
        assertEquals("""{"challenge":"c1","code":"123456"}""", example.orders.last { it.first == "POST /auth/login/2fa" }.second)
    }

    @Test fun `who may not use the app is told why, and gets no key`() {
        assertEquals("The name or the password is not right.", refuses<Refused> { SignIn(url, example.pin).password("anna", "wrong", "x") }.message)
        assertTrue(refuses<IOException> { SignIn(url, example.pin).password("vera", "right", "x") }.message!!.contains("administrator"))
        assertTrue(example.orders.none { it.first == "POST /api-keys" })
        assertEquals("POST /auth/logout", example.orders.last().first)
    }

    @Test fun `the key goes only to this server, with each question`() {
        val api = Api(url, Example.KEY, example.pin)
        runBlocking { assertEquals(listOf("Movies", "Series"), api.get<List<Instance>>("instances").map { it.name }) }
        assertEquals(Example.KEY, example.asked.last().headers["X-Api-Key"])
        Example().use { elsewhere ->
            example.other["GET /instances"] = MockResponse.Builder().code(302).addHeader("Location", "${elsewhere.address}/login?next=x").build()
            assertTrue(refuses<Unreachable> { api.get<List<Instance>>("instances") }.message!!.contains(elsewhere.address))
            assertEquals(0, elsewhere.asked.size)
        }
    }

    @Test fun `what is no predatarr is said in words`() {
        val api = Api(url, Example.KEY, example.pin)
        example.other["GET /instances"] = MockResponse.Builder().code(200).body("<html>Hello</html>").build()
        assertTrue(refuses<Unreachable> { api.get<List<Instance>>("instances") }.message!!.contains("not understood"))
        example.other["GET /instances"] = MockResponse.Builder().code(404).body("<html>").build()
        assertTrue(refuses<Unreachable> { api.get<List<Instance>>("instances") }.message!!.contains("not predatarr"))
        example.other["GET /instances"] = Example.fault(403, "read_only_key", "This API key can only read.")
        assertEquals("This API key can only read.", refuses<Refused> { api.get<List<Instance>>("instances") }.message)
        example.close()
        assertTrue(refuses<Unreachable> { api.get<List<Instance>>("instances") }.message!!.contains("cannot be reached"))
    }

    @Test fun `what the server tells reaches the page it is about, and a lost connection comes back`() = runBlocking {
        val live = Live()
        example.other["GET /events"] = MockResponse.Builder().addHeader("Content-Type", "text/event-stream").body("event: ping\ndata: {}\n\nevent: queue.updated\ndata: {}\n\nevent: log\ndata: {\"message\":\"event: item.updated\"}\n\n").build()
        val work = launch(kotlinx.coroutines.Dispatchers.Default) { live.listen(Api(url, Example.KEY, example.pin), pause = 10) }
        withTimeout(10_000) {
            // one from the first connection, and all of them each time it is back
            live.of(Topic.QUEUE).first { it >= 3 }
            live.of(Topic.LIBRARY).first { it >= 1 }
        }
        work.cancel()
        assertTrue(example.asked.count { it.url.encodedPath.endsWith("/events") } >= 2)
    }
}
