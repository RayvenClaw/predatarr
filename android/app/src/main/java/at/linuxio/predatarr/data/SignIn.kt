package at.linuxio.predatarr.data

import java.io.IOException
import kotlinx.serialization.encodeToString
import okhttp3.HttpUrl

/** What the app keeps to reach the server again. The key itself is kept apart, sealed. */
@kotlinx.serialization.Serializable
data class Link(val server: String, val pin: String? = null, val user: String = "", /** The key this app has made, to delete it when somebody signs out. */ val keyId: Long? = null)

/** The way from an address to a key of its own: the password is used once, and is not kept. */
class SignIn(private val server: HttpUrl, private val pin: String?) {
    private var challenge: String? = null

    /** Whether there is a predatarr. [Untrusted] if somebody has to compare its certificate first. */
    suspend fun probe() {
        val health = Api(server, null, pin).get<Health>("health")
        if (health.status != "ok") throw Unreachable("The server is not ready yet (${health.status}).")
    }

    /** Null if a code is asked for next. */
    suspend fun password(user: String, password: String, device: String): Pair<Link, String>? = enter(user, password)?.let { finish(it, device) }

    suspend fun code(code: String, device: String): Pair<Link, String> = finish(enter(code), device)

    /** A session without a key, for what the server lets only a person change. Null if a code is asked for next. */
    suspend fun enter(user: String, password: String): Api? {
        val (status, text, cookie) = said { knock("auth/login", wire.encodeToString(Login(user.trim(), password))) }
        if (status == 202) {
            challenge = wire.decodeFromString<Challenge>(text).challenge
            return null
        }
        return held(text, cookie)
    }

    suspend fun enter(code: String): Api {
        val (_, text, cookie) = said { knock("auth/login/2fa", wire.encodeToString(SecondStep(challenge.orEmpty(), code.trim()))) }
        return held(text, cookie)
    }

    private var me = Me()
    private fun held(text: String, cookie: String?): Api {
        me = wire.decodeFromString<Me>(text)
        return Api(server, null, pin, cookie = cookie ?: throw Unreachable("The server did not keep the sign-in. A proxy in between may drop its cookie."))
    }

    /** For a server behind a proxy that signs people in, or for a key that may only read. */
    suspend fun key(key: String): Pair<Link, String> {
        val me = said { Api(server, key.trim(), pin).get<Me>("auth/me") }
        return Link(server.toString(), pin, me.name) to key.trim()
    }

    /** Exchanges the session for a key, which shows under Settings, Users and keys, and can be deleted there. */
    private suspend fun finish(api: Api, device: String): Pair<Link, String> {
        try {
            if (me.role != "admin") throw IOException("This account can only watch the NZB library. The app needs an administrator.")
            val made = api.post<NewKey, MadeKey>("api-keys", NewKey("Android app ($device)".take(64)))
            return Link(server.toString(), pin, me.name, made.id) to made.key
        } finally {
            // the key is what counts from here on; a session that is left over ends by itself
            runCatching { api.order("auth/logout") }
        }
    }

    private suspend fun <T> said(ask: suspend Api.() -> T): T = try {
        Api(server, null, pin).ask()
    } catch (e: Refused) {
        throw Refused(
            e.status, e.code,
            when (e.code) {
                "invalid_credentials" -> "The name or the password is not right."
                "invalid_code" -> "That code is not right, or it is over. Try the next one."
                "two_factor_expired" -> "That took too long. Sign in again."
                "too_many_attempts" -> "Too many wrong attempts. Wait some minutes."
                "setup_required" -> "This predatarr is not set up yet. Open it in a browser first and create the administrator."
                "origin_rejected" -> "Predatarr does not know this address. Behind a proxy, set PREDATARR_PUBLIC_ORIGIN to it."
                "unauthorized" -> "Predatarr does not take this key. Copy all of it, from pdt_ on."
                else -> e.message.orEmpty()
            },
        )
    }
}
