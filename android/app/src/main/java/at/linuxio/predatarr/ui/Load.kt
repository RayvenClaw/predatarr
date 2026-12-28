package at.linuxio.predatarr.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import at.linuxio.predatarr.data.Api
import at.linuxio.predatarr.data.Topic
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.merge

/** Something from the server: the last of it that is known, and why there is nothing newer. */
@Stable
class Loaded<T : Any> {
    var value by mutableStateOf<T?>(null)
    var trouble by mutableStateOf<String?>(null)
        internal set
    internal var round by mutableIntStateOf(0)

    /** Asks again at once. */
    fun again() { round++ }

    internal suspend fun load(shell: Shell, ask: suspend () -> T) = try {
        value = ask()
        trouble = null
    } catch (e: IOException) {
        if (!shell.noted(e)) trouble = e.message ?: "That did not work." else Unit
    }
}

/** Loads whenever the page is opened, the app comes back, or the server says that one of the [topics] has changed. */
@Composable
private fun Reload(what: Any, round: () -> Int, topics: List<Topic>, load: suspend () -> Unit) {
    val shell = shell
    val now by rememberUpdatedState(load)
    LaunchedEffect(what) {
        val changes = topics.map { shell.app.live.of(it).drop(1) } + snapshotFlow { round() to shell.returns }
        // while one answer is on its way, any number of changes are one more question
        merge(*changes.toTypedArray()).conflate().collect {
            now()
            delay(400)
        }
    }
}

/** [key] says what it is, so that a page finds it again. */
@Composable
fun <T : Any> rememberLoaded(key: String, vararg topics: Topic, load: suspend Api.() -> T): Loaded<T> {
    val shell = shell
    val loaded = remember(key) { shell.kept(key) { Loaded<T>() } }
    Reload(loaded, { loaded.round }, topics.toList()) { loaded.load(shell) { shell.api.load() } }
    return loaded
}

/** A part of a long list, and where the next one begins. */
class Chunk<T>(val items: List<T>, val next: String?, val total: Int? = null)

/** A long list that grows as somebody goes down. */
@Stable
class Paged<T : Any> {
    var items by mutableStateOf<List<T>?>(null)
        internal set
    var total by mutableStateOf<Int?>(null)
        internal set
    var trouble by mutableStateOf<String?>(null)
        internal set
    internal var next by mutableStateOf<String?>(null)
    internal var round by mutableIntStateOf(0)
    private var chunks = 1
    private var growing = false

    fun again() { round++ }

    /** All of it that was there before, anew. A very long list is left alone: it would be asked for piece by piece each time. */
    internal suspend fun renew(shell: Shell, forced: Boolean, id: (T) -> Any, ask: suspend (String?) -> Chunk<T>) {
        if (chunks > 5 && !forced) return
        guard(shell) {
            val all = mutableListOf<T>()
            var at: String? = null
            var count = 0
            do {
                val chunk = ask(at)
                all += chunk.items
                at = chunk.next
                total = chunk.total
            } while (at != null && ++count < chunks)
            items = all.distinctBy(id)
            next = at
        }
    }

    internal suspend fun grow(shell: Shell, id: (T) -> Any, ask: suspend (String?) -> Chunk<T>) {
        val at = next ?: return
        if (growing) return
        growing = true
        try {
            guard(shell) {
                val chunk = ask(at)
                // it was loaded anew meanwhile
                if (next != at) return@guard
                items = (items.orEmpty() + chunk.items).distinctBy(id)
                next = chunk.next
                chunks++
            }
        } finally {
            growing = false
        }
    }

    private suspend fun guard(shell: Shell, work: suspend () -> Unit) = try {
        work()
        trouble = null
    } catch (e: IOException) {
        if (!shell.noted(e)) trouble = e.message ?: "That did not work." else Unit
    }
}

/** [grow] is to be called when the end of the list comes into sight. */
class Listing<T : Any>(val paged: Paged<T>, val grow: suspend () -> Unit)

@Composable
fun <T : Any> rememberPaged(key: String, vararg topics: Topic, id: (T) -> Any, load: suspend Api.(after: String?) -> Chunk<T>): Listing<T> {
    val shell = shell
    val paged = remember(key) { shell.kept(key) { Paged<T>() } }
    val ask by rememberUpdatedState(load)
    val seen = remember(paged) { intArrayOf(paged.round) }
    Reload(paged, { paged.round }, topics.toList()) {
        val forced = paged.items == null || paged.round != seen[0]
        seen[0] = paged.round
        paged.renew(shell, forced, id) { shell.api.ask(it) }
    }
    return remember(paged) { Listing(paged) { paged.grow(shell, id) { shell.api.ask(it) } } }
}

/** What is there, or that it is on its way, or why it is not there. An old answer stays, and it says so. */
@Composable
fun <T : Any> Await(value: T?, trouble: String?, onAgain: () -> Unit, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) = when {
    value != null -> Column(modifier) {
        if (trouble != null) Box(Modifier.fillMaxWidth().padding(horizontal = Sizes.edge, vertical = 4.dp)) { Notice("$trouble What you see is from before. Tap to try again.", onClick = onAgain) }
        content(value)
    }
    trouble != null -> Empty(Icons.Server, "Nothing to show", trouble, "Try again", modifier, onAgain)
    else -> Column(modifier.fillMaxWidth().padding(Sizes.edge), Arrangement.spacedBy(10.dp)) { Waiting() }
}

@Composable
fun <T : Any> Await(loaded: Loaded<T>, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) = Await(loaded.value, loaded.trouble, loaded::again, modifier, content)

/** Says so only if it takes long enough to wonder. */
@Composable
private fun Waiting() {
    var seen by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { delay(300); seen = true }
    if (seen) Box(Modifier.fillMaxSize().padding(48.dp), Alignment.TopCenter) { Muted("Loading…") }
}
