package at.linuxio.predatarr.ui

import android.content.Context
import android.graphics.Bitmap
import android.media.MediaDataSource
import android.media.MediaMetadataRetriever
import androidx.annotation.OptIn
import androidx.compose.runtime.*
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.hls.HlsMediaSource
import androidx.media3.exoplayer.mediacodec.MediaCodecUtil
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import androidx.media3.session.MediaSession
import at.linuxio.predatarr.data.*
import at.linuxio.predatarr.data.gen.*
import java.io.IOException
import kotlin.math.min
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext

// Plays one video of a stream. What is seen of it is in Player.kt.

/** Whether this phone has something to decode [codec] with, as the playlist names it. */
@OptIn(UnstableApi::class)
fun plays(codec: String): Boolean = runCatching { MediaCodecUtil.getDecoderInfos(MimeTypes.getMediaMimeType(codec) ?: return false, false, false).isNotEmpty() }.getOrDefault(false)

/** The sound of a film: one track of each, in the form that this phone plays. */
class Sounds(val tracks: List<StreamAudio>, private val plays: (String) -> Boolean) {
    fun can(track: StreamAudio) = plays(track.codec)

    /** What to begin with. The first in the language somebody wants, or else what the file says. */
    fun first(wish: String): StreamAudio? = tracks.firstOrNull { wish.isNotEmpty() && can(it) && short(it.language) == wish } ?: tracks.sortedWith(compareBy({ !it.default }, { it.index })).firstOrNull(::can)

    companion object {
        fun of(all: List<StreamAudio>, plays: (String) -> Boolean = ::plays) = Sounds(all.filter { it.convertedFrom == null }.map { own -> if (plays(own.codec)) own else all.firstOrNull { it.convertedFrom == own.index && plays(it.codec) } ?: own }, plays)
    }
}

/** Usenet can be silent for a minute: a part of a film is asked for again for as long as that takes. */
@OptIn(UnstableApi::class)
private class Patience : DefaultLoadErrorHandlingPolicy(30) {
    override fun getRetryDelayMsFor(info: LoadErrorHandlingPolicy.LoadErrorInfo): Long {
        val code = (info.exception as? HttpDataSource.InvalidResponseCodeException)?.responseCode
        if (code != null && code in 400..499 && code != 409 && code != 429) return C.TIME_UNSET
        return min(1000L * info.errorCount, 8000)
    }
}

enum class Trouble { NONE, AGAIN, GIVEN_UP }

/** The player for one video. It has to be [close]d. */
@OptIn(UnstableApi::class)
@Stable
class Reel(context: Context, val api: Api, val stream: String, val ready: StreamReady, audio: Int?, startMs: Long, private val onLost: () -> Unit) {
    private val source = HlsMediaSource.Factory(OkHttpDataSource.Factory(api.player)).setLoadErrorHandlingPolicy(Patience())
    val exo: ExoPlayer = ExoPlayer.Builder(context)
        .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true).setHandleAudioBecomingNoisy(true)
        .setSeekBackIncrementMs(10_000).setSeekForwardIncrementMs(10_000).setWakeMode(C.WAKE_MODE_NONE)
        .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(30_000, 60_000, 1_000, 3_000).setBackBuffer(20_000, true).build())
        .build()
    private val session = MediaSession.Builder(context, exo).setId(stream + ready.resumeKey.take(16) + System.nanoTime()).build()

    var audio by mutableStateOf(audio)
        private set
    var at by mutableLongStateOf(startMs)
        private set
    var buffered by mutableLongStateOf(0)
        private set
    var playing by mutableStateOf(false)
        private set
    /** Somebody wants it to play, whether or not there is something to play. */
    var wanted by mutableStateOf(true)
        private set
    var waiting by mutableStateOf(true)
        private set
    var ended by mutableStateOf(false)
        private set
    var seen by mutableStateOf(false)
        private set
    var speed by mutableFloatStateOf(1f)
        private set
    var trouble by mutableStateOf(Trouble.NONE)
        private set
    var frame by mutableStateOf(Extent(ready.width.toInt().coerceAtLeast(1), ready.height.toInt().coerceAtLeast(1)))
        private set
    /** Why it stopped for good. */
    var why by mutableStateOf<String?>(null)
        private set
    private var fails = 0
    private var retryAt = 0L
    val duration get() = ready.durationMs

    init {
        // subtitles are drawn by the app itself: they can be moved then, and look as somebody wants
        exo.trackSelectionParameters = exo.trackSelectionParameters.buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true).build()
        exo.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying; if (isPlaying) { fails = 0; trouble = Trouble.NONE } }
            override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) { wanted = playWhenReady }
            override fun onPlaybackStateChanged(state: Int) { waiting = state == Player.STATE_BUFFERING; ended = state == Player.STATE_ENDED }
            override fun onRenderedFirstFrame() { seen = true }
            override fun onVideoSizeChanged(size: VideoSize) { if (size.width > 0 && size.height > 0) frame = Extent((size.width * size.pixelWidthHeightRatio).toInt(), size.height) }
            override fun onPlayerError(error: PlaybackException) = failed(error)
        })
        load(startMs)
        exo.playWhenReady = true
        exo.prepare()
    }

    private fun load(from: Long) = exo.setMediaSource(
        source.createMediaSource(MediaItem.Builder().setUri(api.url("stream/$stream/master.m3u8", "audio" to audio).toString()).setMediaMetadata(MediaMetadata.Builder().setTitle(ready.releaseName).build()).build()), from,
    )

    private fun failed(error: PlaybackException) {
        val code = (error.cause as? HttpDataSource.InvalidResponseCodeException)?.responseCode
        if (code == 404 || code == 401) onLost()
        fails++
        val decoding = error.errorCode in 4000..4999
        if (fails > if (decoding) 3 else 12) {
            trouble = Trouble.GIVEN_UP
            why = if (decoding) "This phone could not decode this part of the video." else "The stream did not answer any more."
        } else {
            trouble = Trouble.AGAIN
            retryAt = System.currentTimeMillis() + min(2000L shl (fails - 1).coerceAtMost(4), 30_000)
        }
    }

    /** To be called several times a second. */
    fun tick() {
        if (exo.playbackState != Player.STATE_IDLE) at = exo.currentPosition
        buffered = exo.bufferedPosition
        if (trouble == Trouble.AGAIN && System.currentTimeMillis() >= retryAt) { trouble = Trouble.NONE; exo.prepare() }
    }

    fun again() { fails = 0; trouble = Trouble.NONE; why = null; exo.prepare(); exo.play() }
    fun play() { if (ended) exo.seekTo(0); exo.play() }
    fun pause() = exo.pause()
    fun seek(ms: Long) { at = ms.coerceIn(0, duration.coerceAtLeast(0)); exo.seekTo(at) }
    fun skip(ms: Long) = seek(exo.currentPosition + ms)
    fun fast(rate: Float) { speed = rate; exo.setPlaybackSpeed(rate) }

    fun hear(track: Int) {
        audio = track
        load(exo.currentPosition)
        exo.prepare()
    }

    // ---- where somebody is ----

    private var told = -1L

    /** Tells the server how far it is, for the other devices and for the next time. Near the start and the end there is nothing to come back to. */
    suspend fun tell(library: Long?, always: Boolean = false) {
        val seconds = at / 1000
        if (seconds <= 0 || !always && seconds == told) return
        told = seconds
        val length = duration / 1000
        val place = if (seconds < 15 || length > 0 && seconds > length - 30) 0 else seconds
        try {
            withContext(NonCancellable) { api.change("PUT", "positions/${ready.resumeKey}", PositionIn(length.takeIf { it > 0 }, library, place, true.takeIf { length > 0 && seconds >= length * 0.9 })) }
        } catch (_: IOException) {
            // only the other devices stay a little behind
        }
    }

    fun close() {
        session.release()
        exo.release()
    }
}

// ---- subtitles ----

class Line(val from: Long, val to: Long, val text: String)

/** What can be shown below the film. */
sealed interface Words {
    val name: String
    val language: String
    /** Text of the release, by its place in the playlist. */
    data class Track(val index: Int, override val name: String, override val language: String) : Words
    /** Pictures of the release. */
    data class Drawn(val index: Int, override val name: String, override val language: String) : Words
    /** A file somebody has added. */
    data class Added(val file: SubtitleFile) : Words { override val name get() = file.name; override val language get() = file.language }
}

private val stamp = Regex("(?:(\\d+):)?(\\d{1,2}):(\\d{2})\\.(\\d{3})\\s+-->\\s+(?:(\\d+):)?(\\d{1,2}):(\\d{2})\\.(\\d{3})")

/** The lines of a WebVTT file. The server has cleaned them: they hold no more than a little markup. */
fun lines(vtt: String): List<Line> = vtt.replace("\r\n", "\n").split(Regex("\n{2,}")).mapNotNull { block ->
    val rows = block.lines()
    val at = rows.indexOfFirst { "-->" in it }
    val g = (if (at < 0) null else stamp.find(rows[at]))?.groupValues ?: return@mapNotNull null
    fun ms(i: Int) = (g[i].ifEmpty { "0" }.toLong() * 3600 + g[i + 1].toLong() * 60 + g[i + 2].toLong()) * 1000 + g[i + 3].toLong()
    Line(ms(1), ms(5), rows.drop(at + 1).joinToString("\n").trim()).takeIf { it.text.isNotEmpty() }
}

/** The parts of a playlist: where each begins, and its address. */
class Playlist(text: String) {
    val starts = mutableListOf(0L)
    val files = mutableListOf<String>()

    init {
        var length = 0.0
        var sum = 0.0
        for (line in text.lines()) {
            if (line.startsWith("#EXTINF:")) length = line.substring(8).substringBefore(',').toDoubleOrNull() ?: 0.0
            else if (line.isNotBlank() && !line.startsWith("#")) { sum += length; starts += (sum * 1000).toLong(); files += line.trim() }
        }
    }

    fun at(ms: Long): Int = (starts.indexOfLast { it <= ms }).coerceIn(0, (files.size - 1).coerceAtLeast(0))
}

/** Fetches the lines of one track around where the film is, as far as they are needed. */
class LineLoader(private val api: Api, stream: String, index: Int) {
    private val address = api.url("stream/$stream/subs/$index.m3u8")
    private var playlist: Playlist? = null
    private val parts = mutableStateMapOf<Int, List<Line>>()
    private val failed = mutableMapOf<Int, Long>()

    /** Fetches what is missing for [ms] and half a minute after it. */
    suspend fun near(ms: Long) = try {
        val list = playlist ?: Playlist(api.ask("GET", address, null).second).also { playlist = it }
        if (list.files.isNotEmpty()) for (n in (list.at(ms - 5000) - 1).coerceAtLeast(0)..list.at(ms + 30_000)) {
            if (n in parts || (failed[n] ?: 0) > System.currentTimeMillis()) continue
            try { parts[n] = lines(api.ask("GET", address.resolve(list.files[n])!!, null).second) } catch (_: IOException) { failed[n] = System.currentTimeMillis() + 4000 }
            // where the film is comes first
            break
        }
        Unit
    } catch (_: IOException) {
        // there is another try in a moment
    }

    fun all(): List<Line> = parts.values.flatten()
}

fun List<Line>.at(ms: Long): List<String> = filter { ms >= it.from && ms < it.to }.sortedBy { it.from }.map { it.text }.distinct()

/** Subtitles that are pictures: asked for by the stretch, and kept for the last few of them. */
class DrawnLoader(private val api: Api, private val stream: String, private val index: Int) {
    private class Stretch(val out: PictureSegmentOut, val at: Long)
    private var kept by mutableStateOf(emptyList<Stretch>())
    private val pictures = mutableMapOf<String, ImageBitmap?>()

    suspend fun near(ms: Long) {
        for (want in listOf(ms, ms + 5000)) {
            val now = System.currentTimeMillis()
            if (kept.any { want >= it.out.fromMs && want < it.out.toMs && (it.out.complete || now - it.at < 3000) }) continue
            try {
                val next = Stretch(api.get("stream/$stream/pictures/$index", "at" to want.coerceAtLeast(0)), now)
                kept = (kept.filter { it.out.fromMs != next.out.fromMs } + next).takeLast(12)
            } catch (_: IOException) { return }
        }
    }

    fun at(ms: Long): PictureCue? {
        val last = kept.flatMap { it.out.cues }.filter { it.startMs <= ms }.maxByOrNull { it.startMs } ?: return null
        return last.takeIf { it.pictures.isNotEmpty() && (it.endMs == null || ms < it.endMs) }
    }

    fun picture(src: String): ImageBitmap? = pictures.getOrPut(src) {
        if (pictures.size > 40) pictures.clear()
        runCatching { android.util.Base64.decode(src.substringAfter(','), android.util.Base64.DEFAULT).let { android.graphics.BitmapFactory.decodeByteArray(it, 0, it.size) }.asImageBitmap() }.getOrNull()
    }
}

// ---- pictures over the seek bar ----

/** Makes a small picture of a place in the film, from the one frame of it that the server sends. */
class Peeks(private val api: Api, private val stream: String) {
    private var playlist: Playlist? = null
    private var head: ByteArray? = null
    private val made = object : LinkedHashMap<Int, ImageBitmap?>(32, 0.75f, true) { override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, ImageBitmap?>) = size > 80 }

    fun known(ms: Long): ImageBitmap? = playlist?.let { made[it.at(ms)] }

    suspend fun at(ms: Long): ImageBitmap? = try {
        val list = playlist ?: Playlist(api.ask("GET", api.url("stream/$stream/index.m3u8"), null).second).also { playlist = it }
        val n = list.at(ms)
        if (n !in made) {
            val first = head ?: api.bytes(api.url("stream/$stream/init.mp4")).also { head = it }
            made[n] = decoded(first + api.bytes(api.url("stream/$stream/preview/$n.m4s")))
        }
        made[n]
    } catch (_: IOException) {
        null
    }

    private suspend fun decoded(film: ByteArray): ImageBitmap? = withContext(Dispatchers.IO) {
        val reader = MediaMetadataRetriever()
        try {
            reader.setDataSource(Bytes(film))
            reader.getFrameAtTime(-1)?.let { b -> Bitmap.createScaledBitmap(b, min(384, b.width), (min(384, b.width).toFloat() * b.height / b.width).toInt().coerceAtLeast(1), true).asImageBitmap() }
        } catch (_: RuntimeException) {
            null
        } finally {
            reader.release()
        }
    }

    private class Bytes(private val all: ByteArray) : MediaDataSource() {
        override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (position >= all.size) return -1
            val n = min(size, all.size - position.toInt())
            all.copyInto(buffer, offset, position.toInt(), position.toInt() + n)
            return n
        }
        override fun getSize() = all.size.toLong()
        override fun close() = Unit
    }
}
