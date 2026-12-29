package at.linuxio.predatarr.ui

import android.app.PictureInPictureParams
import android.content.Intent
import android.content.pm.ActivityInfo
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.app.PictureInPictureModeChangedInfo
import androidx.core.net.toUri
import androidx.core.util.Consumer
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.LifecycleStartEffect
import at.linuxio.predatarr.data.*
import at.linuxio.predatarr.data.gen.*
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// One stream, from the first question to the server to the end of the film (docs/specs/streaming.md).

/** What the page knows of its stream. */
@Stable
private class Show(val shell: Shell, val start: Start) {
    val watching = shell.app.watching
    var info by mutableStateOf<StreamInfo?>(null)
    var trouble by mutableStateOf<String?>(null)
    var gone by mutableStateOf(false)
    /** Where to begin, in milliseconds: a moment, or what somebody has answered. */
    var from by mutableStateOf<Long?>(null)
    /** The way to a moment is not done yet. */
    var jumping by mutableStateOf(start is Start.Moment)
    /** The search it comes from, for another copy of it. */
    var origin by mutableStateOf((start as? Start.Result)?.takeIf { it.search != null && it.row != null }?.let { AnotherIn(row = it.row!!, search = it.search!!, tried = emptyList()) })
    private val api get() = shell.api

    suspend fun begin() {
        // a stream that ended goes on where somebody was, which the server knows, not where it once began
        val on = gone
        trouble = null
        gone = false
        info = null
        from = null
        jumping = start is Start.Moment
        try {
            when (start) {
                is Start.Entry -> { from = start.at.takeIf { !on }; info = api.make("POST", "nzb-library/${start.id}/stream") }
                is Start.Kept -> info = api.make("POST", "kept-nzbs/${start.key}/stream")
                is Start.Result -> info = api.send("POST", "stream", StartIn(start.others.map { StartCopy(it.indexer, it.token) }, start.indexer, start.token))
                is Start.Running -> info = api.get("stream/${start.id}")
                is Start.Moment -> jump(api.get("moments/${start.id}"))
            }
        } catch (e: IOException) {
            if (start is Start.Running && e is Refused && e.status == 404) gone = true else if (!shell.noted(e)) trouble = e.message
        }
    }

    /** A release with several videos opens on its first one: that of the moment is taken instead. */
    private suspend fun jump(to: MomentPlace) {
        info = api.make("POST", "nzb-library/${to.libraryId}/stream")
        while (info?.phase !in listOf("ready", "browse", "failed")) { delay(300); info = api.get("stream/${info!!.id}") }
        val now = info!!
        if (now.phase != "failed" && !(now.phase == "ready" && (to.onlyVideo || now.ready?.resumeKey == to.resumeKey))) {
            if (now.phase == "ready") api.make<StreamInfo>("POST", "stream/${now.id}/browse")
            val videos = api.get<StreamFiles>("stream/${now.id}/files").entries.filter { it.kind == "video" }
            val video = videos.firstOrNull { it.resumeKey == to.resumeKey } ?: videos.firstOrNull().takeIf { to.onlyVideo } ?: throw Unreachable("That moment is gone, or its video is no longer in this release.")
            info = api.make("POST", "stream/${now.id}/files/${video.id}/play")
        }
        from = to.atMs
        jumping = false
    }

    /** Looks how it is, for as long as somebody watches and it is there. That also tells the server that somebody does. */
    suspend fun follow() {
        while (!gone) {
            val now = info ?: return
            delay(when (now.phase) { "ready", "browse", "failed" -> 5000L; else -> if (now.progress.elapsedMs < 5000) 250L else 600L })
            if (now.phase == "failed" && !now.unlockable) continue
            look()
        }
    }

    suspend fun look() {
        val id = info?.id ?: return
        try {
            val next = api.get<StreamInfo>("stream/$id")
            if (info?.id == id) info = next
        } catch (e: IOException) {
            if (e is Refused && e.status == 404) gone = true else shell.noted(e)
        }
    }

    fun swap(next: StreamInfo) { from = null; info = next }

    fun stop() {
        val id = info?.id ?: return
        shell.app.scope.launch { try { shell.api.delete("stream/$id") } catch (_: IOException) { /* it ends by itself soon */ } }
    }
}

@Composable
fun WatchPage(start: Start) {
    val shell = shell
    val show = remember(start) { Show(shell, start) }
    // It follows the stream until somebody leaves, so it must not be a [Shell.run]: the app would count as busy all the while.
    var tries by remember(start) { mutableIntStateOf(0) }
    LaunchedEffect(show, tries) { show.begin(); show.follow() }
    DisposableEffect(show) { onDispose { show.stop(); shell.full = false } }
    val info = show.info
    val ready = info?.ready
    if (info != null && ready != null && info.phase == "ready" && !show.gone && !show.jumping) key(info.id, ready.resumeKey, info.fileName) { Playing(show, info, ready) }
    else Column(Modifier.fillMaxSize()) {
        TopBar(info?.fileName ?: "Watch", { shell.back() })
        when {
            show.gone -> Empty(Icons.Screen, "This stream has ended", "Streams stop after a few minutes without a viewer.", if (start is Start.Running) null else "Start it again") { tries++ }
            show.trouble != null -> Empty(Icons.Server, "It could not be started", show.trouble!!, "Try again") { tries++ }
            info == null -> Muted("Starting the stream…", Modifier.padding(24.dp))
            info.phase == "browse" -> Files(show, info)
            else -> Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                if (info.phase == "failed") Failed(show, info) else Muted("Preparing the stream…")
                Steps(info, false)
                Details(info)
            }
        }
    }
}

@Composable
private fun Failed(show: Show, info: StreamInfo) {
    val shell = shell
    Notice(info.failure?.message ?: "It could not be prepared.", danger = true, title = "This release cannot be streamed")
    show.origin?.let { from ->
        Button("Try another copy", Modifier.fillMaxWidth(), Icons.Replace, primary = true, enabled = !shell.busy) {
            shell.run {
                shell.say("Looking for another release of it, and checking that your providers have it…")
                val next = shell.api.send<AnotherIn, AnotherOut>("POST", "stream/${info.id}/another", from)
                show.origin = AnotherIn(next.row, from.search, (from.tried - from.row + from.row).takeLast(64))
                show.swap(next.stream)
            }
        }
    }
    if (info.unlockable) {
        var word by remember { mutableStateOf("") }
        Card {
            Field(word, { word = it.take(256) }, "Password", hint = "It is not logged. Once it opens the release, it is kept with it in the NZB library, if you save it there.", typed = Typed.CODE, last = true)
            Button("Open the release", Modifier.fillMaxWidth(), Icons.Key, enabled = word.isNotBlank() && !shell.busy) { shell.run { show.swap(shell.api.send("POST", "stream/${info.id}/password", StreamPassword(word))); word = "" } }
        }
    }
    More(show, info)
}

/** What can be done with the release, whether or not it plays. */
@Composable
private fun More(show: Show, info: StreamInfo) {
    val shell = shell
    val save = rememberSaver("video/x-matroska")
    Chips {
        if (info.browsable && info.phase in listOf("ready", "failed")) Chip("Files", icon = Icons.Folder) { shell.run { show.swap(shell.api.make("POST", "stream/${info.id}/browse")) } }
        if (info.libraryId != null) Chip("In the NZB library", true, Icons.Check) { shell.open(Page.Nzbs(0)) }
        else if (info.saveable) Chip("Save NZB", icon = Icons.Bookmark) { shell.nzbs("Saved to the NZB library.") { show.info = info.copy(libraryId = make<NzbEntry>("POST", "stream/${info.id}/save").id) } }
        if (info.phase == "ready") Chip("Download video", icon = Icons.Download) { save(info.fileName?.substringAfterLast('/') ?: "video.mkv", shell.api.url("stream/${info.id}/download")) }
    }
    if (info.downloadStopped) Notice("Your providers could not deliver part of this video, so the file is incomplete. Save the NZB to fetch it with a downloader that can repair it.", danger = true, title = "The download stopped")
}

// ---- while it plays ----

@Composable
private fun Playing(show: Show, info: StreamInfo, ready: StreamReady) {
    val shell = shell
    val sounds = remember(ready.audio.size) { Sounds.of(ready.audio) }
    val able = remember(ready.videoCodec) { plays(ready.videoCodec) }
    var anyway by rememberSaveable { mutableStateOf(false) }
    var place by remember { mutableStateOf<Long?>(null) }
    LaunchedEffect(Unit) {
        // the other devices may know a place; a film does not wait long for them
        if (show.from == null) place = kotlinx.coroutines.withTimeoutOrNull(2500) { try { shell.api.get<Position>("positions/${ready.resumeKey}").takeIf { it.seconds >= 15 }?.let { it.seconds * 1000 } } catch (_: IOException) { null } }.also { if (it == null) show.from = 0 }
    }
    val from = show.from
    if (from != null && (able || anyway)) Stage(show, info, ready, sounds, from)
    else Column(Modifier.fillMaxSize()) {
        TopBar(ready.releaseName, { shell.back() })
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
            if (!able && !anyway) {
                Notice("The video is ${videoName(ready.videoCodec)}. It is sent as it is, and this phone says it has no decoder for it.", title = "This phone may not play this video")
                Button("Try anyway", Modifier.fillMaxWidth(), Icons.Play, primary = true) { anyway = true }
            } else if (place != null) Card(title = "Go on where you stopped?") {
                Button("Go on at ${clock(place!! / 1000)}", Modifier.fillMaxWidth(), Icons.Play, primary = true) { show.from = place }
                Button("From the beginning", Modifier.fillMaxWidth(), Icons.Refresh) { show.from = 0 }
            }
            More(show, info)
            Steps(info, false)
            Details(info)
        }
    }
}

private val speeds = listOf(0.5f, 0.75f, 1f, 1.25f, 1.5f, 1.75f, 2f)

@Composable
private fun Stage(show: Show, info: StreamInfo, ready: StreamReady, sounds: Sounds, from: Long) {
    val shell = shell
    val context = LocalContext.current
    val activity = remember(context) { context.activity() }
    val scope = rememberCoroutineScope()
    var watching by remember { mutableStateOf(show.watching.value) }
    fun keep(next: Watching) { watching = next; show.watching.value = next }
    val reel = remember { Reel(context.applicationContext, shell.api, info.id, ready, sounds.first(watching.audio)?.index?.toInt(), from) { scope.launch { show.look() } } }
    val library by rememberUpdatedState(info.libraryId)
    DisposableEffect(reel) { onDispose { shell.app.scope.launch { reel.tell(library, true) }; reel.close() } }
    LaunchedEffect(reel) { while (true) { delay(30_000); if (reel.playing) reel.tell(library) } }
    LaunchedEffect(reel.wanted) { if (!reel.wanted) reel.tell(library, true) }

    // ---- what is shown below the film ----
    var added by remember { mutableStateOf(emptyList<SubtitleFile>()) }
    LaunchedEffect(info.libraryId) { if (info.libraryId != null) try { added = (shell.api.get<SavedSubtitles>("stream/${info.id}/saved-subtitles").subtitles + added).distinctBy { it.id ?: it } } catch (_: IOException) { } }
    val tracks: List<Words> = remember(added, ready) {
        ready.subtitles.mapIndexed { i, t -> Words.Track(i, listOfNotNull(t.name.ifEmpty { language(short(t.language).ifEmpty { "und" }).upper() }, "forced".takeIf { t.forced }).joinToString(", "), t.language) } +
            ready.imageSubtitles.map { Words.Drawn(it.index.toInt(), "${it.name.ifEmpty { language(short(it.language).ifEmpty { "und" }).upper() }} (pictures)", it.language) } + added.map { Words.Added(it) }
    }
    val heard = short(sounds.tracks.firstOrNull { it.index.toInt() == reel.audio }?.language)
    var words by remember { mutableStateOf(chosen(ready, tracks, heard, watching)) }
    val below = remember(words) {
        when (val w = words) {
            null -> Below(null, null, null)
            is Words.Track -> Below(null, LineLoader(shell.api, info.id, w.index), null)
            is Words.Drawn -> Below(null, null, DrawnLoader(shell.api, info.id, w.index))
            is Words.Added -> Below(w.file.cues.map { Line(it.startMs, it.endMs, it.text) }, null, null)
        }
    }
    val delayed = watching.delays[ready.copyKey] ?: 0.0
    val preset = watching.shaders[ready.copyKey]?.let { id -> presets.firstOrNull { it.id == id } }
    val eye = remember { Eye() }

    // ---- moments ----
    var moments by remember { mutableStateOf(emptyList<Moment>()) }
    LaunchedEffect(info.libraryId) { if (info.libraryId != null) try { moments = shell.api.get("stream/${info.id}/moments") } catch (_: IOException) { } }

    // ---- the whole screen, and the small window over other apps ----
    var full by rememberSaveable { mutableStateOf(false) }
    val window = LocalWindowInfo.current.containerDpSize
    val side = window.width > window.height && window.height < 560.dp
    var small by remember { mutableStateOf(false) }
    if (activity is ComponentActivity) DisposableEffect(activity) {
        val heardOf = Consumer<PictureInPictureModeChangedInfo> { small = it.isInPictureInPictureMode }
        activity.addOnPictureInPictureModeChangedListener(heardOf)
        onDispose { activity.removeOnPictureInPictureModeChangedListener(heardOf); activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
    }
    val large = full || side || small
    SideEffect { shell.full = large }
    if (activity != null) DisposableEffect(large) {
        val bars = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
        if (large) { bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE; bars.hide(WindowInsetsCompat.Type.systemBars()) }
        onDispose { if (large) bars.show(WindowInsetsCompat.Type.systemBars()) }
    }
    fun fill(on: Boolean) {
        full = on
        activity?.requestedOrientation = if (!on) (if (side) ActivityInfo.SCREEN_ORIENTATION_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED)
        else if (reel.frame.w > reel.frame.h) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
    BackHandler(large && !small) { fill(false) }
    LifecycleStartEffect(reel) { onStopOrDispose { reel.pause() } }

    // ---- what the buttons open ----
    var menu by remember { mutableStateOf<String?>(null) }
    var poster by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    val acts = listOfNotNull(
        Act(Icons.Pin, "Moments") { menu = "moments" }.takeIf { info.libraryId != null || info.saveable },
        Act(Icons.List, "Chapters") { menu = "chapters" }.takeIf { ready.chapters.size > 1 },
        Act(Icons.Captions, "Subtitles", words != null) { menu = "subtitles" },
        Act(Icons.Sound, "Sound") { menu = "sound" }.takeIf { sounds.tracks.size > 1 },
        Act(Icons.More, "More of the player", preset != null || reel.speed != 1f) { menu = "more" },
    )
    Column(Modifier.fillMaxSize()) {
        if (!large) TopBar(ready.releaseName, { shell.back() })
        FilmStage(
            reel, below, (delayed * 1000).toLong(), watching.look, preset, eye, ready.chapters, moments, waitNote(info), large, small, acts, ready.releaseName,
            // it stays the same picture when it grows
            if (large) Modifier.fillMaxSize() else Modifier.fillMaxWidth().aspectRatio((reel.frame.w.toFloat() / reel.frame.h).coerceIn(1f, 2.4f)),
            { fill(!large) }, { why -> keep(watching.shaded(ready.copyKey, null)); shell.say("The picture shader is off: $why.") },
            { shell.run { poster = eye.look() }; Unit }.takeIf { info.saveable || info.libraryId != null },
        )
        if (!large) Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
            Banners(info, ready, sounds, reel)
            NextUp(show, info, reel, watching.goOn) { keep(watching.copy(goOn = it)) }
            More(show, info)
            Card(spacing = 0.dp) {
                NavRow("Subtitle timing and look", if (delayed != 0.0) "%+.1f s".format(delayed) else null, Icons.Captions) { menu = "look" }
                NavRow("Languages to start with", parts(watching.audio.ifEmpty { null }?.let { "sound: ${language(it)}" }, when (watching.subs) { "" -> null; "off" -> "no subtitles"; else -> "subtitles: ${language(watching.subs)}" }).ifEmpty { "As the file says" }, Icons.Languages) { menu = "languages" }
                NavRow("On another screen or in another app", null, Icons.Cast) { menu = "cast" }
            }
            Steps(info, reel.seen)
            Details(info)
        }
    }

    // ---- the menus ----
    @Composable fun Menu(name: String, title: String, content: @Composable ColumnScope.() -> Unit) = BottomSheet(title.takeIf { menu == name }, { it }, { if (menu == name) menu = null }) { Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(10.dp), content = content) }
    fun say(next: Words?) { words = next; menu = null; keep(watching.chose(heard, if (next == null) "off" else short(next.language))) }

    Menu("sound", "Sound") { Column { for (t in sounds.tracks) Tap(soundName(t) + if (sounds.can(t)) "" else ", cannot play here", t.index.toInt() == reel.audio, sounds.can(t)) { menu = null; if (t.index.toInt() != reel.audio) reel.hear(t.index.toInt()) } } }
    Menu("chapters", "Chapters") { Column { ready.chapters.forEachIndexed { i, c -> Tap("${clock(c.startMs / 1000)}  ${c.title}", reel.at >= c.startMs && reel.at < (ready.chapters.getOrNull(i + 1)?.startMs ?: Long.MAX_VALUE)) { menu = null; reel.seek(c.startMs) } } } }
    var keepIt by remember { mutableStateOf(false) }
    val choose = rememberChooser("*/*", most = 1 shl 20) { file ->
        if (!Regex("\\.(srt|vtt|ass|ssa)$", RegexOption.IGNORE_CASE).containsMatchIn(file.name)) throw IOException("Only .srt, .vtt, .ass and .ssa files are read.")
        val next = shell.api.send<UploadIn, SubtitleFile>("POST", "stream/${info.id}/subtitle-file", UploadIn(hex(file.bytes), file.name, keepIt && info.libraryId != null))
        added = added + next
        words = Words.Added(next)
        shell.say("Added ${next.name}, with ${number(next.cues.size)} lines.")
    }
    Menu("subtitles", "Subtitles") {
        Column {
            Tap("Off", words == null) { say(null) }
            for (t in tracks) Tap(t.name, t == words) { say(t) }
        }
        if (info.libraryId != null) Toggle("Keep an added file with the library entry", keepIt) { keepIt = it }
        Button("Add a subtitle file", Modifier.fillMaxWidth(), Icons.Plus) { menu = null; choose() }
        for (file in added.filter { it.id != null }) TextButton("Remove the saved “${file.name}”") { shell.run { shell.api.delete("stream/${info.id}/saved-subtitles/${file.id}"); added = added - file; if ((words as? Words.Added)?.file == file) words = null } }
        TextButton("Timing and look") { menu = "look" }
    }
    Menu("look", "Subtitle timing and look") {
        fun move(by: Double) = keep(watching.delayed(ready.copyKey, (Math.round((delayed + by) * 10) / 10.0).coerceIn(-60.0, 60.0)))
        Label("Delay: %+.1f s".format(delayed))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { for (by in listOf(-0.5, -0.1, 0.1, 0.5)) Button("%+.1f".format(by), Modifier.weight(1f)) { move(by) } }
        Muted("More shows them later. It is kept for this release.")
        if (delayed != 0.0) TextButton("No delay") { keep(watching.delayed(ready.copyKey, 0.0)) }
        val look = watching.look
        Choice("Size", listOf(75, 100, 125, 150, 200).map { it to "$it%" }, look.size) { keep(watching.copy(look = look.copy(size = it))) }
        Choice("Colour", subtitleColors.keys.map { it to it.upper() }, look.color) { keep(watching.copy(look = look.copy(color = it))) }
        Choice("Ground", subtitleGrounds.keys.map { it to it.upper() }, look.background) { keep(watching.copy(look = look.copy(background = it))) }
        Choice("Place", listOf(0 to "Bottom", 2 to "A little higher", 4 to "Higher", 6 to "Highest"), look.lift) { keep(watching.copy(look = look.copy(lift = it))) }
    }
    Menu("languages", "Languages to start with") {
        val codes = ((ready.audio.map { short(it.language) } + ready.subtitles.map { short(it.language) } + listOf(watching.audio, watching.subs) + listOf("en", "de", "fr", "es", "it", "ja", "ko", "zh", "ru", "pt", "nl", "pl")).filter { it.isNotEmpty() && it != "off" }).distinct().map { it to language(it) }
        Pick("Sound", listOf("" to "As the file says") + codes, watching.audio, hint = "Starts with this sound if the film has it.") { keep(watching.copy(audio = it)) }
        Pick("Subtitles", listOf("" to "As the file says", "off" to "Off") + codes, watching.subs, hint = "Without a choice, forced subtitles show when the sound is not in your language. What you pick in the player is remembered for each language of the sound.") { keep(watching.copy(subs = it)) }
        Muted("This counts from the next film on.")
    }
    Menu("more", "Player") {
        Choice("Speed", speeds.map { it to if (it == 1f) "Normal" else "${plain(it.toDouble())}×" }, reel.speed) { reel.fast(it) }
        Column {
            NavRow("Picture shader", preset?.name ?: "Off", Icons.Sparkles) { menu = "shader" }
            NavRow("Small window over other apps", null, Icons.Small, arrow = false) {
                menu = null
                val shape = reel.frame.let { Rational(it.w, it.h) }.let { if (it.toFloat() in 0.42f..2.38f) it else Rational(16, 9) }
                if (activity?.enterPictureInPictureMode(PictureInPictureParams.Builder().setAspectRatio(shape).build()) != true) shell.say("The phone does not allow a small window for this app.")
            }
            NavRow("On another screen or in another app", null, Icons.Cast) { menu = "cast" }
            NavRow("Subtitle timing and look", null, Icons.Captions) { menu = "look" }
        }
    }
    Menu("shader", "Picture shader") {
        Muted("The phone draws the picture anew, which needs battery. It is kept for this release.")
        if (ready.videoRange != "SDR") Notice("Shaders are made for ordinary video. The colours of this one (${ready.videoRange}) will look pale.")
        fun choosePreset(id: String?) { menu = null; keep(watching.shaded(ready.copyKey, id)) }
        Column {
            Tap("Off", preset == null) { choosePreset(null) }
            for ((kind, all) in presets.groupBy { it.kind }) { Section(kind); for (p in all) Tap(p.name, p == preset, hint = p.hint) { choosePreset(p.id) } }
        }
    }
    Menu("moments", "Moments") { Moments(show, info, reel, moments, { moments = it }) { menu = null } }
    Menu("cast", "On another screen") { Casting(info, reel) { menu = null } }
    PosterQuestion(show, info, poster) { poster = null }
}

/** What to begin with: a track, or nothing. */
private fun chosen(ready: StreamReady, tracks: List<Words>, heard: String, watching: Watching): Words? {
    val wish = watching.byAudio[heard]?.takeIf { heard.isNotEmpty() && it.isNotEmpty() } ?: watching.subs
    val texts = ready.subtitles.withIndex().toList()
    fun track(index: Int?) = tracks.firstOrNull { it is Words.Track && it.index == index }
    if (wish == "off") return null
    if (wish.isNotEmpty()) {
        val mine = texts.filter { short(it.value.language) == wish }.sortedBy { it.value.external }
        (mine.firstOrNull { !it.value.forced } ?: mine.firstOrNull())?.let { return track(it.index) }
        return tracks.firstOrNull { it is Words.Drawn && short(it.language) == wish }
    }
    if (watching.audio.isNotEmpty() && heard != watching.audio) texts.filter { it.value.forced }.let { forced -> (forced.firstOrNull { short(it.value.language) == watching.audio } ?: forced.firstOrNull())?.let { return track(it.index) } }
    return texts.firstOrNull { it.value.default || it.value.forced && short(it.value.language) == heard }?.let { track(it.index) } ?: ready.imageSubtitles.firstOrNull { it.default || it.forced }?.let { d -> tracks.firstOrNull { it is Words.Drawn && it.index == d.index.toInt() } }
}

/** One of several to choose from. */
@Composable
private fun Tap(text: String, on: Boolean, enabled: Boolean = true, hint: String? = null, onClick: () -> Unit) = NavRow(text, hint, tint = look.accent, arrow = false, trailing = { if (on) Pic(Icons.Check, look.accentText, 20.dp) }, chosen = on) { if (enabled) onClick() }

@Composable
private fun Banners(info: StreamInfo, ready: StreamReady, sounds: Sounds, reel: Reel) {
    val h = ready.health
    val here = info.progress.onDisk == "all"
    val lines = listOfNotNull(
        if (h.verdict == "degraded") "Some articles are missing from your providers (${number(h.missing)} of ${number(h.sampled)} checked). Expect short glitches." else null,
        if (h.slow && !here) "Your providers download at %.1f MB/s, but this video needs about %.1f MB/s. Expect stalls.".format(h.mbps, h.bitrateMbps) else null,
        if (ready.silentAudioFrames > 0) "Part of this sound uses a coding the server cannot decode yet, so some stretches are silent." else null,
        if (ready.missingArticles + ready.unavailableArticles > 0) "So far ${number(ready.missingArticles)} articles were missing and ${number(ready.unavailableArticles)} could not be fetched (${size(ready.gapBytes)} skipped)." else null,
        if (ready.videoConverted) "The server converts this video. Starting and seeking can take a moment." else null,
        if (reel.audio == null && ready.audio.isNotEmpty()) "No sound: this phone cannot decode ${sounds.tracks.map { audioName(it.codec) }.distinct().joinToString(", ")}." else null,
    )
    for (line in lines) Notice(line, Icons.Info)
}

/** The next video of the release, and the next entry of the folder. */
@Composable
private fun NextUp(show: Show, info: StreamInfo, reel: Reel, goOn: Boolean, onGoOn: (Boolean) -> Unit) {
    val shell = shell
    val here = spot
    val files = if (info.browsable) rememberLoaded<StreamFiles>("files ${info.id}") { get("stream/${info.id}/files") }.value else null
    val nzbs = if (info.libraryId != null) rememberNzbs().value else null
    val videos = files?.entries.orEmpty().filter { it.kind == "video" }.sortedWith { a, b -> natural(a.name, b.name) }
    val at = videos.indexOfFirst { it.name == info.fileName || it.resumeKey == reel.ready.resumeKey }
    val mine = nzbs?.entries?.firstOrNull { it.id == info.libraryId }
    val beside = nzbs?.entries.orEmpty().filter { it.folderId == mine?.folderId }.sortedWith { a, b -> natural(a.name, b.name) }
    val nextEntry = if (mine != null) beside.getOrNull(beside.indexOf(mine) + 1) else null
    fun play(file: StreamEntry) = shell.run {
        reel.tell(info.libraryId, true)
        shell.api.make<StreamInfo>("POST", "stream/${info.id}/browse")
        show.swap(shell.api.make("POST", "stream/${info.id}/files/${file.id}/play"))
    }
    val nextFile = if (at >= 0) videos.getOrNull(at + 1) else null
    fun next() { if (nextFile != null) play(nextFile) else if (nextEntry != null && shell.nav.top.key == here.key) shell.nav.swap(Page.Watch(Start.Entry(nextEntry.id))) }
    val name = nextFile?.name?.substringAfterLast('/') ?: nextEntry?.name ?: if (videos.size < 2) return else null
    var left by remember { mutableIntStateOf(-1) }
    LaunchedEffect(reel.ended, goOn, name) {
        left = -1
        if (reel.ended && goOn && name != null) { for (n in 5 downTo 1) { left = n; delay(1000) }; left = -1; next() }
    }
    Card(title = if (videos.size > 1 && at >= 0) "${at + 1} of ${videos.size} in this release" else "Next in the folder") {
        if (name != null) Muted(if (left > 0) "Next: $name in $left s." else name)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (at > 0) Button("Previous", Modifier.weight(1f), Icons.Before, enabled = !shell.busy) { play(videos[at - 1]) }
            if (name != null) Button(if (left > 0) "Play now" else "Next", Modifier.weight(1f), Icons.After, primary = left > 0, enabled = !shell.busy) { next() }
        }
        Toggle("Play the next one by itself", goOn, onChange = onGoOn)
    }
}

/** "Episode 2" before "Episode 10". */
fun natural(a: String, b: String): Int {
    val parts = Regex("\\d+|\\D+")
    val x = parts.findAll(a.lowercase()).map { it.value }.toList()
    val y = parts.findAll(b.lowercase()).map { it.value }.toList()
    for (i in 0 until minOf(x.size, y.size)) {
        val n = x[i].toBigIntegerOrNull()
        val m = y[i].toBigIntegerOrNull()
        val c = if (n != null && m != null) n.compareTo(m) else x[i].compareTo(y[i])
        if (c != 0) return c
    }
    return x.size - y.size
}

@Composable
private fun ColumnScope.Moments(show: Show, info: StreamInfo, reel: Reel, moments: List<Moment>, onChange: (List<Moment>) -> Unit, onClose: () -> Unit) {
    val shell = shell
    var at by remember { mutableLongStateOf(reel.at) }
    var note by remember { mutableStateOf("") }
    var one by remember { mutableStateOf<Moment?>(null) }
    val now = one
    if (now != null) {
        var text by remember(now.id) { mutableStateOf(now.note) }
        Field(text, { text = it.take(200) }, "Note at ${clock(now.atMs / 1000)}", last = true)
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button("Delete", Modifier.weight(1f), Icons.Trash, danger = true) { shell.nzbs("Deleted.") { delete("moments/${now.id}"); onChange(moments - now); one = null } }
            Button("Save", Modifier.weight(1f), primary = true) { shell.nzbs("Saved.") { change("PATCH", "moments/${now.id}", MomentNote(text.trim())); onChange(moments.map { if (it.id == now.id) it.copy(note = text.trim()) else it }); one = null } }
        }
        return
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Save the spot at ${clock(at / 1000)}", Modifier.weight(1f))
        Chip("−5 s") { at = (at - 5000).coerceAtLeast(0) }
        Chip("+5 s") { at = (at + 5000).coerceAtMost(reel.duration) }
    }
    Field(note, { note = it.take(200) }, "Note, if you like", last = true)
    if (info.libraryId == null) Muted("The release is saved to the NZB library with it.")
    Button("Save the moment", Modifier.fillMaxWidth(), Icons.Pin, primary = true, enabled = !shell.busy) {
        shell.nzbs("Moment saved at ${clock(at / 1000)}.") {
            if (info.libraryId == null) show.info = info.copy(libraryId = make<NzbEntry>("POST", "stream/${info.id}/save").id)
            onChange((moments + send<MomentIn, Moment>("POST", "stream/${info.id}/moments", MomentIn(at, note.trim()))).sortedBy { it.atMs })
            onClose()
        }
    }
    if (moments.isNotEmpty()) Column {
        for (m in moments) NavRow(m.note.ifEmpty { "No note" }, clock(m.atMs / 1000), Icons.Pin, arrow = false, trailing = { IconButton(Icons.Pencil, "Change the moment at ${clock(m.atMs / 1000)}", tint = look.muted) { one = m } }) { onClose(); reel.seek(m.atMs) }
    }
}

/** A link that carries its own permission, for one stream and twelve hours: a television or another app has no key to the server. */
@Composable
private fun ColumnScope.Casting(info: StreamInfo, reel: Reel, onClose: () -> Unit) {
    val shell = shell
    val context = LocalContext.current
    val copy = rememberCopy()
    val link = remember { Loaded<CastLink>() }
    LaunchedEffect(link) { link.load(shell) { shell.api.send("POST", "stream/${info.id}/cast", CastIn(reel.audio?.toLong())) } }
    Await(link.value, link.trouble, {}) { to ->
        val address = to.httpUrl ?: to.url
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Muted("This link plays the film without a sign-in, for twelve hours at most and only while the stream runs. Give it to nobody you would not let watch.")
            Button("Open in a player app", Modifier.fillMaxWidth(), Icons.Outside, primary = true) {
                onClose()
                reel.pause()
                try { context.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(address.toUri(), "application/vnd.apple.mpegurl")) } catch (_: android.content.ActivityNotFoundException) { shell.say("No app on this phone plays such a link. VLC does, and it can also hand it to a television.") }
            }
            Button("Send the link", Modifier.fillMaxWidth(), Icons.Send) { onClose(); context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, address), null)) }
            Button("Copy the link", Modifier.fillMaxWidth(), Icons.Copy) { copy(address, "Link copied.") }
            if (to.httpUrl == null) Muted("A television takes this link only if it trusts the server's certificate. Casting without https can be allowed under System.")
        }
    }
}

@Composable
private fun PosterQuestion(show: Show, info: StreamInfo, picture: android.graphics.Bitmap?, onClose: () -> Unit) {
    val shell = shell
    BottomSheet(picture, { "Use this picture as the poster?" }, onClose) { shown ->
        Column(Modifier.padding(horizontal = Sizes.pad), Arrangement.spacedBy(12.dp)) {
            Image(shown.asImageBitmap(), null, Modifier.fillMaxWidth().heightIn(max = 260.dp))
            Muted(if (info.libraryId == null) "The NZB is saved to the library along with it." else if (info.libraryPoster) "It replaces the poster this release has." else "The NZB library shows it beside this release.")
            Button("Use as poster", Modifier.fillMaxWidth(), Icons.Image, primary = true, enabled = !shell.busy) {
                shell.nzbs("The poster is set.") {
                    val id = info.libraryId ?: make<NzbEntry>("POST", "stream/${info.id}/save").id
                    send<NzbImageUpload, NzbEntry>("PUT", "nzb-library/$id/poster", NzbImageUpload(hex(small(shown, 720))))
                    show.info = show.info?.copy(libraryId = id, libraryPoster = true)
                    onClose()
                }
            }
        }
    }
}

// ---- how it goes ----

fun videoName(codec: String): String = codec.lowercase().let { c ->
    when {
        c.startsWith("avc") -> when (c.drop(5).take(2)) { "6e" -> "10-bit H.264"; "7a" -> "H.264 4:2:2"; "f4" -> "H.264 4:4:4"; else -> "H.264" }
        c.startsWith("hvc") || c.startsWith("hev") -> "HEVC (H.265)"
        c.startsWith("av01") -> "AV1"
        c.startsWith("vp09") -> "VP9"
        else -> codec
    }
}

fun audioName(codec: String): String = codec.lowercase().let { c ->
    when {
        c.startsWith("mp4a.40") -> "AAC"
        c.startsWith("mp4a.6") -> "MP3"
        c == "opus" -> "Opus"
        c == "flac" -> "FLAC"
        c == "ac-3" -> "Dolby Digital"
        c == "ec-3" -> "Dolby Digital Plus"
        c == "dtsl" -> "DTS-HD Master Audio"
        c.startsWith("dts") -> "DTS"
        else -> codec
    }
}

private fun soundName(t: StreamAudio) = parts(t.name.ifEmpty { language(short(t.language).ifEmpty { "und" }).upper() }, if (t.convertedFrom != null) "converted on the server" else audioName(t.codec), when (t.channels) { 1L -> "mono"; 2L -> "stereo"; else -> "${t.channels} channels" })

private fun source(p: StreamProgress) = when (p.onDisk) { "all" -> "this server"; "part" -> "this server and Usenet"; "none" -> "Usenet"; else -> null }

private fun packing(f: StreamFile): String = listOfNotNull(
    when (f.packing) { "rar" -> "RAR archive, ${count(f.postedFiles, "volume")}"; "7z" -> "7z archive, ${count(f.postedFiles, "volume")}"; "zip" -> "ZIP archive, ${count(f.postedFiles, "volume")}"; "split" -> "split into ${number(f.postedFiles)} pieces"; else -> "plain file" },
    "compressed".takeIf { f.compressed }, "encrypted".takeIf { f.encrypted },
).joinToString(", ")

private val containers = mapOf("ebml" to "Matroska", "mp4" to "MP4", "ts" to "MPEG transport stream", "avi" to "AVI", "flv" to "Flash video")

private fun work(p: StreamProgress): String? = p.work?.let { w ->
    val n = if (w.total > 0) "${number(w.done)} of ${number(w.total)}" else number(w.done)
    when (w.what) { "files" -> "File $n"; "volumes" -> "Reading RAR volume $n"; "password" -> "Opening the archive"; "contents" -> "Looking inside the archive: $n"; "articles" -> "$n articles checked"; "speed" -> "Measuring the speed"; "index" -> "${size(p.bytesRead)} of the file read"; else -> null }
}

/** Why Usenet is silent, or null as long as one of the providers answers. */
private fun usenet(p: StreamProgress): String? {
    if (p.onDisk == "all" || p.providers.isEmpty()) return null
    val down = p.providers.filter { it.breaker != "closed" }
    val held = p.providers.filter { it.breaker == "closed" && it.holdMs != null }
    if (down.size + held.size < p.providers.size) return null
    val next = (if (held.isEmpty()) down.map { it.retryInMs ?: 0 } else held.map { it.holdMs ?: 0 }).min().takeIf { it > 0 }?.let { " The next try is in ${millis(it)}." }.orEmpty()
    return (if (held.isEmpty()) "Your Usenet providers are not answering." else "Usenet asked predatarr to try later, so it waits.") + next
}

private fun waitNote(info: StreamInfo): String? = if (info.progress.onDisk == "all") "Loading from this server…" else usenet(info.progress) ?: "Waiting for Usenet…"

/** From the tap to the first picture: what is done, what runs, and how long it took. */
@Composable
private fun Steps(info: StreamInfo, seen: Boolean) {
    val p = info.progress
    val failed = info.phase == "failed"
    val ready = info.phase == "ready"
    val current = if (failed) p.timeline.getOrNull(p.timeline.size - 2)?.phase else info.phase
    val names = listOf("fetching_nzb" to "Get the release file", "probing" to "Look at the files", "checking" to "Check that the articles are there", "opening" to "Read the video")
    val at = names.indexOfFirst { it.first == current }
    fun found(key: String): String? = when (key) {
        "fetching_nzb" -> p.nzb?.let { "${count(it.files, "file")}, ${count(it.articles, "article")}, ${size(it.encodedBytes)}" }
        "probing" -> p.file?.let { "${containers.of(it.container)}, ${packing(it)}" }
        "checking" -> p.checked?.let { "${number(it.sampled)} checked, ${if (it.missing == 0L) "none" else number(it.missing)} missing" + if (it.mbps > 0 && p.onDisk != "all") ", %.1f MB/s".format(it.mbps) else "" }
        else -> info.ready?.let { "${videoName(it.videoCodec)}, ${it.width}×${it.height}, ${duration(it.durationMs / 1000)}" }
    }
    fun took(key: String): Long? {
        val i = p.timeline.indexOfLast { it.phase == key }.takeIf { it >= 0 } ?: return null
        return (p.timeline.getOrNull(i + 1)?.atMs ?: p.elapsedMs) - p.timeline[i].atMs
    }
    var open by rememberSaveable(ready) { mutableStateOf(!ready) }
    Card(spacing = 2.dp, title = "How the stream starts", action = if (ready) (if (open) "Hide" else "Show") else null, onAction = { open = !open }) {
        if (!open) return@Card Muted("Everything is ready${p.timeline.lastOrNull()?.let { ", after ${millis(it.atMs)}" }.orEmpty()}.")
        names.forEachIndexed { i, (key, name) ->
            val done = ready || i < at
            val now = !ready && i == at
            StepRow(name, if (now) work(p) ?: found(key) else if (done) found(key) else null, if (now) took(key)?.let(::millis) else if (done) took(key)?.let(::millis) else null, done, now, now && failed)
        }
        StepRow("Build the first part", if (p.segmentsBuilt > 0) "Built in ${millis(p.lastBuildMs)}" else if (p.segmentsBuilding > 0) "Building from ${source(p) ?: "Usenet"}" else null, null, p.segmentsBuilt > 0 || seen, ready && p.segmentsBuilt == 0L && !seen, false)
        StepRow("Show the first picture", null, null, seen, ready && !seen && p.segmentsBuilt > 0, false)
        if (!failed && !seen && p.quietMs >= 10_000 && (!ready || p.segmentsBuilding > 0)) Notice("Nothing has moved for ${duration(p.quietMs / 1000)}. " + if (info.phase == "fetching_nzb") "Waiting for the indexer to answer." else usenet(p) ?: if (p.providers.isNotEmpty() && p.providers.all { it.inUse >= it.maxConnections }) "All connections to your Usenet providers are in use." else "Waiting for an answer from Usenet.")
    }
}

@Composable
private fun StepRow(name: String, found: String?, time: String?, done: Boolean, now: Boolean, failed: Boolean) = Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    Pic(if (failed) Icons.Close else if (done) Icons.Check else if (now) Icons.Clock else Icons.Next, if (failed) look.danger else if (done) look.accentText else look.muted, 20.dp)
    Column(Modifier.weight(1f)) {
        Text(name, color = if (done || now) look.text else look.muted)
        if (found != null) Muted(found)
    }
    if (time != null) Muted(time)
}

@Composable
private fun Details(info: StreamInfo) {
    val p = info.progress
    val r = info.ready
    if (p.nzb == null && p.file == null && p.providers.isEmpty()) return
    var open by rememberSaveable { mutableStateOf(false) }
    Card(spacing = 2.dp, title = "About this stream", action = if (open) "Hide" else "Show", onAction = { open = !open }) {
        FactIf("File", info.fileName)
        FactIf("Streamed from", source(p)?.upper())
        if (!open) return@Card
        p.file?.let { Fact("Format", containers.of(it.container)); Fact("Posted as", packing(it)); Fact("Size", size(it.size)) }
        p.nzb?.let { Fact("NZB", "${count(it.files, "file")}, ${count(it.articles, "article")}") }
        if (r != null) {
            Fact("Video", "${videoName(r.videoCodec)} (${r.videoCodec}), ${r.width}×${r.height}${r.frameRate?.let { ", %.2f fps".format(it) }.orEmpty()}, ${r.videoRange}")
            Fact("Sent", if (r.videoConverted) "Converted to H.264 on the server" else "As it is, not converted")
            Fact("Length", duration(r.durationMs / 1000))
            Fact("Bitrate", "%.1f Mbit/s on average".format(r.health.bitrateMbps * 8))
            for (a in r.audio.filter { it.convertedFrom == null }) Fact("Sound", soundName(a) + if (a.sampleRate > 0) " · %.1f kHz".format(a.sampleRate / 1000.0) else "")
            for (t in r.subtitles + r.imageSubtitles) Fact("Subtitles", parts(t.name, t.language.uppercase(), "forced".takeIf { t.forced }))
            Fact("Parts", "${number(r.segments)} in the video, ${number(p.segmentsBuilt)} built so far${if (p.segmentsFailed > 0) ", ${number(p.segmentsFailed)} failed" else ""}")
        }
        if (p.bytesRead > 0) Fact("Read so far", size(p.bytesRead))
        for (v in p.providers.takeIf { p.onDisk != "all" }.orEmpty()) Fact("Provider ${v.name}", parts("${v.inUse} of ${v.maxConnections} connections", when (v.breaker) { "open" -> "not answering"; "half_open" -> "trying again"; else -> null }, "asked to wait".takeIf { v.holdMs != null }, count(v.dialsFailed, "failed connection").takeIf { v.dialsFailed > 0 }))
    }
}

// ---- the files of a release ----

@Composable
private fun Files(show: Show, info: StreamInfo) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    val save = rememberSaver()
    val files = rememberLoaded<StreamFiles>("files ${info.id}") { get("stream/${info.id}/files") }
    var one by remember { mutableStateOf<StreamEntry?>(null) }
    var picture by remember { mutableStateOf<StreamEntry?>(null) }
    var book by remember { mutableStateOf<StreamEntry?>(null) }
    fun act(e: StreamEntry) { when (e.kind) { "video" -> shell.run { show.swap(shell.api.make("POST", "stream/${info.id}/files/${e.id}/play")) }; "image" -> picture = e; "epub" -> book = e; else -> one = e } }
    info.notice?.let { Box(Modifier.padding(horizontal = Sizes.pad, vertical = 6.dp)) { Notice(it.message) } }
    Await(files, Modifier.weight(1f)) { all ->
        val sorted = remember(all) { all.entries.sortedWith(compareBy<StreamEntry> { it.name.substringBeforeLast('/', "").lowercase() }.then { a, b -> natural(a.name, b.name) }) }
        if (sorted.isEmpty()) return@Await Empty(Icons.Folder, "Nothing to list", "The release holds no files.")
        val groups = sorted.groupBy { it.name.substringBeforeLast('/', "") }
        LazyColumn(contentPadding = PaddingValues(bottom = 24.dp)) {
            item { Muted("${count(sorted.size, "file")}. ${if (sorted.none { it.kind == "video" }) "This release has no video that can be played. " else ""}Videos play, and pictures and books open here.", Modifier.padding(horizontal = 18.dp, vertical = 8.dp)) }
            for ((folder, inside) in groups) {
                if (folder.isNotEmpty()) item("folder $folder") { Section(folder, Modifier.padding(horizontal = 18.dp, vertical = 8.dp)) }
                items(inside, { it.id }) { e ->
                    CardRow(e == inside.first(), e == inside.last(), onHold = { one = e }, onClick = { act(e) }) {
                        Sign(when (e.kind) { "video" -> Icons.Film; "image" -> Icons.Image; "epub" -> Icons.Book; else -> Icons.File }, if (e.kind == "other") Mood.QUIET else Mood.GOOD)
                        Lines(e.name.substringAfterLast('/'), parts((if (e.sizeExact) "" else "about ") + size(e.size), when (e.packing) { "rar" -> "in a RAR archive"; "7z" -> "in a 7z archive"; "zip" -> "in a ZIP archive"; "split" -> "split into ${e.parts} pieces"; else -> null }, "encrypted".takeIf { e.encrypted }, e.resumeSeconds.takeIf { it > 0 }?.let { "stopped at ${clock(it)}" }, "watched".takeIf { e.watched }))
                        IconButton(Icons.More, "More about ${e.name.substringAfterLast('/')}", tint = look.muted) { one = e }
                    }
                }
            }
            if (all.truncated) item { Muted("The release holds more files than are listed here.", Modifier.padding(18.dp)) }
        }
    }
    DeedSheet(
        one?.name?.substringAfterLast('/'), { one = null },
        one?.let { e ->
            listOfNotNull(
                if (e.kind != "other") Deed(if (e.kind == "video") Icons.Play else Icons.Outside, when (e.kind) { "video" -> "Play"; "image" -> "View"; else -> "Read" }) { act(e) } else null,
                if (e.kind == "video" && e.resumeKey.isNotEmpty()) Deed(Icons.Hidden, if (e.watched) "Mark as not watched" else "Mark as watched") { shell.run { shell.api.change("PUT", "positions/${e.resumeKey}", PositionIn(watched = !e.watched)); files.again() } } else null,
                Deed(Icons.Download, "Save on this phone") { save(e.name.substringAfterLast('/'), shell.api.url("stream/${info.id}/files/${e.id}/download")) },
            )
        }.orEmpty(),
    )
    Layer(picture, { picture = null }) { e, way ->
        Column(Modifier.fillMaxSize().background(androidx.compose.ui.graphics.Color.Black.copy(alpha = way.at)).windowInsetsPadding(WindowInsets.safeDrawing)) {
            val pictures = files.value?.entries.orEmpty().filter { it.kind == "image" }.sortedWith { a, b -> natural(a.name, b.name) }
            val pager = androidx.compose.foundation.pager.rememberPagerState(pictures.indexOf(e).coerceAtLeast(0)) { pictures.size }
            Row(Modifier.padding(Sizes.edge), verticalAlignment = Alignment.CenterVertically) {
                Text(pictures.getOrNull(pager.currentPage)?.name?.substringAfterLast('/').orEmpty(), Modifier.weight(1f), androidx.compose.ui.graphics.Color.White, Type.muted)
                IconButton(Icons.Close, "Close", tint = androidx.compose.ui.graphics.Color.White) { picture = null }
            }
            androidx.compose.foundation.pager.HorizontalPager(pager, Modifier.weight(1f)) { WholePicture(shell.api.url("stream/${info.id}/files/${pictures[it].id}/image")) }
        }
    }
    Layer(book, { book = null }) { e, _ -> Book(info.id, e) { book = null } }
}

/** A book: the server hands over plain paragraphs, and they are set here. */
@Composable
private fun Book(stream: String, entry: StreamEntry, onClose: () -> Unit) = Column(Modifier.fillMaxSize().background(look.bg).windowInsetsPadding(WindowInsets.safeDrawing)) {
    val shell = shell
    val path = "stream/$stream/files/${entry.id}/epub"
    var at by rememberSaveable { mutableIntStateOf(0) }
    var contents by remember { mutableStateOf(false) }
    val book = rememberLoaded<EpubInfo>("book $path") { get(path) }
    val chapters = book.value?.chapters.orEmpty()
    TopBar(book.value?.title?.ifEmpty { null } ?: entry.name.substringAfterLast('/'), onClose) { if (chapters.size > 1) IconButton(Icons.List, "Contents") { contents = true } }
    Await(book, Modifier.weight(1f)) {
        val chapter = rememberLoaded<EpubChapter>("chapter $path $at") { get("$path/chapters/${chapters.getOrNull(at)?.index ?: 0}") }
        val scroll = rememberScrollState()
        LaunchedEffect(at) { scroll.scrollTo(0) }
        Column(Modifier.verticalScroll(scroll).padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(12.dp)) {
            if (at == 0 && it.authors.isNotEmpty()) Muted(it.authors.joinToString(", "))
            Await(chapter) { c ->
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    for (b in c.blocks) Block(path, b)
                    if (c.cut) Notice("The chapter is longer than what is shown here.", Icons.Info)
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Button("Back", Modifier.weight(1f), Icons.Back, enabled = at > 0) { at-- }
                Button("Next chapter", Modifier.weight(1f), Icons.Next, primary = true, enabled = at < chapters.lastIndex) { at++ }
            }
        }
    }
    BottomSheet("Contents".takeIf { contents }, { it }, { contents = false }) { Column(Modifier.padding(horizontal = Sizes.pad)) { chapters.forEachIndexed { i, c -> Tap(c.title.ifEmpty { "Chapter ${i + 1}" }, i == at) { contents = false; at = i } } } }
}

@Composable
private fun Block(path: String, b: EpubBlock) {
    if (b.kind == "hr") return Box(Modifier.fillMaxWidth().height(1.dp).background(look.border))
    if (b.kind == "image") return b.resource?.let { n -> Box(Modifier.fillMaxWidth().height(320.dp)) { WholePicture(shell.api.url("$path/resources/$n")) } } ?: Unit
    val text = buildAnnotatedString {
        if (b.marker.isNotEmpty()) append("${b.marker} ")
        for (r in b.runs) {
            pushStyle(
                SpanStyle(
                    fontWeight = FontWeight.Bold.takeIf { r.bold }, fontStyle = FontStyle.Italic.takeIf { r.italic }, fontFamily = FontFamily.Monospace.takeIf { r.code },
                    baselineShift = if (r.sup) BaselineShift.Superscript else if (r.sub) BaselineShift.Subscript else null, fontSize = if (r.sup || r.sub) 11.sp else androidx.compose.ui.unit.TextUnit.Unspecified,
                ),
            )
            append(r.text)
            pop()
        }
    }
    val style = if (b.kind.length == 2 && b.kind[0] == 'h') (if (b.kind[1] <= '2') Type.title else Type.row) else if (b.kind == "pre") Type.muted.copy(fontFamily = FontFamily.Monospace) else Type.label.copy(lineHeight = 25.sp)
    BasicText(text, Modifier.padding(start = 16.dp * b.depth.toInt() + if (b.kind == "quote") 12.dp else 0.dp), style.copy(color = if (b.kind == "quote") look.muted else look.text))
}
