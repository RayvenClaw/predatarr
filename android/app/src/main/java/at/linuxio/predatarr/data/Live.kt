package at.linuxio.predatarr.data

import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** What a page shows, and what changes it. */
enum class Topic(vararg val events: String) {
    ITEMS("item.updated"),
    LIBRARY("library.updated"),
    HUNTS("hunt.updated"),
    INSTANCES("instance.status", "sync.progress"),
    QUEUE("queue.updated"),
    UPCOMING("discovery.updated"),
    /** Nothing the server tells by itself: the app says so after a change of its own. */
    SETUP,
    NZBS,
}

/** Hears from the server what has changed, while the app is on the screen. It says only what, and the pages ask again. */
class Live {
    private val counts = Topic.entries.associateWith { MutableStateFlow(0) }

    /** Goes up whenever something of it has changed. */
    fun of(topic: Topic): StateFlow<Int> = counts.getValue(topic)

    fun bump(vararg topics: Topic) = topics.forEach { counts.getValue(it).value++ }

    /** Listens until it is cancelled. After a break everything may have changed. */
    suspend fun listen(api: Api, pause: Long = 1000) {
        var wait = pause
        var first = true
        while (true) {
            runCatching {
                api.listen { source ->
                    if (!first) bump(*Topic.entries.toTypedArray())
                    first = false
                    wait = pause
                    while (true) {
                        val line = source.readUtf8Line() ?: break
                        if (line.startsWith("event:")) heard(line.substring(6).trim())
                    }
                }
            }.exceptionOrNull()?.let { if (it is kotlinx.coroutines.CancellationException) throw it }
            delay(wait.milliseconds)
            wait = (wait * 2).coerceAtMost(60.seconds.inWholeMilliseconds)
        }
    }

    internal fun heard(event: String) = Topic.entries.filter { event in it.events }.forEach { bump(it) }
}
