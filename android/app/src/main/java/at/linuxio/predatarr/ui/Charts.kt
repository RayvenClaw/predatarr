package at.linuxio.predatarr.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.log10
import kotlin.math.pow

/** The colours of what is counted: the same as in the web interface, and always the same for the same thing. */
val inks: List<Color> @Composable @ReadOnlyComposable get() = if (look.dark) INKS_DARK else INKS_LIGHT

private val INKS_LIGHT = listOf(0xff0b6e6a, 0xffc4622d, 0xff5b6bb8, 0xff94830f, 0xffb0437f, 0xff919895).map { Color(it) }
private val INKS_DARK = listOf(0xff4fb5ad, 0xffe0925a, 0xff8b9ef0, 0xffa89428, 0xffcf6fa5, 0xff747d7a).map { Color(it) }

/** What is counted over some days or hours. null is a gap. */
class Series(val name: String, val ink: Color, val values: List<Double?>, /** Lines differ by more than their colour. */ val dashed: Boolean = false)

enum class Drawn { LINES, STACK }

/** The next 1, 2 or 5 with zeros. */
fun step(v: Double): Double {
    if (v <= 1) return 1.0
    val power = 10.0.pow(floor(log10(v)))
    return listOf(1, 2, 5, 10).first { it * power >= v } * power
}

fun compact(n: Double): String = when {
    n >= 1_000_000 -> "${plain(Math.round(n / 100_000) / 10.0)}M"
    n >= 1000 -> "${plain(Math.round(n / 100) / 10.0)}K"
    else -> plain(Math.round(n * 10) / 10.0)
}

/** "2026-10-19" is "Oct 19", and "2026-10-19T14" is "14:00". The days are those of UTC, as the server counts them. */
fun dayName(date: String, long: Boolean = false): String {
    val day = runCatching { LocalDate.parse(date.take(10)) }.getOrNull() ?: return date
    val name = DateTimeFormatter.ofPattern(if (long) "EEE, MMM d" else "MMM d", Locale.ENGLISH).format(day)
    val hour = date.drop(11).take(2)
    return if (hour.isEmpty()) name else if (long) "$name, $hour:00 UTC" else if (hour == "00") name else "$hour:00"
}

/** Numbers over time. A finger on it reads one day. */
@Composable
fun TimeChart(name: String, dates: List<String>, series: List<Series>, drawn: Drawn = Drawn.STACK, range: ClosedFloatingPointRange<Double>? = null, marks: Map<String, String> = emptyMap(), format: (Double) -> String = { number(Math.round(it)) }) {
    var at by remember(dates.size) { mutableStateOf<Int?>(null) }
    val look = look
    val measurer = rememberTextMeasurer()
    val small = Type.tag.copy(color = look.muted)
    val tops = dates.indices.map { i -> series.mapNotNull { it.values.getOrNull(i) }.let { if (drawn == Drawn.STACK) it.sum() else it.maxOrNull() ?: 0.0 } }
    val each = step((tops.maxOrNull() ?: 0.0) / 4)
    val low = range?.start ?: 0.0
    val high = range?.endInclusive ?: (each * ceil((tops.maxOrNull() ?: 0.0) / each).coerceAtLeast(1.0))
    val lines = if (range != null) (0..4).map { low + (high - low) * it / 4 } else generateSequence(0.0) { it + each }.takeWhile { it <= high + 0.001 }.toList()
    val shown = at?.coerceIn(dates.indices.takeIf { !it.isEmpty() } ?: 0..0)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(if (shown == null || dates.isEmpty()) name else parts(dayName(dates[shown], true), marks[dates[shown]]), color = look.text, style = Type.muted.strong())
        Chips {
            for (one in series) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(10.dp).background(one.ink, CircleShape))
                Text(one.name + if (shown != null) " ${one.values.getOrNull(shown)?.let(format) ?: "no data"}" else "", color = look.muted, style = Type.small)
            }
        }
        if (dates.isEmpty()) return@Column Muted("There is nothing to draw yet.")
        val words = series.joinToString(", ") { s -> "${s.name} ${s.values.lastOrNull { it != null }?.let(format) ?: "no data"}" }
        Canvas(
            Modifier.fillMaxWidth().height(180.dp).semantics { contentDescription = "$name. Last: $words" }
                .pointerInput(dates.size) { detectTapGestures { p -> val i = place(p.x, size.width.toFloat(), density, dates.size); at = if (at == i) null else i } }
                .pointerInput(dates.size) { detectHorizontalDragGestures { change, _ -> at = place(change.position.x, size.width.toFloat(), density, dates.size) } },
        ) {
            val left = LEFT * density
            val bottom = size.height - 20.dp.toPx()
            val band = (size.width - left) / dates.size
            fun x(i: Int) = left + band * (i + 0.5f)
            fun y(v: Double) = (bottom - (v - low) / (high - low).coerceAtLeast(0.0001) * (bottom - 6.dp.toPx())).toFloat()
            for (v in lines) {
                drawLine(look.border, Offset(left, y(v)), Offset(size.width, y(v)), 1.dp.toPx())
                val word = measurer.measure(if (range != null) format(v) else compact(v), small)
                drawText(word, topLeft = Offset((left - 6.dp.toPx() - word.size.width).coerceAtLeast(0f), (y(v) - word.size.height / 2).coerceAtLeast(0f)))
            }
            val every = ceil(dates.size / ((size.width - left) / 64.dp.toPx())).toInt().coerceAtLeast(1)
            for (i in dates.lastIndex downTo 0 step every) {
                val word = measurer.measure(dayName(dates[i]), small)
                drawText(word, topLeft = Offset((x(i) - word.size.width / 2).coerceIn(left, size.width - word.size.width), bottom + 4.dp.toPx()))
            }
            for (date in marks.keys) dates.indexOf(date).takeIf { it >= 0 }?.let { drawLine(look.borderControl, Offset(x(it), 0f), Offset(x(it), bottom), 1.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx()))) }
            if (shown != null) drawRect(look.pressed.copy(alpha = 0.6f), Offset(left + band * shown, 0f), Size(band.coerceAtLeast(2f), bottom))
            if (drawn == Drawn.STACK) {
                val wide = (band * 0.7f).coerceIn(1.5f, 24.dp.toPx())
                for (i in dates.indices) {
                    var from = 0.0
                    for (one in series) {
                        val v = one.values.getOrNull(i) ?: 0.0
                        if (v <= 0) continue
                        val top = y(from + v)
                        val gap = if (from > 0) 1.dp.toPx() else 0f
                        drawRoundRect(one.ink, Offset(x(i) - wide / 2, top), Size(wide, (y(from) - top - gap).coerceAtLeast(1f)), CornerRadius((wide / 4).coerceAtMost(4.dp.toPx())))
                        from += v
                    }
                }
            } else for (one in series) {
                val path = Path()
                var open = false
                one.values.forEachIndexed { i, v ->
                    if (v == null) { open = false; return@forEachIndexed }
                    if (open) path.lineTo(x(i), y(v)) else path.moveTo(x(i), y(v))
                    // alone between two gaps it would not be seen
                    if (!open && one.values.getOrNull(i + 1) == null || i == shown) drawCircle(one.ink, 3.dp.toPx(), Offset(x(i), y(v)))
                    open = true
                }
                drawPath(path, one.ink, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round, pathEffect = if (one.dashed) PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 5.dp.toPx())) else null))
            }
        }
    }
}

private const val LEFT = 40f

private fun place(x: Float, width: Float, density: Float, n: Int): Int = ((x - LEFT * density) / ((width - LEFT * density) / n)).toInt().coerceIn(0, n - 1)

/** How much each has of the whole, one below the other. */
@Composable
fun Shares(rows: List<Triple<String, Double, String>>, onClick: ((Int) -> Unit)? = null) = Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
    val most = rows.maxOfOrNull { it.second }?.coerceAtLeast(0.0001) ?: 1.0
    rows.forEachIndexed { i, (name, part, text) ->
        Column(Modifier.fillMaxWidth().then(if (onClick != null) Modifier.tap { onClick(i) }.padding(horizontal = 6.dp, vertical = 4.dp) else Modifier).semantics(mergeDescendants = true) { }, Arrangement.spacedBy(4.dp)) {
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                Text(name, Modifier.weight(1f), style = Type.muted)
                Text(text, color = look.muted, style = Type.muted)
            }
            Box(Modifier.fillMaxWidth().height(6.dp).background(look.surface2, CircleShape)) { Box(Modifier.fillMaxWidth((part / most).toFloat().coerceIn(0.01f, 1f)).height(6.dp).background(look.accent, CircleShape)) }
        }
    }
}

/** How much of a limit is used. */
@Composable
fun Meter(name: String, value: Long, most: Long, unit: String = "", detail: String? = null, text: String = "${number(value)} of ${number(most)}${if (unit.isEmpty()) "" else " $unit"}") = Column(Modifier.fillMaxWidth().semantics(mergeDescendants = true) { }, Arrangement.spacedBy(6.dp)) {
    val share = if (most > 0) (value.toFloat() / most).coerceIn(0f, 1f) else 0f
    Text(name, color = look.muted, style = Type.small.strong())
    Label(parts(text, detail, if (most > 0 && value >= most) "limit reached" else null))
    Box(Modifier.fillMaxWidth().height(6.dp).background(look.surface2, CircleShape)) {
        if (share > 0) Box(Modifier.fillMaxWidth(share.coerceAtLeast(0.02f)).height(6.dp).background(if (share >= 1f) look.danger else if (share >= 0.8f) look.warn else look.accent, CircleShape))
    }
}
