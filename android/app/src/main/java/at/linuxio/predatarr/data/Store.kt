package at.linuxio.predatarr.data

import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

enum class Theme {
    SYSTEM, LIGHT, DARK;

    fun dark(phone: Boolean) = if (this == SYSTEM) phone else this == DARK
}

@Serializable
data class Settings(
    val theme: Theme = Theme.SYSTEM, val hue: Int = 0,
    /** Looks at the server now and then, and tells what is new. */
    val watch: Boolean = false, val watchDownloads: Boolean = true, val watchProblems: Boolean = true, val watchUpcoming: Boolean = true,
    /** The steps to begin with, on the start page. */
    val guide: Boolean = true,
    /** What somebody does not want to see: parts of the start page, and pages by their names in the menu. */
    val hiddenParts: Set<String> = emptySet(), val hiddenPages: Set<String> = emptySet(),
    /** The name of the main page the app begins with. */
    val opens: String = "Home",
    /** The version of the server whose news was opened; empty until the app has met one. */
    val newsSeen: String = "",
)

/** What has been told or seen, so that nothing is told twice. */
@Serializable
data class Told(val download: Long = 0, val problems: Set<String> = emptySet(), val upcoming: Int = 0)

/** The server and the sealed key to it. */
@Serializable
data class Account(val link: Link, val sealed: String)

/** What the app keeps on the phone. */
class Store(context: Context) {
    private val file = context.getSharedPreferences("predatarr", Context.MODE_PRIVATE)
    private val json = Json { ignoreUnknownKeys = true; coerceInputValues = true }

    val settings: StateFlow<Settings> field = MutableStateFlow(read("settings", Settings.serializer()) ?: Settings())

    @Synchronized fun settings(change: (Settings) -> Settings) {
        settings.value = change(settings.value).also { write("settings", Settings.serializer(), it) }
    }

    var account: Account?
        get() = read("account", Account.serializer())
        set(value) = write("account", Account.serializer(), value)

    @get:Synchronized val told: Told get() = read("told", Told.serializer()) ?: Told()

    @Synchronized fun told(change: (Told) -> Told) = write("told", Told.serializer(), change(told))

    private fun <T : Any> read(name: String, form: KSerializer<T>): T? = file.getString(name, null)?.let { runCatching { json.decodeFromString(form, it) }.getOrNull() }

    private fun <T : Any> write(name: String, form: KSerializer<T>, value: T?) = file.edit { if (value == null) remove(name) else putString(name, json.encodeToString(form, value)) }
}
