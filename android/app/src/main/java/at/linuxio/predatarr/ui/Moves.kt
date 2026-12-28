package at.linuxio.predatarr.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import kotlin.math.sign
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch

// How pages, sheets and questions come and go.

/**
 * Tells [each] how much of [millis] is over, from 0 to 1. The first picture of something new takes longest, and by the clock most
 * of the movement would be over before the second one: so no picture counts for more than a thirtieth of a second.
 */
suspend fun pace(millis: Int, each: (Float) -> Unit) {
    // 0 if nothing shall move on this phone
    val all = millis * 1_000_000f * (currentCoroutineContext()[MotionDurationScale]?.scaleFactor ?: 1f)
    if (all <= 0f) return each(1f)
    var gone = 0L
    var last = withFrameNanos { it }
    while (true) {
        val now = withFrameNanos { it }
        gone += (now - last).coerceAtMost(Motion.PICTURE)
        last = now
        if (gone >= all) break
        each(gone / all)
    }
    each(1f)
}

/** The way from 0 to 1 and back again, for what comes and goes. It turns round wherever it is. */
@Stable
class Way(there: Boolean) {
    var at by mutableFloatStateOf(if (there) 1f else 0f)
        private set
    /** Something of it is on the screen. */
    val seen by derivedStateOf { at > 0f }

    suspend fun go(there: Boolean, millis: Int) {
        val from = at
        val to = if (there) 1f else 0f
        if (from != to) pace(millis) { at = if (it == 1f) to else from + (to - from) * Motion.rest.transform(it) }
    }
}

@Composable
fun rememberWay(there: Boolean, come: Int = Motion.COME, go: Int = Motion.GO): Way {
    val way = remember { Way(there) }
    LaunchedEffect(there) { way.go(there, if (there) come else go) }
    return way
}

/** Shows a place anew: what was there is gone at once, and the new comes a little from the side it lies on, or from below. */
@Stable
class Turner {
    var at by mutableFloatStateOf(1f)
        internal set
    /** 1: from the right, -1: from the left, 0: from below. */
    var side by mutableIntStateOf(0)
        private set
    internal var count by mutableIntStateOf(0)
        private set
    /** What lay on this place has gone, and it is not at rest yet. */
    val uncovers by derivedStateOf { side < 0 && at < 1f }
    private var shown: Any? = null
    private var level = 0

    fun from(side: Int) {
        this.side = side
        at = 0f
        count++
    }

    /** What is deeper comes from the right. */
    internal fun turn(to: Any, level: Int): Turner {
        if (shown != null && shown != to) from((level - this.level).sign)
        shown = to
        this.level = level
        return this
    }
}

/** Turns by itself whenever there is another [key]. */
@Composable
fun rememberTurn(key: Any, level: Int): Turner {
    val turner = remember { Turner() }
    // while it is composed: one picture later the new page would have been seen where it ends already
    return remember(key) { turner.turn(key, level) }
}

@Composable
fun Modifier.turns(turner: Turner): Modifier {
    LaunchedEffect(turner.count) { if (turner.count > 0) pace(Motion.COME) { turner.at = Motion.rest.transform(it) } }
    return clipToBounds().graphicsLayer {
        val off = (1 - turner.at) * (if (turner.side == 0) 14.dp else 48.dp).toPx()
        if (turner.side == 0) translationY = off else translationX = off * turner.side
        // what was there before is gone at once, so it does not begin with nothing
        alpha = (0.35f + turner.at * 2).coerceAtMost(1f)
    }
}

/** Takes no taps. */
fun Modifier.deaf() = pointerInput(Unit) {
    awaitPointerEventScope { while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() } }
}

/** Another colour comes as gently as the answer to a finger. */
@Composable
fun eased(color: Color): Color = animateColorAsState(color, Motion.even(Motion.TOUCH), label = "colour").value

/**
 * Something over everything, as long as there is something [shown]. It stays until it has gone again, and takes no more orders
 * then. [content] is told what it shows and how far it has come.
 */
@Composable
fun <T : Any> Layer(shown: T?, onClose: () -> Unit, come: Int = Motion.COME, content: @Composable BoxScope.(T, Way) -> Unit) {
    val way = rememberWay(shown != null, come)
    val last = remember { arrayOfNulls<Any>(1) }
    if (shown != null) last[0] = shown
    @Suppress("UNCHECKED_CAST")
    val what = shown ?: (last[0] as T?)?.takeIf { way.seen } ?: return
    val open by rememberUpdatedState(shown != null)
    Dialog({ if (open) onClose() }, wholeScreen) {
        DialogBars(look.dark)
        Box(Modifier.fillMaxSize().then(if (shown == null) Modifier.deaf() else Modifier)) {
            content(what, way)
            // what lies below cannot be seen from here
            ToastLine(Modifier.align(Alignment.BottomCenter))
        }
    }
}

/** What lies behind is dimmed, and a tap on it closes what lies over it. */
@Composable
private fun Dimmed(share: () -> Float, onClose: () -> Unit) {
    val color = look.overlay
    val close by rememberUpdatedState(onClose)
    Spacer(Modifier.fillMaxSize().drawBehind { drawRect(color, alpha = share().coerceIn(0f, 1f)) }.pointerInput(Unit) { detectTapGestures { close() } })
}

/** A box near the thumb, over everything. */
@Composable
fun <T : Any> Over(shown: T?, title: String, onClose: () -> Unit, content: @Composable (T) -> Unit) = Layer(shown, onClose, Motion.STATE) { what, way ->
    Dimmed({ way.at }, onClose)
    Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).padding(Sizes.edge), Alignment.BottomCenter) {
        Box(
            Modifier.graphicsLayer { translationY = (1 - way.at) * 24.dp.toPx(); alpha = way.at }
                .semantics { paneTitle = title }.pointerInput(Unit) { },
        ) { CompositionLocalProvider(LocalOnCard provides true) { content(what) } }
    }
}

/** How far a finger has pulled a sheet down. */
@Stable
private class Pull(private val scope: CoroutineScope, private val density: Density, private val onClose: () -> Unit) : NestedScrollConnection {
    var pulled by mutableFloatStateOf(0f)
        private set
    var height by mutableFloatStateOf(1f)
    /** How long the finger has been there. */
    var millis = 0L
    private var back: Job? = null
    /** Letting go would close it. */
    val enough by derivedStateOf { with(density) { pulled > minOf(140.dp.toPx(), height * 0.3f) } }

    /** Moves the sheet, and says how much of [by] it took. */
    fun move(by: Float): Float {
        back?.cancel()
        val before = pulled
        pulled = (before + by).coerceAtLeast(0f)
        return pulled - before
    }

    fun settle() {
        back?.cancel()
        back = scope.launch { animate(Float.VectorConverter, pulled, 0f, animationSpec = tween(Motion.GO, easing = Motion.settle)) { at, _ -> pulled = at } }
    }

    /** Far enough, or thrown: it closes. */
    fun let() = with(density) { if (enough || millis < FLICK && pulled > 30.dp.toPx()) onClose() else settle() }

    override fun onPreScroll(available: Offset, source: NestedScrollSource) =
        if (pulled > 0f && available.y < 0f && source == NestedScrollSource.UserInput) Offset(0f, move(available.y)) else Offset.Zero

    // only if there was nothing to scroll back to
    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource) =
        if (available.y > 0f && source == NestedScrollSource.UserInput) Offset(0f, move(available.y)) else Offset.Zero

    override suspend fun onPreFling(available: Velocity): Velocity {
        if (pulled == 0f) return Velocity.Zero
        let()
        return available
    }
}

/** Slides in from below; the page behind it stays visible at the top. It goes when it is pulled down. */
@Composable
fun <T : Any> BottomSheet(shown: T?, title: (T) -> String, onClose: () -> Unit, content: @Composable ColumnScope.(T) -> Unit) = Layer(shown, onClose) { what, way ->
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val close by rememberUpdatedState(onClose)
    val pull = remember(density) { Pull(scope, density) { close() } }
    // opened again before it was gone
    val open = shown != null
    LaunchedEffect(open) { if (open && pull.pulled > 0f) pull.settle() }
    Tick(open && pull.enough)
    Dimmed({ way.at * (1 - 0.7f * (pull.pulled / pull.height).coerceAtMost(1f)) }, onClose)
    BoxWithConstraints(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)), Alignment.BottomCenter) {
        Column(
            // before it was measured once it is not seen
            Modifier.widthIn(max = 560.dp).fillMaxWidth().heightIn(max = maxHeight - 64.dp).onSizeChanged { pull.height = it.height.toFloat().coerceAtLeast(1f) }
                .graphicsLayer { translationY = size.height - (size.height - pull.pulled) * way.at }
                .background(look.bg, Shapes.sheet)
                .semantics { paneTitle = title(what); dismiss { close(); true } }.timed { pull.millis = it }
                // it goes on to the edge of the glass
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom)).nestedScroll(pull),
        ) {
            Column(Modifier.fillMaxWidth().draggable(rememberDraggableState { pull.move(it) }, Orientation.Vertical, onDragStopped = { pull.let() })) {
                Box(Modifier.align(Alignment.CenterHorizontally).padding(top = 10.dp, bottom = 12.dp).size(36.dp, 4.dp).background(look.borderControl, CircleShape))
                Text(title(what), Modifier.padding(start = 20.dp, end = 20.dp, bottom = 12.dp).semantics { heading() }, look.text, style = Type.sheet.atMost(28.dp))
            }
            Column(Modifier.weight(1f, false).verticalScroll(rememberScrollState()).padding(bottom = 12.dp)) { content(what) }
        }
    }
}
