package at.linuxio.predatarr.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp

// What fingers do besides tapping and scrolling. Each of it can be done with a button as well.

/** A finger that was there for a shorter time, in milliseconds, has thrown something. */
const val FLICK = 250L

/** From here on it is no tap any more. */
private val NO_TAP = 12.dp

/** A short tremor when letting go would do something. */
@Composable
fun Tick(enough: Boolean) {
    val haptic = LocalHapticFeedback.current
    LaunchedEffect(enough) { if (enough) haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate) }
}

/** Tells how long a finger has been there, before anything below it hears of the finger. */
fun Modifier.timed(each: (Long) -> Unit) = pointerInput(Unit) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        do {
            val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id } ?: break
            each(change.uptimeMillis - down.uptimeMillis)
        } while (change.pressed)
    }
}

/** A finger that has moved does not tap. What scrolls has had its turn by then, so it is never held up. */
fun Modifier.steady() = pointerInput(Unit) {
    val far = NO_TAP.toPx()
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false)
        var moved = false
        do {
            val change = awaitPointerEvent(PointerEventPass.Final).changes.firstOrNull { it.id == down.id } ?: break
            moved = moved || (change.position - down.position).getDistance() >= far
            if (moved) change.consume()
        } while (change.pressed)
    }
}
