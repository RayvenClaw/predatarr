package at.linuxio.predatarr.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.view.PixelCopy
import android.view.SurfaceView
import androidx.annotation.OptIn
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.util.UnstableApi
import at.linuxio.predatarr.data.Preset
import at.linuxio.predatarr.data.SubtitleLook
import at.linuxio.predatarr.data.gen.*
import java.io.IOException
import kotlin.coroutines.resume
import kotlinx.coroutines.delay
import kotlinx.coroutines.suspendCancellableCoroutine

// The film and what lies over it.

private val veil = Color.Black.copy(alpha = 0.55f)
val subtitleColors = mapOf("white" to Color.White, "yellow" to Color(0xFFFFE94A), "cyan" to Color(0xFF6FE7FF), "green" to Color(0xFF8CFF8C))
val subtitleGrounds = mapOf("dark" to Color.Black.copy(alpha = 0.8f), "none" to Color.Transparent, "solid" to Color.Black)

/** The activity a page is in. */
tailrec fun Context.activity(): Activity? = when (this) { is Activity -> this; is ContextWrapper -> baseContext.activity(); else -> null }

/** What is drawn over a film as its sound track, and when. */
@Stable
class Below(val text: List<Line>?, val loader: LineLoader?, val drawn: DrawnLoader?)

/** A button of the player. */
class Act(val icon: ImageVector, val name: String, val on: Boolean = false, val onClick: () -> Unit)

/** Takes the picture that is seen just now. */
class Eye { var view: SurfaceView? = null
    suspend fun look(): Bitmap {
        val from = view?.takeIf { it.width > 0 && it.holder.surface.isValid } ?: throw IOException("There is no picture yet.")
        val picture = Bitmap.createBitmap(from.width, from.height, Bitmap.Config.ARGB_8888)
        val said = suspendCancellableCoroutine { waiting -> PixelCopy.request(from, picture, { waiting.resume(it) }, Handler(Looper.getMainLooper())) }
        if (said != PixelCopy.SUCCESS) throw IOException("The phone did not hand over the picture.")
        val row = IntArray(picture.width)
        val dark = (0 until picture.height step 16).all { y -> picture.getPixels(row, 0, row.size, 0, y, row.size, 1); row.all { it and 0xF0F0F0 == 0 } }
        if (dark) throw IOException("This picture is black. Choose another one.")
        return picture
    }
}

@OptIn(UnstableApi::class)
@Composable
private fun Film(reel: Reel, preset: Preset?, eye: Eye, modifier: Modifier, onFail: (String) -> Unit) = key(preset?.id) {
    AndroidView(
        { context ->
            val view: SurfaceView = if (preset == null) SurfaceView(context).also { reel.exo.setVideoSurfaceView(it) }
            else ShadedView(context, preset, { reel.exo.setVideoSurface(it) }) { onFail(it) }
            view.also { eye.view = it }
        },
        modifier, onRelease = { if (eye.view === it) eye.view = null; if (it is ShadedView) it.onPause() else reel.exo.clearVideoSurfaceView(it) },
    ) { view ->
        (view as? ShadedView)?.film = reel.frame
        view.keepScreenOn = reel.wanted && !reel.ended
    }
}

/** The markup the server lets through: `<i>`, `<b>`, `<u>`, and three signs written as words. */
fun styled(text: String): AnnotatedString = buildAnnotatedString {
    var at = 0
    var open = 0
    for (tag in Regex("</?[ibu]>|&(?:amp|lt|gt);").findAll(text)) {
        append(text, at, tag.range.first)
        at = tag.range.last + 1
        when (tag.value) {
            "&amp;" -> append('&')
            "&lt;" -> append('<')
            "&gt;" -> append('>')
            "<i>" -> { pushStyle(SpanStyle(fontStyle = FontStyle.Italic)); open++ }
            "<b>" -> { pushStyle(SpanStyle(fontWeight = FontWeight.Bold)); open++ }
            "<u>" -> { pushStyle(SpanStyle(textDecoration = TextDecoration.Underline)); open++ }
            else -> if (open > 0) { pop(); open-- }
        }
    }
    append(text, at, text.length)
}

@Composable
private fun Spoken(lines: List<String>, look: SubtitleLook, high: androidx.compose.ui.unit.Dp, modifier: Modifier) = Column(modifier, Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally) {
    val size = with(LocalDensity.current) { (high * 0.052f).coerceIn(13.dp, 30.dp).toSp() } * (look.size / 100f)
    for (line in lines) BasicText(
        styled(line), Modifier.background(subtitleGrounds[look.background] ?: Color.Transparent, RoundedCornerShape(4.dp)).padding(horizontal = 8.dp, vertical = 2.dp),
        Type.label.copy(
            color = subtitleColors[look.color] ?: Color.White, fontSize = size, lineHeight = size * 1.25f, textAlign = TextAlign.Center,
            shadow = if (look.background == "none") androidx.compose.ui.graphics.Shadow(Color.Black, Offset(0f, 2f), 6f) else null,
        ),
    )
}

/**
 * [acts] are the buttons of the bar below, [skip] is what there is to skip just now. [bare] leaves only the film, for the small window
 * the phone shows over other apps.
 */
@Composable
fun FilmStage(
    reel: Reel, below: Below, delayMs: Long, look: SubtitleLook, preset: Preset?, eye: Eye, chapters: List<StreamChapter>, moments: List<Moment>, note: String?, full: Boolean, bare: Boolean, acts: List<Act>, title: String,
    modifier: Modifier = Modifier, onFull: () -> Unit, onShaderFail: (String) -> Unit, onPoster: (() -> Unit)?,
) {
    var shown by remember { mutableStateOf(true) }
    var touched by remember { mutableLongStateOf(0) }
    var dragged by remember { mutableStateOf<Long?>(null) }
    val peeks = remember(reel) { Peeks(reel.api, reel.stream) }
    LaunchedEffect(reel) { while (true) { reel.tick(); delay(if (reel.playing) 200 else 400) } }
    LaunchedEffect(shown, touched, reel.playing, dragged) { if (shown && reel.playing && dragged == null) { delay(4000); shown = false } }
    BoxWithConstraints(modifier.background(Color.Black), Alignment.Center) {
        val aspect = reel.frame.w.toFloat() / reel.frame.h
        val high = maxHeight
        val fit = if (maxWidth / maxHeight > aspect) Modifier.fillMaxHeight().aspectRatio(aspect, true) else Modifier.fillMaxWidth().aspectRatio(aspect)
        Box(fit) {
            Film(reel, preset, eye, Modifier.fillMaxSize(), onShaderFail)
            below.drawn?.let { drawn ->
                LaunchedEffect(drawn) { while (true) { drawn.near(reel.at); delay(700) } }
                drawn.at(reel.at - delayMs)?.let { cue ->
                    BoxWithConstraints(Modifier.fillMaxSize()) {
                        for (p in cue.pictures) drawn.picture(p.src)?.let {
                            Image(it, null, Modifier.offset(maxWidth * (p.x.toFloat() / cue.frameWidth), maxHeight * (p.y.toFloat() / cue.frameHeight)).size(maxWidth * (p.width.toFloat() / cue.frameWidth), maxHeight * (p.height.toFloat() / cue.frameHeight)), contentScale = ContentScale.FillBounds)
                        }
                    }
                }
            }
        }
        below.loader?.let { loader -> LaunchedEffect(loader) { while (true) { loader.near(reel.at - delayMs); delay(300) } } }
        val lines = (below.text ?: below.loader?.all()).orEmpty().at(reel.at - delayMs)
        val visible = !bare && (shown || !reel.wanted || reel.ended)
        if (lines.isNotEmpty()) Spoken(lines, look, high, Modifier.align(Alignment.BottomCenter).padding(horizontal = 16.dp).padding(bottom = (if (visible) 84.dp else 14.dp) + high * 0.065f * (look.lift / 2f)))
        if (bare) return@BoxWithConstraints
        Box(
            Modifier.fillMaxSize().semantics { onClick(if (shown) "Hide the controls" else "Show the controls") { shown = !shown; true } }.pointerInput(reel) {
                detectTapGestures(
                    onDoubleTap = { at -> when { at.x < size.width * 0.35f -> reel.skip(-10_000); at.x > size.width * 0.65f -> reel.skip(10_000); reel.wanted -> reel.pause(); else -> reel.play() }; touched++ },
                ) { shown = !shown; touched++ }
            },
        )
        val chapter = chapters.lastOrNull { it.startMs <= reel.at }
        val skips = mapOf("intro" to "Skip intro", "recap" to "Skip recap", "credits" to "Skip credits")[chapter?.skip]
        if (chapter != null && skips != null && reel.at < chapter.endMs - 1000) Box(Modifier.align(Alignment.BottomEnd).padding(end = 16.dp, bottom = if (visible) 96.dp else 24.dp)) { Over(skips) { reel.seek(chapter.endMs) } }
        Status(reel, note, Modifier.align(Alignment.Center).padding(top = 110.dp))
        if (!visible) return@BoxWithConstraints
        Box(Modifier.matchParentSize().drawBehind { drawRect(Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.6f), Color.Transparent, Color.Transparent, Color.Black.copy(alpha = 0.75f)))) })
        Column(Modifier.matchParentSize().then(if (full) Modifier.windowInsetsPadding(WindowInsets.displayCutout) else Modifier).padding(horizontal = 6.dp)) {
            Row(Modifier.heightIn(min = 48.dp).padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(if (full) title else "", Modifier.weight(1f), Color.White, Type.muted.strong(), maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (onPoster != null && !reel.wanted && reel.seen && reel.at > 0) Over("Use as poster", onClick = onPoster)
            }
            Row(Modifier.weight(1f).fillMaxWidth(), Arrangement.spacedBy(28.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
                Round(Icons.Rewind, "Back 10 seconds", 46) { reel.skip(-10_000); touched++ }
                Round(if (reel.ended) Icons.Refresh else if (reel.wanted) Icons.Pause else Icons.Play, if (reel.ended) "Play again" else if (reel.wanted) "Pause" else "Play", 62) { if (reel.wanted && !reel.ended) reel.pause() else reel.play(); touched++ }
                Round(Icons.Forward, "On 10 seconds", 46) { reel.skip(10_000); touched++ }
            }
            dragged?.let { ms ->
                var peek by remember { mutableStateOf<ImageBitmap?>(null) }
                LaunchedEffect(ms / 1000) { peek = peeks.known(ms) ?: peek; if (reel.ready.previews && peeks.known(ms) == null) { delay(200); peek = peeks.at(ms) } }
                BoxWithConstraints(Modifier.fillMaxWidth()) {
                    val wide = 150.dp
                    Column(Modifier.offset(x = ((maxWidth - 16.dp) * (ms.toFloat() / reel.duration.coerceAtLeast(1)) - wide / 2 + 8.dp).coerceIn(0.dp, (maxWidth - wide).coerceAtLeast(0.dp))).width(wide).background(veil, RoundedCornerShape(8.dp)).padding(4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        peek?.let { Image(it, null, Modifier.fillMaxWidth().aspectRatio(aspect), contentScale = ContentScale.Fit) }
                        val near = moments.minByOrNull { kotlin.math.abs(it.atMs - ms) }?.takeIf { kotlin.math.abs(it.atMs - ms) < reel.duration / 60 }
                        Text(parts(clock(ms / 1000), near?.let { it.note.ifEmpty { "Saved moment" } } ?: chapters.lastOrNull { it.startMs <= ms }?.title), color = Color.White, style = Type.small, maxLines = 2, textAlign = TextAlign.Center)
                    }
                }
            }
            SeekBar(reel, chapters, moments, dragged) { ms, done -> if (done) { reel.seek(ms); dragged = null; touched++ } else dragged = ms }
            Row(Modifier.fillMaxWidth().padding(horizontal = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("${clock((dragged ?: reel.at) / 1000)} / ${clock(reel.duration / 1000)}", Modifier.padding(start = 6.dp).weight(1f), Color.White, Type.small, maxLines = 1)
                for (act in acts) IconButton(act.icon, act.name, Modifier.size(42.dp), if (act.on) look().accent else Color.White) { touched++; act.onClick() }
                IconButton(if (full) Icons.Narrow else Icons.Wide, if (full) "Leave the full screen" else "Full screen", Modifier.size(42.dp), Color.White, onClick = onFull)
            }
        }
    }
}

@Composable @ReadOnlyComposable private fun look() = look

@Composable
private fun Status(reel: Reel, note: String?, modifier: Modifier) {
    var slow by remember { mutableStateOf(false) }
    val waits = reel.waiting && reel.wanted && reel.trouble == Trouble.NONE
    LaunchedEffect(waits) { slow = false; if (waits) { delay(700); slow = true } }
    val text = when {
        reel.trouble == Trouble.GIVEN_UP -> reel.why ?: "Playback stopped."
        reel.trouble == Trouble.AGAIN -> "Connecting again… ${note ?: "The film goes on from here once the stream answers."}"
        slow -> note ?: "Loading…"
        else -> return
    }
    Column(modifier.widthIn(max = 420.dp).background(veil, Shapes.radius).padding(horizontal = 14.dp, vertical = 8.dp).semantics { liveRegion = LiveRegionMode.Polite }, horizontalAlignment = Alignment.CenterHorizontally) {
        Text(text, color = Color.White, style = Type.muted, textAlign = TextAlign.Center)
        if (reel.trouble == Trouble.GIVEN_UP) Over("Try again") { reel.again() }
    }
}

/** A button with words, over the film. */
@Composable
private fun Over(text: String, onClick: () -> Unit) = Box(Modifier.heightIn(min = 42.dp).tap(CircleShape, veil, Color.White.copy(alpha = 0.3f), onTap = onClick).padding(horizontal = 16.dp), Alignment.Center) { Text(text, color = Color.White, style = Type.muted.strong()) }

@Composable
private fun Round(icon: ImageVector, name: String, side: Int, onClick: () -> Unit) = Box(Modifier.size(side.dp).tap(CircleShape, veil, Color.White.copy(alpha = 0.3f), label = name, onTap = onClick).semantics { contentDescription = name }, Alignment.Center) { Pic(icon, Color.White, (side * 0.5f).dp) }

/** Cut where a chapter begins, with a dot for each moment. */
@Composable
private fun SeekBar(reel: Reel, chapters: List<StreamChapter>, moments: List<Moment>, dragged: Long?, onDrag: (Long, Boolean) -> Unit) {
    val long = reel.duration.coerceAtLeast(1)
    val ink = look.accent
    val at = (dragged ?: reel.at).toFloat() / long
    Box(
        Modifier.fillMaxWidth().height(34.dp).semantics {
            contentDescription = "Place in the film"
            stateDescription = "${clock(reel.at / 1000)} of ${clock(long / 1000)}"
            progressBarRangeInfo = ProgressBarRangeInfo(at.coerceIn(0f, 1f), 0f..1f)
            setProgress { onDrag((it * long).toLong(), true); true }
        }.pointerInput(reel) {
            val inset = 8.dp.toPx()
            fun place(x: Float) = (((x - inset) / (size.width - 2 * inset)).coerceIn(0f, 1f) * long).toLong()
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                var last = place(down.position.x)
                onDrag(last, false)
                while (true) {
                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    last = place(change.position.x)
                    change.consume()
                    if (!change.pressed) break
                    onDrag(last, false)
                }
                // a finger does not hit a dot by itself
                val near = moments.minByOrNull { kotlin.math.abs(it.atMs - last) }?.takeIf { kotlin.math.abs(it.atMs - last) < long / 100 }
                onDrag(near?.atMs ?: last, true)
            }
        }.drawBehind {
            val inset = 8.dp.toPx()
            val wide = size.width - 2 * inset
            val high = (if (dragged != null) 6 else 4).dp.toPx()
            val y = size.height / 2 - high / 2
            fun line(from: Float, to: Float, color: Color) { if (to > from) drawRoundRect(color, Offset(inset + wide * from, y), Size(wide * (to - from), high), CornerRadius(high / 2)) }
            line(0f, 1f, Color.White.copy(alpha = 0.3f))
            line(0f, (reel.buffered.toFloat() / long).coerceIn(0f, 1f), Color.White.copy(alpha = 0.35f))
            line(0f, at.coerceIn(0f, 1f), ink)
            if (chapters.size > 1) for (c in chapters) if (c.startMs in 1 until long) drawRect(Color.Black, Offset(inset + wide * c.startMs / long - 1.dp.toPx(), y - 1), Size(2.dp.toPx(), high + 2))
            for (m in moments) drawCircle(Color(0xFFFFD166), 4.dp.toPx(), Offset(inset + wide * (m.atMs.toFloat() / long).coerceIn(0f, 1f), size.height / 2))
            drawCircle(Color.White, (if (dragged != null) 9 else 6).dp.toPx(), Offset(inset + wide * at.coerceIn(0f, 1f), size.height / 2))
        },
    )
}
