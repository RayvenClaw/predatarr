package at.linuxio.predatarr.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import okhttp3.HttpUrl

// Parts that only this app has: posters, rows of titles, long lists.

/** A page of one column that lies on another one. */
@Composable
fun SubPage(title: String, actions: @Composable RowScope.() -> Unit = {}, foot: (@Composable () -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) = Column(Modifier.fillMaxSize()) {
    val shell = shell
    TopBar(title, { shell.back() }, actions)
    Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = Sizes.edge, vertical = 8.dp), Arrangement.spacedBy(12.dp), content = content)
    foot?.invoke()
}

/** Runs [act] when somebody taps the tab that is shown already. */
@Composable
fun OnAgain(act: suspend () -> Unit) {
    val nav = shell.nav
    val latest by rememberUpdatedState(act)
    var seen by remember { mutableIntStateOf(nav.again) }
    LaunchedEffect(nav.again) { if (nav.again != seen) { seen = nav.again; latest() } }
}

/** A poster, or the sign of what it is as long as there is none. [wide] says how wide it is, to load no more than that. */
@Composable
fun Poster(url: HttpUrl?, wide: Dp, modifier: Modifier = Modifier, icon: ImageVector = Icons.Film) {
    val shell = shell
    val width = with(LocalDensity.current) { wide.roundToPx() }
    var picture by remember(url) { mutableStateOf<ImageBitmap?>(url?.let { shell.app.pictures.known(it, width) }) }
    if (url != null && picture == null) LaunchedEffect(url) { picture = shell.app.pictures.load(shell.api, url, width) }
    Box(modifier.clip(RoundedCornerShape(10.dp)).background(look.surface2), Alignment.Center) {
        val shown = picture
        if (shown != null) Image(shown, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) else Pic(icon, look.muted, if (wide > 80.dp) 32.dp else 20.dp)
    }
}

/** The colours of a word about how something is. */
@Composable
fun MoodTag(text: String, mood: Mood) = when (mood) {
    Mood.GOOD -> Tag(text, look.accentSoft, look.accentText)
    Mood.BUSY -> Tag(text, look.accent, look.onAccent)
    Mood.QUIET -> Tag(text)
    Mood.WARN -> Tag(text, look.warnBg, look.warn)
    Mood.BAD -> Tag(text, look.dangerBg, look.danger)
}

/** Where the words of a [CardRow] begin, which its [Lines] tell: the line below the row begins there too. */
private class WordsAt {
    var row: LayoutCoordinates? = null
    var x by mutableFloatStateOf(0f)
}

private val LocalWordsAt = compositionLocalOf<WordsAt?> { null }

/** One of many rows that make a card together. */
@Composable
fun CardRow(first: Boolean, last: Boolean, modifier: Modifier = Modifier, chosen: Boolean? = null, onHold: (() -> Unit)? = null, onClick: (() -> Unit)? = null, content: @Composable RowScope.() -> Unit) {
    val words = remember { WordsAt() }
    Row(
        modifier.fillMaxWidth().padding(horizontal = Sizes.edge).heightIn(min = 64.dp)
            .then(if (onClick == null) Modifier.background(look.surface, Shapes.row(first, last)) else Modifier.tap(Shapes.row(first, last), if (chosen == true) look.accentSoft else look.surface, onHold = onHold, onTap = onClick))
            .then(if (chosen != null) Modifier.semantics { selected = chosen } else Modifier)
            .divided(!last) { words.x }.padding(horizontal = Sizes.pad, vertical = 10.dp).onPlaced { words.row = it },
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) { CompositionLocalProvider(LocalWordsAt provides words) { content() } }
}

/** The same where nothing stands beside it. */
@Composable
fun ColumnScope.Lines(name: String, vararg lines: String?) = Row(Modifier.fillMaxWidth()) { Lines(name, *lines) {} }

/** A name, and below it what there is to say about it. */
@Composable
fun RowScope.Lines(name: String, vararg lines: String?, content: @Composable () -> Unit = {}) = Column(LocalWordsAt.current.let { at -> Modifier.weight(1f).onPlaced { me -> at?.row?.let { at.x = it.localPositionOf(me).x } } }, Arrangement.spacedBy(2.dp)) {
    Text(name, color = look.text, style = Type.row, maxLines = 2, overflow = TextOverflow.Ellipsis)
    for (line in lines) if (!line.isNullOrBlank()) Text(line, color = look.muted, style = Type.small, maxLines = 2, overflow = TextOverflow.Ellipsis)
    content()
}

/** A bar to search with, always at hand. */
@Composable
fun SearchBar(value: String, placeholder: String, modifier: Modifier = Modifier, now: Boolean = false, onDone: () -> Unit = {}, onChange: (String) -> Unit) {
    val focus = LocalFocusManager.current
    val here = remember { FocusRequester() }
    var came by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    if (now) LaunchedEffect(Unit) { if (!came) { came = true; here.requestFocus() } }
    BasicTextField(
        value, onChange, modifier.fillMaxWidth().padding(horizontal = Sizes.edge).focusRequester(here).semantics { contentDescription = placeholder },
        textStyle = Type.label.copy(color = look.text), singleLine = true, cursorBrush = SolidColor(look.accent),
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search), keyboardActions = KeyboardActions { focus.clearFocus(); onDone() },
        decorationBox = { inner ->
            Row(Modifier.heightIn(min = 54.dp).background(look.surface, Shapes.round).padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Pic(Icons.Search, look.muted, 22.dp)
                Box(Modifier.weight(1f)) {
                    if (value.isEmpty()) Text(placeholder, color = look.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    inner()
                }
                if (value.isNotEmpty()) IconButton(Icons.Close, "Clear", tint = look.muted) { onChange("") }
            }
        },
    )
}

/** A long list whose next part is asked for before somebody is there. */
@Composable
fun <T : Any> LongList(
    listing: Listing<T>, key: (T) -> Any, empty: @Composable () -> Unit, modifier: Modifier = Modifier, state: LazyListState = rememberLazyListState(), between: Dp = 0.dp,
    head: LazyListScope.() -> Unit = {}, row: @Composable (item: T, first: Boolean, last: Boolean) -> Unit,
) {
    OnAgain { state.animateScrollToItem(0) }
    val paged = listing.paged
    Await(paged.items, paged.trouble, paged::again, modifier) { items ->
        if (items.isEmpty()) return@Await empty()
        LazyColumn(Modifier.fillMaxSize(), state, PaddingValues(top = 8.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(between)) {
            head()
            itemsIndexed(items, { _, item -> key(item) }) { at, item -> row(item, at == 0, at == items.lastIndex) }
            if (paged.next != null) item("more") { Box(Modifier.fillMaxWidth().height(56.dp), Alignment.Center) { Muted("Loading more…") } }
        }
        LaunchedEffect(state, paged) {
            snapshotFlow { ((state.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0) >= state.layoutInfo.totalItemsCount - 8) to paged.items?.size }.collect { (near) -> if (near) listing.grow() }
        }
    }
}

/** Words that fill the place of a value that is not there. */
@Composable
fun FactIf(name: String, value: String?) { if (!value.isNullOrBlank()) Fact(name, value) }

/** A small square with a sign, for rows without a poster. */
@Composable
fun Sign(icon: ImageVector, mood: Mood = Mood.GOOD) = IconTile(icon, 40.dp, when (mood) { Mood.BAD -> look.danger; Mood.WARN -> look.warn; Mood.QUIET -> look.muted; else -> look.accent })

val posterSize = Modifier.size(44.dp, 64.dp)

/** A list that is here already as a whole: only the rows that are seen are drawn. */
@Composable
fun <T> PlainList(rows: List<T>, head: @Composable () -> Unit = {}, row: @Composable (item: T, first: Boolean, last: Boolean) -> Unit) =
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = 8.dp, bottom = 24.dp)) {
        item { Box(Modifier.padding(bottom = 12.dp)) { head() } }
        items(rows.size) { at -> row(rows[at], at == 0, at == rows.lastIndex) }
    }
