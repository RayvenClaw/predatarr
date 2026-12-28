package at.linuxio.predatarr.data

import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLException
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.SerializationException
import kotlinx.serialization.encodeToString
import okhttp3.Cache
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okio.BufferedSource

/** The server has answered, and said no. */
class Refused(val status: Int, val code: String, message: String) : IOException(message)

/** The server could not be reached, or what answered is not predatarr. */
class Unreachable(message: String, cause: Throwable? = null) : IOException(message, cause)

/** The server has a certificate this phone does not trust. */
class Untrusted(val seen: Seen) : IOException("This phone does not trust the server's certificate.")

/** Reads what somebody typed as the address of a server; a [IOException] says what is wrong with it. */
fun address(typed: String): HttpUrl {
    val text = typed.trim()
    if (text.startsWith("http://", ignoreCase = true)) throw Unreachable("The app only connects over https, so that nobody can read along. Predatarr answers over https by default.")
    val url = (if ("://" in text) text else "https://$text").toHttpUrlOrNull()
    if (text.isEmpty() || url == null || !url.isHttps) throw Unreachable("That is no address. It looks like https://192.168.1.10:9797")
    return url.newBuilder().username("").password("").query(null).fragment(null).build().let { it.newBuilder().encodedPath(it.encodedPath.trimEnd('/').ifEmpty { "/" }).build() }
}

/** Speaks with one server. [key] is an API key; while somebody signs in there is a [cookie] instead. */
class Api(val server: HttpUrl, private val key: String?, pin: String?, cache: File? = null, private val cookie: String? = null) {
    private val trust = Trust(pin)
    val http: OkHttpClient = OkHttpClient.Builder()
        .sslSocketFactory(trust.sockets(), trust).hostnameVerifier(trust)
        // the key goes to this server and to no other one
        .followRedirects(false).followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS).readTimeout(60, TimeUnit.SECONDS).writeTimeout(30, TimeUnit.SECONDS)
        .apply { if (cache != null) cache(Cache(cache, 100L * 1024 * 1024)) }
        .build().apply { dispatcher.maxRequestsPerHost = 10 }

    fun url(path: String, vararg query: Pair<String, Any?>): HttpUrl = server.newBuilder().addPathSegments("api/v1/$path").apply {
        for ((name, value) in query) if (value != null && value != "") addQueryParameter(name, value.toString())
    }.build()

    private fun request(url: HttpUrl) = Request.Builder().url(url).apply {
        if (key != null) header("X-Api-Key", key)
        // predatarr takes a change that comes with a cookie only from its own pages
        if (cookie != null) header("Cookie", cookie)
        if (key == null) header("Origin", server.newBuilder().encodedPath("/").build().toString().trimEnd('/'))
    }

    suspend inline fun <reified T> get(path: String, vararg query: Pair<String, Any?>): T = read(ask("GET", url(path, *query), null).second)

    suspend inline fun <reified B, reified T> post(path: String, body: B, vararg query: Pair<String, Any?>): T = read(ask("POST", url(path, *query), wire.encodeToString(body)).second)

    /** Something is to be done, and the answer says no more than that it was. */
    suspend fun order(path: String, vararg query: Pair<String, Any?>) { ask("POST", url(path, *query), "") }

    /** The same, with something said about how. */
    suspend inline fun <reified B> tell(path: String, body: B) { ask("POST", url(path), wire.encodeToString(body)) }

    suspend fun delete(path: String, vararg query: Pair<String, Any?>) { ask("DELETE", url(path, *query), "") }

    /** Changes something, with all of it said, also what is as usual. A [JsonObject] can say that something shall be empty. */
    suspend inline fun <reified B> change(method: String, path: String, body: B, vararg query: Pair<String, Any?>) { ask(method, url(path, *query), whole.encodeToString(body)) }

    /** The same, for the answer to it. */
    suspend inline fun <reified B, reified T> send(method: String, path: String, body: B, vararg query: Pair<String, Any?>): T = read(ask(method, url(path, *query), whole.encodeToString(body)).second)

    /** Something is to be done, and the answer to it counts. */
    suspend inline fun <reified T> make(method: String, path: String, vararg query: Pair<String, Any?>): T = read(ask(method, url(path, *query), "").second)

    /** Writes a file from the server to [out], which is opened only once there is an answer. */
    suspend fun pull(url: HttpUrl, out: () -> OutputStream): Unit = fetch("GET", url, null, http.newBuilder().readTimeout(5, TimeUnit.MINUTES).build()) { r -> out().use { r.body.byteStream().copyTo(it) } }

    /** For the player: the same trust and the same key, but nothing is kept on the phone, and an answer may take long. */
    val player: OkHttpClient by lazy {
        http.newBuilder().cache(null).readTimeout(5, TimeUnit.MINUTES)
            .addInterceptor { chain ->
                val asked = chain.request()
                chain.proceed(if (key != null && asked.url.host == server.host && asked.url.port == server.port) asked.newBuilder().header("X-Api-Key", key).build() else asked)
            }.build()
    }

    inline fun <reified T> read(text: String): T = try {
        wire.decodeFromString<T>(text)
    } catch (e: SerializationException) {
        throw Unreachable("The server's answer was not understood. It may be another version, or not predatarr.", e)
    }

    /** Asks, and gives the answer's status and text. [Refused] if it is an error. */
    suspend fun ask(method: String, url: HttpUrl, body: String?): Pair<Int, String> = fetch(method, url, body) { it.code to it.body.string() }

    suspend fun bytes(url: HttpUrl): ByteArray = fetch("GET", url, null) { it.body.bytes() }

    /** Signs in: the answer's status, its text, and the cookie it sets. */
    suspend fun knock(path: String, body: String): Triple<Int, String, String?> =
        fetch("POST", url(path), body) { r -> Triple(r.code, r.body.string(), r.headers("Set-Cookie").firstOrNull { it.startsWith("predatarr_session=") }?.substringBefore(';')) }

    /** Reads what the server tells for as long as the connection holds. */
    suspend fun listen(each: (BufferedSource) -> Unit) = fetch("GET", url("events"), null, http.newBuilder().readTimeout(45, TimeUnit.SECONDS).build()) { each(it.body.source()) }

    private suspend fun <T> fetch(method: String, url: HttpUrl, body: String?, by: OkHttpClient = http, read: (Response) -> T): T {
        val call = by.newCall(request(url).method(method, body?.toRequestBody(JSON)).build())
        return suspendCancellableCoroutine { waiting ->
            waiting.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) { if (!waiting.isCancelled) waiting.resumeWithException(explain(e)) }

                override fun onResponse(call: Call, response: Response) {
                    val answer = runCatching { response.use { if (it.isSuccessful) read(it) else throw refusal(it) } }
                    if (waiting.isCancelled) return
                    answer.fold({ waiting.resume(it) }) { waiting.resumeWithException(if (it is IOException) explain(it) else it) }
                }
            })
        }
    }

    private fun refusal(response: Response): IOException {
        val fault = runCatching { wire.decodeFromString<Trouble>(response.body.string()).error }.getOrNull()
        return when {
            fault != null -> Refused(response.code, fault.code, fault.message)
            response.isRedirect -> Unreachable("This address leads to another one: ${response.header("Location").orEmpty().substringBefore('?').take(200)}. If that is predatarr, use it. If it is a sign-in page of a proxy, the proxy has to let /api through.")
            response.code in listOf(502, 503, 504) -> Unreachable("The proxy in front of predatarr cannot reach it (${response.code}).")
            else -> Unreachable("What answered there is not predatarr (${response.code}). Check the address, also the part after the port.")
        }
    }

    private fun explain(e: IOException): IOException = when (e) {
        is Refused, is Unreachable -> e
        is SSLException -> trust.refused?.let(::Untrusted) ?: Unreachable("No safe connection could be made. The address may lead to something without https.", e)
        is UnknownHostException -> Unreachable("There is no ${server.host} to be found. Check the address, and that the phone is in the right network.", e)
        is SocketTimeoutException -> Unreachable("The server does not answer.", e)
        is ConnectException, is NoRouteToHostException -> Unreachable("The server cannot be reached. Is it running, and is the phone in the same network or its VPN?", e)
        else -> Unreachable("The connection was lost.", e)
    }

    private companion object {
        val JSON = "application/json".toMediaType()
    }
}
