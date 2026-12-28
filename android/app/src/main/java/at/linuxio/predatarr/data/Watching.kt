package at.linuxio.predatarr.data

import android.content.Context
import androidx.core.content.edit
import java.util.Locale
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** How subtitles look: [size] in percent, [lift] in lines. */
@Serializable data class SubtitleLook(val size: Int = 100, val color: String = "white", val background: String = "dark", val lift: Int = 0)

/**
 * What somebody wants of the player. Nothing in it names a release: delays and shaders are kept under the server's own keys.
 * [subs] is a language, "off", or "" for what the file says; [byAudio] is what was last chosen while that language was heard.
 */
@Serializable
data class Watching(
    val audio: String = "", val subs: String = "", val byAudio: Map<String, String> = emptyMap(), val look: SubtitleLook = SubtitleLook(), val delays: Map<String, Double> = emptyMap(),
    val shaders: Map<String, String> = emptyMap(), val goOn: Boolean = true,
) {
    fun delayed(key: String, seconds: Double) = copy(delays = delays.put(key, seconds.takeIf { it != 0.0 }))
    fun shaded(key: String, preset: String?) = copy(shaders = shaders.put(key, preset))
    fun chose(heard: String, language: String) = if (heard.isEmpty()) this else copy(byAudio = byAudio.put(heard, language))

    /** The newest stay. */
    private fun <V : Any> Map<String, V>.put(key: String, value: V?): Map<String, V> = (this - key).let { if (value == null) it else it + (key to value) }.entries.toList().takeLast(200).associate { it.key to it.value }
}

class WatchStore(context: Context) {
    private val file = context.getSharedPreferences("watching", Context.MODE_PRIVATE)
    private val json = Json { ignoreUnknownKeys = true; coerceInputValues = true }
    var value: Watching = file.getString("watching", null)?.let { runCatching { json.decodeFromString<Watching>(it) }.getOrNull() } ?: Watching()
        set(new) { field = new; file.edit { putString("watching", json.encodeToString(new)) } }
}

private val shorter = Locale.getISOLanguages().associateBy { Locale.forLanguageTag(it).isO3Language } +
    mapOf("ger" to "de", "fre" to "fr", "chi" to "zh", "dut" to "nl", "cze" to "cs", "gre" to "el", "rum" to "ro", "per" to "fa", "ice" to "is", "slo" to "sk", "alb" to "sq", "arm" to "hy", "baq" to "eu", "bur" to "my", "geo" to "ka", "mac" to "mk", "may" to "ms", "wel" to "cy", "nob" to "no", "nno" to "no")

/** `eng`, `en-US` and `EN` are all "en"; what names no language is "". */
fun short(code: String?): String {
    val first = code.orEmpty().trim().lowercase().split('-', '_')[0]
    return if (first in listOf("", "und", "mul", "zxx")) "" else shorter[first] ?: first
}
