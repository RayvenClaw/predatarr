package at.linuxio.predatarr.ui

import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.LocalTextSelectionColors
import androidx.compose.foundation.text.selection.TextSelectionColors
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.dropShadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// The look of the app: its surfaces, accents, sizes and movements.

/** The same colour, as bright as a finger on it leaves it: all of its parts divided by the same. */
fun Color.darker() = Color(red / 1.2f, green / 1.2f, blue / 1.2f, alpha)

/** One of the colours somebody can choose, as it is by day and at night. */
private class Hue(val name: String, strongLight: Long, strongDark: Long, softLight: Long, softDark: Long, textLight: Long, onDark: Long) {
    val strongLight = Color(strongLight)
    val strongDark = Color(strongDark)
    val softLight = Color(softLight)
    val softDark = Color(softDark)
    val textLight = Color(textLight)
    val onDark = Color(onDark)
}

/** The order is kept in settings: it never changes. */
private val hues = listOf(
    Hue("Teal", 0xff0b5f5b, 0xff84d5ce, 0xffcbe8e4, 0xff1f4e4b, 0xff094f4c, 0xff213534),
    Hue("Green", 0xff2c6e31, 0xff9ad79f, 0xffcdebce, 0xff1d5126, 0xff255c29, 0xff263628),
    Hue("Blue", 0xff1d5fb4, 0xffa4c9fa, 0xffd5e3ff, 0xff104784, 0xff184f96, 0xff29323e),
    Hue("Indigo", 0xff4a4fc4, 0xffbfc2ff, 0xffe1e0ff, 0xff33389a, 0xff3e42a3, 0xff303040),
    Hue("Purple", 0xff7a3fb0, 0xffdabaff, 0xfff0dbff, 0xff5f2a8f, 0xff663593, 0xff372e40),
    Hue("Pink", 0xffad2f5d, 0xffffb1c8, 0xffffd9e2, 0xff7f2545, 0xff90274d, 0xff402c32),
    Hue("Brick", 0xff9c401d, 0xffffb596, 0xffffdbcd, 0xff78310f, 0xff823518, 0xff402d26),
    Hue("Gold", 0xff755900, 0xffe8c661, 0xffffdf94, 0xff584400, 0xff624a00, 0xff3a3218),
    Hue("Grey", 0xff4a463f, 0xffcbc6bd, 0xffe7e2d9, 0xff494640, 0xff3e3a35, 0xff33322f),
)

@Immutable
class Look(val dark: Boolean, val hue: Int) {
    private val own = hues[hue.mod(hues.size)]

    /** The ground of every page, and of what comes from below. */
    val bg = if (dark) Color(0xff0f1414) else Color(0xffeaf0ee)
    /** What lies on it: cards, dialogs, the bars that float. */
    val surface = if (dark) Color(0xff1a2120) else Color(0xfffcfefd)
    /** What lies on a card. */
    val surface2 = if (dark) Color(0xff252c2b) else Color(0xffe1e8e6)
    val pressed = if (dark) Color(0xff303837) else Color(0xffd5dedb)
    val border = if (dark) Color(0xff2f3736) else Color(0xffd6dedb)
    val borderControl = if (dark) Color(0xff899390) else Color(0xff6f7976)
    val text = if (dark) Color(0xffdee4e2) else Color(0xff171d1c)
    val muted = if (dark) Color(0xffbec9c6) else Color(0xff4a5452)
    /** An example in an empty field: paler than what was typed, but still to be read. */
    val hint = muted.copy(alpha = 0.9f)
    val accent = if (dark) own.strongDark else own.strongLight
    val onAccent = if (dark) own.onDark else Color.White
    val accentSoft = if (dark) own.softDark else own.softLight
    val accentText = if (dark) own.softLight else own.textLight
    /** The one card of a page that stands out. What is on it is white. */
    val header = if (dark) own.softDark else own.strongLight
    val warn = if (dark) Color(0xffe0b35a) else Color(0xff7a4f08)
    val warnBg = if (dark) Color(0xff2b230e) else Color(0xfff7efdb)
    val danger = if (dark) Color(0xffffb4ab) else Color(0xffb3261e)
    val dangerBg = if (dark) Color(0xff3b1614) else Color(0xfffbe9e8)
    val overlay = if (dark) Color(0xa0000000) else Color(0x8014120e)
    val shadow = if (dark) Color(0x80000000) else Color(0x380b2a28)
    /** On a message, which is light when the pages are dark. */
    val toastAction = if (dark) own.strongLight else own.strongDark

    /** Below an icon: a breath of its own colour. */
    fun tile(ink: Color) = ink.copy(alpha = if (dark) 0.2f else 0.12f)

    /** The same ground with another accent. */
    fun with(hue: Int) = if (hue == this.hue) this else Look(dark, hue)

    companion object {
        val HUES = hues.map { it.name }
    }
}

object Motion {
    /** Something answers to the finger on it. */
    const val TOUCH = 90
    /** A part of a page changes. */
    const val STATE = 200
    /** A page or a sheet comes, and goes. */
    const val COME = 280
    const val GO = 200
    /** The most time one picture of a movement counts for, in nanoseconds. */
    const val PICTURE = 34_000_000L
    val rest = CubicBezierEasing(0.2f, 0f, 0f, 1f)
    /** For what is on the screen already when it begins to move, e.g. let go by a finger. */
    val settle = CubicBezierEasing(0.1f, 0.5f, 0.2f, 1f)

    /** Colours change evenly. */
    fun <T> even(millis: Int) = tween<T>(millis, easing = LinearEasing)
}

object Sizes {
    /** The margin inside cards and sheets. */
    val pad = 16.dp
    /** The margin of pages, lists and of what floats. */
    val edge = 12.dp
    /** The smallest height of anything to tap. */
    val control = 48.dp
}

object Shapes {
    /** Cards, the search bar, the bar of an opened item. */
    val round = RoundedCornerShape(20.dp)
    /** Buttons, fields, rows, messages. */
    val radius = RoundedCornerShape(14.dp)
    /** Chips, the chosen part of a segment, the buttons of a title. */
    val small = RoundedCornerShape(10.dp)
    val dialog = RoundedCornerShape(28.dp)
    val sheet = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
    val bar = RoundedCornerShape(24.dp)
    /** The square of an icon, of any size. */
    val tile = RoundedCornerShape(30)
    val day = RoundedCornerShape(32)
    private val first = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp)
    private val last = RoundedCornerShape(bottomStart = 20.dp, bottomEnd = 20.dp)

    /** A row among others that make one card together. */
    fun row(first: Boolean, last: Boolean): Shape = if (first && last) round else if (first) this.first else if (last) this.last else RectangleShape
}

/** What floats has a shadow, and nothing else has one. */
fun Modifier.floats(shape: Shape, color: Color, down: Dp, blur: Dp) = dropShadow(shape, Shadow(blur, color, offset = DpOffset(0.dp, down)))

/** All sizes grow with the letters of the phone. Where there is little room, [atMost] says how far. */
object Type {
    val label = TextStyle(fontSize = 16.sp, lineHeight = 22.sp)
    val muted = TextStyle(fontSize = 14.sp, lineHeight = 19.sp)
    val small = TextStyle(fontSize = 13.sp, lineHeight = 17.sp)
    val heading = TextStyle(fontSize = 17.sp, lineHeight = 23.sp, fontWeight = FontWeight.SemiBold)
    /** The name of a row. */
    val row = TextStyle(fontSize = 16.sp, lineHeight = 21.sp, fontWeight = FontWeight.SemiBold)
    /** What a card is about. */
    val card = TextStyle(fontSize = 14.sp, lineHeight = 19.sp, fontWeight = FontWeight.Bold)
    /** The titles of the four main pages, of a sheet, and of all others. */
    val main = TextStyle(fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.Bold)
    val sheet = TextStyle(fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.Bold)
    val title = TextStyle(fontSize = 20.sp, lineHeight = 26.sp, fontWeight = FontWeight.Bold)
    val figure = TextStyle(fontSize = 36.sp, lineHeight = 42.sp, fontWeight = FontWeight.Bold)
    val button = TextStyle(fontSize = 16.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold)
    /** Segments, messages, banners. */
    val tab = TextStyle(fontSize = 15.sp, lineHeight = 20.sp)
    val chip = TextStyle(fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium)
    val tag = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.Medium)
    /** The name inside a field. */
    val name = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.SemiBold)
}

/** Grows with the letters of the phone, but never beyond [most]. */
@Composable @ReadOnlyComposable
fun TextStyle.atMost(most: Dp): TextStyle = with(LocalDensity.current) {
    val size = fontSize.toDp()
    if (size <= most) this@atMost else copy(fontSize = most.toSp(), lineHeight = (lineHeight.toDp() * (most / size)).toSp())
}

/** One line that starts with bold words. */
fun TextStyle.strong() = copy(fontWeight = FontWeight.SemiBold)

val LocalLook = staticCompositionLocalOf { Look(false, 0) }

val look: Look
    @Composable @ReadOnlyComposable
    get() = LocalLook.current

/** The colours of the app for all that is in it, also for what marks chosen text. */
@Composable
fun Themed(dark: Boolean, hue: Int, content: @Composable () -> Unit) {
    val look = remember(dark, hue) { Look(dark, hue) }
    val marked = remember(look) { TextSelectionColors(look.accent, look.accent.copy(alpha = 0.4f)) }
    CompositionLocalProvider(LocalLook provides look, LocalTextSelectionColors provides marked, content = content)
}
