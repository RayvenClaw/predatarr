package at.linuxio.predatarr

import android.app.Application
import android.os.Build
import at.linuxio.predatarr.data.Account
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Link
import at.linuxio.predatarr.data.Live
import at.linuxio.predatarr.data.PhoneVault
import at.linuxio.predatarr.data.Pictures
import at.linuxio.predatarr.data.Store
import at.linuxio.predatarr.data.Told
import at.linuxio.predatarr.data.Vault
import at.linuxio.predatarr.data.WatchStore
import at.linuxio.predatarr.notify.Notices
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import okhttp3.HttpUrl.Companion.toHttpUrl

/** The server the app is signed in to. */
class Home(val link: Link, val api: Api)

/** Puts the parts together. There is one of each. */
open class App : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val store by lazy { Store(this) }
    open val vault: Vault by lazy { PhoneVault() }
    val pictures by lazy { Pictures() }
    val live by lazy { Live() }
    val watching by lazy { WatchStore(this) }
    val notices by lazy { Notices(this) }

    /** null as long as nobody has signed in. */
    val home: StateFlow<Home?> by lazy { homes }
    private val homes by lazy { MutableStateFlow(store.account?.let { account -> vault.open(account.sealed)?.let { connect(account.link, it) } }) }

    /** The name by which its key is found in predatarr's settings. */
    open val device: String get() = if (Build.MODEL.startsWith(Build.MANUFACTURER, ignoreCase = true)) Build.MODEL else "${Build.MANUFACTURER} ${Build.MODEL}"

    private fun connect(link: Link, key: String) = Home(link, Api(link.server.toHttpUrl(), key, link.pin, cacheDir.resolve("posters")))

    fun enter(link: Link, key: String) {
        homes.value?.let(::close)
        store.account = Account(link, vault.seal(key))
        store.told { Told() }
        homes.value = connect(link, key)
    }

    /** Somebody has compared the server's new certificate. */
    fun trust(pin: String) {
        val account = store.account ?: return
        val link = account.link.copy(pin = pin)
        store.account = account.copy(link = link)
        homes.value?.let(::close)
        homes.value = vault.open(account.sealed)?.let { connect(link, it) }
    }

    /** Forgets the server. The key goes there too if the app has made it; false if that did not work. */
    suspend fun leave(): Boolean {
        val home = homes.value ?: return true
        val gone = home.link.keyId == null || try {
            home.api.delete("api-keys/${home.link.keyId}")
            true
        } catch (_: IOException) {
            false
        }
        forget()
        return gone
    }

    /** What is left of a server whose key does not work any more. */
    fun forget() {
        homes.value?.let(::close)
        store.account = null
        homes.value = null
        pictures.forget()
        notices.clear()
    }

    private fun close(home: Home) {
        home.api.http.dispatcher.cancelAll()
        runCatching { home.api.http.cache?.delete() }
    }
}
