package at.linuxio.predatarr.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Darkens the ground while a finger is on it. It only draws: nothing is composed or measured anew for a touch. */
private data class Darken(private val color: Color, /** Moves by itself when it is tapped: only the keyboard has to see where it is. */ private val quiet: Boolean) : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = Node(interactionSource, color, quiet)

    private class Node(private val source: InteractionSource, private val color: Color, private val quiet: Boolean) : Modifier.Node(), DrawModifierNode {
        private val strength = Animatable(0f)

        override fun onAttach() {
            coroutineScope.launch {
                var fingers = 0
                var focused = false
                source.interactions.collect {
                    when (it) {
                        is PressInteraction.Press -> fingers++
                        is PressInteraction.Release, is PressInteraction.Cancel -> fingers--
                        is FocusInteraction.Focus -> focused = true
                        is FocusInteraction.Unfocus -> focused = false
                    }
                    val on = fingers > 0 && !quiet || focused
                    // the next one takes over wherever this one is
                    launch { strength.animateTo(if (on) 1f else 0f, Motion.even(Motion.TOUCH)) }
                }
            }
        }

        override fun ContentDrawScope.draw() {
            if (strength.value > 0f) drawRect(color, alpha = strength.value)
            drawContent()
        }
    }
}

/** Something to tap: its ground gets darker under the finger, as everywhere in the app. */
@Composable
fun Modifier.tap(
    shape: Shape = Shapes.radius,
    ground: Color? = null,
    down: Color? = null,
    enabled: Boolean = true,
    label: String? = null,
    role: Role? = Role.Button,
    onHold: (() -> Unit)? = null,
    quiet: Boolean = false,
    onTap: () -> Unit,
): Modifier {
    val color = down ?: look.pressed
    return steady().clip(shape).then(if (ground != null) Modifier.background(ground) else Modifier)
        .combinedClickable(null, remember(color, quiet) { Darken(color, quiet) }, enabled = enabled, onClickLabel = label, role = role, onLongClick = onHold, onClick = onTap)
}

/** Whether a finger or the keyboard is on it, for what answers in its own way. */
@Composable
fun MutableInteractionSource.touched(): Boolean {
    val pressed by collectIsPressedAsState()
    val focused by collectIsFocusedAsState()
    return pressed || focused
}

/** Whether what is drawn lies on a card: a field has another ground there. */
val LocalOnCard = staticCompositionLocalOf { false }

private val fieldGround: Color @Composable @ReadOnlyComposable get() = if (LocalOnCard.current) look.surface2 else look.surface

/** All the words in the app. */
@Composable
fun Text(
    text: String, modifier: Modifier = Modifier, color: Color = look.text, style: TextStyle = Type.label, textAlign: TextAlign? = null,
    maxLines: Int = Int.MAX_VALUE, overflow: TextOverflow = TextOverflow.Clip,
) = BasicText(text, modifier, style.merge(color = color, textAlign = textAlign ?: TextAlign.Unspecified), maxLines = maxLines, overflow = overflow)

@Composable
fun Label(text: String, modifier: Modifier = Modifier, color: Color = look.text) = Text(text, modifier, color, style = Type.label)

@Composable
fun Muted(text: String, modifier: Modifier = Modifier, color: Color = look.muted, align: TextAlign? = null) =
    Text(text, modifier, color, style = Type.muted, textAlign = align)

/** Muted words on the page itself, between its cards: they begin where the cards' titles do. */
@Composable
fun Note(text: String) = Muted(text, Modifier.padding(horizontal = 6.dp))

@Composable
fun Heading(text: String, modifier: Modifier = Modifier) = Text(text, modifier.semantics { heading() }, look.text, style = Type.heading)

@Composable
fun Pic(icon: ImageVector, tint: Color = look.text, size: Dp = 24.dp, modifier: Modifier = Modifier) =
    Image(rememberVectorPainter(icon), null, modifier.size(size), colorFilter = ColorFilter.tint(tint))

/** [ground] is seen always, e.g. below the arrow that leads back; without one there is only that of a finger. */
@Composable
fun IconButton(icon: ImageVector, label: String, modifier: Modifier = Modifier, tint: Color = look.text, enabled: Boolean = true, ground: Color? = null, onClick: () -> Unit) = Box(
    modifier.size(Sizes.control).alpha(if (enabled) 1f else 0.35f).tap(if (ground != null) Shapes.radius else Shapes.small, ground, enabled = enabled, onTap = onClick)
        .semantics { contentDescription = label },
    Alignment.Center,
) { Pic(icon, tint) }

/** How many there are: in the accent colour if they are [open], quiet if they are only counted. */
@Composable
fun Bubble(text: String, modifier: Modifier = Modifier, open: Boolean = false, style: TextStyle = Type.tag) {
    val high = with(LocalDensity.current) { (style.fontSize * 1.65f).toDp() }
    Box(modifier.height(high).widthIn(min = high).background(if (open) look.accent else look.surface2, CircleShape).padding(horizontal = high / 4), Alignment.Center) {
        Text(text, color = if (open) look.onAccent else look.muted, style = style.copy(fontWeight = FontWeight.Bold), maxLines = 1)
    }
}

@Composable
fun Button(
    text: String, modifier: Modifier = Modifier, icon: ImageVector? = null, primary: Boolean = false, danger: Boolean = false, enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val ink = if (primary) look.onAccent else if (danger) look.danger else look.accentText
    val ground = if (primary) look.accent else if (danger) look.dangerBg else look.accentSoft
    val seen by animateFloatAsState(if (enabled) 1f else 0.45f, Motion.even(Motion.STATE), label = "seen")
    Row(
        modifier.heightIn(min = Sizes.control).widthIn(min = 72.dp).alpha(seen)
            .tap(Shapes.radius, ground, if (primary) look.accent.darker() else null, enabled, onTap = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        if (icon != null) Pic(icon, ink)
        Text(text, Modifier.weight(1f, false), ink, Type.button.atMost(19.dp), TextAlign.Center, 2, TextOverflow.Ellipsis)
    }
}

/** A word in the accent colour that does something. Its words, not its ground, are in line with what is above and below them: at the left, or at the right if it [ends] a row. */
@Composable
fun TextButton(text: String, modifier: Modifier = Modifier, ends: Boolean = false, onClick: () -> Unit) = Box(
    modifier.offset(x = if (ends) 12.dp else (-12).dp).heightIn(min = 40.dp).tap(Shapes.small, onTap = onClick).padding(horizontal = 12.dp), Alignment.Center,
) { Text(text, color = look.accentText, style = Type.muted.strong()) }

enum class Typed { TEXT, NAME, CODE, NUMBER, ADDRESS, SECRET }

/** A filled field. Its name stays in it, at the top, whatever is typed. */
@Composable
fun Field(
    value: String, onChange: (String) -> Unit, label: String, modifier: Modifier = Modifier,
    placeholder: String = "", hint: String? = null, error: String? = null, typed: Typed = Typed.TEXT, lines: Int = 1,
    last: Boolean = false, now: Boolean = false, onDone: (() -> Unit)? = null, trailing: (@Composable () -> Unit)? = null,
) {
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val focus = LocalFocusManager.current
    val line = eased(if (error != null) look.danger else if (focused) look.accent else look.border)
    val single = lines == 1
    val here = remember { FocusRequester() }
    // the keyboard comes by itself, once
    var came by rememberSaveable { mutableStateOf(false) }
    if (now) LaunchedEffect(Unit) { if (!came) { came = true; here.requestFocus() } }
    Column(modifier, Arrangement.spacedBy(4.dp)) {
        BasicTextField(
            value, onChange,
            Modifier.fillMaxWidth().focusRequester(here).semantics { contentDescription = label },
            textStyle = Type.label.copy(color = look.text), singleLine = single, minLines = lines, interactionSource = source,
            cursorBrush = SolidColor(look.accent),
            visualTransformation = if (typed == Typed.SECRET) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(
                capitalization = when (typed) {
                    Typed.NAME -> KeyboardCapitalization.Words
                    else -> KeyboardCapitalization.None
                },
                autoCorrectEnabled = false,
                keyboardType = when (typed) {
                    Typed.NUMBER -> KeyboardType.Decimal
                    Typed.ADDRESS -> KeyboardType.Uri
                    Typed.SECRET -> KeyboardType.Password
                    else -> KeyboardType.Text
                },
                imeAction = if (!single) ImeAction.Default else if (last) ImeAction.Done else ImeAction.Next,
            ),
            keyboardActions = KeyboardActions(onDone = { focus.clearFocus(); onDone?.invoke() }),
            decorationBox = { inner ->
                Row(
                    Modifier.heightIn(min = fieldHeight()).background(fieldGround, Shapes.radius).border(if (focused) 2.dp else 1.dp, line, Shapes.radius)
                        .padding(start = 14.dp, end = if (trailing == null) 14.dp else 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f).padding(vertical = 8.dp), Arrangement.spacedBy(2.dp)) {
                        FieldName(label, if (error != null) look.danger else if (focused) look.accentText else look.muted)
                        Box {
                            if (value.isEmpty() && placeholder.isNotEmpty()) Text(placeholder, color = look.hint, style = Type.label, maxLines = if (single) 1 else 3, overflow = TextOverflow.Ellipsis)
                            inner()
                        }
                    }
                    trailing?.invoke()
                }
            },
        )
        if (error != null) Muted(error, Modifier.padding(horizontal = 14.dp), look.danger) else if (hint != null) Muted(hint, Modifier.padding(horizontal = 14.dp))
    }
}

/** Room for a name and one line, however large the letters are. */
@Composable
private fun fieldHeight() = with(LocalDensity.current) { 36.sp.toDp() } + 24.dp

@Composable
private fun FieldName(label: String, color: Color) = Text(label, Modifier.clearAndSetSemantics { }, color, style = Type.name, maxLines = 1, overflow = TextOverflow.Ellipsis)

@Composable
fun Chip(text: String, active: Boolean = false, icon: ImageVector? = null, more: Boolean = false, leading: (@Composable () -> Unit)? = null, onClick: () -> Unit) = Row(
    Modifier.heightIn(min = 38.dp).widthIn(max = 230.dp).tap(Shapes.small, eased(if (active) look.accentSoft else look.surface), role = Role.Checkbox, onTap = onClick)
        .border(1.dp, eased(if (active) look.accentSoft else look.border), Shapes.small)
        .semantics { toggleableState = if (active) ToggleableState.On else ToggleableState.Off }
        .padding(start = if (leading != null) 6.dp else 12.dp, end = 12.dp),
    Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
) {
    leading?.invoke()
    if (icon != null) Pic(icon, if (active) look.accentText else look.muted, 18.dp)
    Text(text, Modifier.weight(1f, false), if (active) look.accentText else look.text, style = Type.chip.atMost(18.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
    if (more) Pic(Icons.Down, look.muted, 18.dp)
}

/** Chips that go on in the next line. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Chips(modifier: Modifier = Modifier, content: @Composable () -> Unit) =
    FlowRow(modifier, Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) { content() }

/** Chips in one line that can be pushed aside. [inset] is 0 where the page or card has its margin already. */
@Composable
fun ChipLine(modifier: Modifier = Modifier, inset: Dp = Sizes.edge, content: @Composable RowScope.() -> Unit) =
    Row(modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = inset), Arrangement.spacedBy(8.dp), content = content)

@Composable
fun Toggle(text: String, checked: Boolean, modifier: Modifier = Modifier, hint: String? = null, onChange: (Boolean) -> Unit) = Row(
    modifier.fillMaxWidth().heightIn(min = Sizes.control)
        .tap(role = Role.Switch, quiet = true) { onChange(!checked) }
        .semantics(mergeDescendants = true) { toggleableState = if (checked) ToggleableState.On else ToggleableState.Off }
        .padding(vertical = 6.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f)) {
        Label(text)
        if (hint != null) Muted(hint)
    }
    val ground by animateColorAsState(if (checked) look.accent else look.surface2, Motion.even(Motion.STATE), label = "ground")
    val knob by animateColorAsState(if (checked) look.onAccent else look.borderControl, Motion.even(Motion.STATE), label = "knob")
    val x by animateDpAsState(if (checked) 24.dp else 7.dp, tween(Motion.STATE, easing = Motion.rest), label = "x")
    val size by animateDpAsState(if (checked) 20.dp else 14.dp, tween(Motion.STATE, easing = Motion.rest), label = "size")
    Box(
        Modifier.size(48.dp, 28.dp).background(ground, CircleShape).then(if (checked) Modifier else Modifier.border(2.dp, look.borderControl, CircleShape)),
        Alignment.CenterStart,
    ) { Box(Modifier.offset(x).size(size).background(knob, CircleShape)) }
}

/** The words of a part of [Segments] or [Tabs]. */
@Composable
private fun Part(text: String, chosen: Boolean) {
    val ink by animateColorAsState(if (chosen) look.accentText else look.muted, Motion.even(Motion.STATE), label = "ink")
    Text(text, color = ink, maxLines = 1, overflow = TextOverflow.Ellipsis, style = Type.tab.atMost(17.dp).copy(fontWeight = if (chosen) FontWeight.Bold else FontWeight.Normal))
}

private val partDown: Color @Composable @ReadOnlyComposable get() = look.pressed.copy(alpha = 0.4f)

/** A few choices side by side. What is chosen lies on a tile that slides there. */
@Composable
fun Segments(options: List<String>, current: Int, modifier: Modifier = Modifier, onSelect: (Int) -> Unit) = BoxWithConstraints(
    modifier.fillMaxWidth().height(Sizes.control).background(look.surface2, Shapes.radius),
) {
    val step = (maxWidth - 8.dp) / options.size.coerceAtLeast(1)
    val x by animateDpAsState(step * current.coerceAtLeast(0), tween(Motion.STATE, easing = Motion.rest), label = "x")
    if (current >= 0) Box(Modifier.offset(x + 4.dp).padding(vertical = 4.dp).width(step).fillMaxHeight().background(look.surface, Shapes.small))
    Row(Modifier.fillMaxHeight().padding(horizontal = 4.dp)) {
        options.forEachIndexed { i, text ->
            Box(
                Modifier.weight(1f).fillMaxHeight().tap(Shapes.small, down = partDown, role = Role.Tab, quiet = true) { onSelect(i) }.semantics { selected = i == current }.padding(horizontal = 4.dp),
                Alignment.Center,
            ) { Part(text, i == current) }
        }
    }
}

/** Segments that are as wide as their words, for more of them than fit side by side. The chosen one is always seen. */
@Composable
fun Tabs(options: List<String>, current: Int, onSelect: (Int) -> Unit) = Box(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = Sizes.edge)) {
    val places = remember(options) { mutableStateMapOf<Int, Pair<Float, Float>>() }
    Box(Modifier.height(Sizes.control).background(look.surface2, Shapes.radius).padding(horizontal = 4.dp)) {
        val place = places[current]
        if (place != null) {
            val x by animateFloatAsState(place.first, tween(Motion.STATE, easing = Motion.rest), label = "x")
            val wide by animateFloatAsState(place.second, tween(Motion.STATE, easing = Motion.rest), label = "wide")
            Box(Modifier.offset { IntOffset(x.toInt(), 0) }.padding(vertical = 4.dp).width(with(LocalDensity.current) { wide.toDp() }).fillMaxHeight().background(look.surface, Shapes.small))
        }
        Row {
            options.forEachIndexed { i, text ->
                val shown = remember { BringIntoViewRequester() }
                LaunchedEffect(current) { if (i == current) shown.bringIntoView() }
                Box(
                    Modifier.bringIntoViewRequester(shown).fillMaxHeight().tap(Shapes.small, down = partDown, role = Role.Tab, quiet = true) { onSelect(i) }
                        .onPlaced { places[i] = it.positionInParent().x to it.size.width.toFloat() }.semantics { selected = i == current }.padding(horizontal = 14.dp),
                    Alignment.Center,
                ) { Part(text, i == current) }
            }
        }
    }
}

/** What belongs together. What it is about, [title], stands above it, with an optional word at the right that leads to more. */
@Composable
fun Card(
    modifier: Modifier = Modifier, spacing: Dp = 12.dp, title: String? = null, action: String? = null, onAction: () -> Unit = {}, onClick: (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) = Column(modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
    if (title != null) CardTitle(title, action = action, onAction = onAction)
    Column(
        Modifier.fillMaxWidth().then(if (onClick != null) Modifier.tap(Shapes.round, look.surface, onTap = onClick) else Modifier.clip(Shapes.round).background(look.surface)).padding(Sizes.pad),
        Arrangement.spacedBy(spacing),
    ) { CompositionLocalProvider(LocalOnCard provides true) { content() } }
}

/** What the card below is about. */
@Composable
fun CardTitle(title: String, modifier: Modifier = Modifier, color: Color = look.accentText, action: String? = null, onAction: () -> Unit = {}) = Row(
    modifier.fillMaxWidth().padding(horizontal = if (LocalOnCard.current) 0.dp else 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
) {
    Text(title, Modifier.weight(1f).semantics { heading() }, color, style = Type.card)
    // it is easy to hit all the same: a finger has 48 around the middle of everything
    if (action != null) Text(action, Modifier.tap(Shapes.small, onTap = onAction).padding(horizontal = 6.dp), look.accentText, style = Type.muted.strong())
}

/** Reaches out into the card's margin on both sides, for a row whose ground shows that it is chosen: the ground is wider than the card's words, its own words are in line with them. */
fun Modifier.reach(by: Dp): Modifier = layout { content, room ->
    val out = by.roundToPx()
    val placed = content.measure(room.offset(horizontal = 2 * out))
    layout((placed.width - 2 * out).coerceAtLeast(0), placed.height) { placed.place(-out, 0) }
}

/** A line between the rows of a card, from where their words begin: [from] is how far that is from the row's own margin. */
@Composable
fun Modifier.divided(on: Boolean, from: () -> Float): Modifier {
    if (!on) return this
    val color = look.border
    return drawWithContent {
        drawContent()
        val y = size.height - 0.5.dp.toPx()
        drawLine(color, Offset(Sizes.pad.toPx() + from(), y), Offset(size.width - 16.dp.toPx(), y), 1.dp.toPx())
    }
}

/** A line that leads somewhere, with a picture and a word about what is there. */
@Composable
fun NavRow(
    text: String, hint: String? = null, icon: ImageVector? = null, tint: Color = look.accent, hintColor: Color = look.muted, arrow: Boolean = true,
    leading: (@Composable () -> Unit)? = null, trailing: (@Composable () -> Unit)? = null, chosen: Boolean? = null, onClick: () -> Unit,
) = Row(
    Modifier.fillMaxWidth().heightIn(min = 60.dp).tap(onTap = onClick).then(if (chosen != null) Modifier.semantics { selected = chosen } else Modifier).padding(vertical = 8.dp),
    Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
) {
    if (leading != null) leading() else if (icon != null) IconTile(icon, tint = tint)
    Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
        Text(text, color = look.text, style = Type.row, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (!hint.isNullOrBlank()) Text(hint, color = hintColor, style = Type.small)
    }
    if (trailing != null) trailing() else if (arrow) Pic(Icons.Next, look.muted, 18.dp)
}

/** A name and what it is, to be read. */
@Composable
fun Fact(name: String, value: String, trailing: (@Composable () -> Unit)? = null, onClick: (() -> Unit)? = null) = Row(
    Modifier.fillMaxWidth().then(if (onClick != null) Modifier.tap(onTap = onClick) else Modifier).padding(vertical = 5.dp), verticalAlignment = Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f).semantics(mergeDescendants = true) { }) {
        Text(name, color = look.muted, style = Type.small.copy(fontWeight = FontWeight.SemiBold))
        Label(value)
    }
    trailing?.invoke()
}

/** Something that needs attention, and what can be done about it. */
@Composable
fun Banner(text: String, modifier: Modifier = Modifier, danger: Boolean = false, action: String, onAction: () -> Unit) = Column(
    modifier.fillMaxWidth().background(if (danger) look.dangerBg else look.warnBg, Shapes.round).padding(14.dp), Arrangement.spacedBy(12.dp),
) {
    Text(text, color = if (danger) look.danger else look.warn, style = Type.tab)
    Button(action, Modifier.fillMaxWidth(), onClick = onAction)
}

/** A notice inside a page, e.g. that an instance is paused. */
@Composable
fun Notice(text: String, icon: ImageVector = Icons.Alert, danger: Boolean = false, title: String? = null, onClick: (() -> Unit)? = null) = Row(
    Modifier.fillMaxWidth()
        .then(Shapes.round.let { if (onClick != null) Modifier.tap(it, if (danger) look.dangerBg else look.warnBg, onTap = onClick) else Modifier.clip(it).background(if (danger) look.dangerBg else look.warnBg) })
        .padding(14.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    val ink = if (danger) look.danger else look.warn
    Pic(icon, ink, 22.dp)
    Column(Modifier.weight(1f)) {
        if (title != null) Text(title, color = ink, style = Type.tab.strong())
        Text(text, color = ink, style = Type.tab)
    }
}

/** The title of a page that lies on another one. */
@Composable
fun TopBar(title: String, onBack: () -> Unit, actions: @Composable RowScope.() -> Unit = {}) = Column(Modifier.fillMaxWidth().background(look.bg)) {
    Row(Modifier.fillMaxWidth().height(64.dp).padding(horizontal = Sizes.edge), verticalAlignment = Alignment.CenterVertically) {
        IconButton(Icons.Back, "Back", ground = look.surface, onClick = onBack)
        Text(title, Modifier.weight(1f).padding(horizontal = 12.dp).semantics { heading() }, look.text, style = Type.title.atMost(26.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
        actions()
    }
    BusyLine()
}

/** Below each title: something is being done. It has its place always, and is seen only if it takes long enough to wonder. */
@Composable
fun BusyLine() {
    val on = shell.busy
    var seen by remember { mutableStateOf(false) }
    LaunchedEffect(on) { if (on) delay(150); seen = on }
    if (seen) Box(Modifier.fillMaxWidth().height(3.dp).clipToBounds().semantics { stateDescription = "Working" }) {
        val at by rememberInfiniteTransition("busy").animateFloat(0f, 1f, infiniteRepeatable(tween(1100, easing = LinearEasing)), "at")
        Box(Modifier.fillMaxWidth(0.3f).height(3.dp).graphicsLayer { translationX = size.width * (at * (1 / 0.3f + 1) - 1) }.background(look.accent))
    } else Spacer(Modifier.height(3.dp))
}

/** Something to do with an opened item. [text] stands below the icon; [name] says all of it to those who hear instead of see. */
class Tool(val icon: ImageVector, val text: String, val name: String = text, val onClick: () -> Unit)

/** What there is to do with the one item a page is about, near the thumb. Four of them at most. */
@Composable
fun ToolBar(tools: List<Tool>) = Row(
    Modifier.fillMaxWidth().padding(start = Sizes.edge, end = Sizes.edge, top = 4.dp, bottom = Sizes.edge).heightIn(min = 60.dp).background(look.surface, Shapes.round).padding(horizontal = 4.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    for (tool in tools) Column(
        Modifier.weight(1f).heightIn(min = 60.dp).tap(Shapes.radius, onTap = tool.onClick).semantics { contentDescription = tool.name }.padding(horizontal = 2.dp, vertical = 6.dp),
        Arrangement.spacedBy(2.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Pic(tool.icon, look.accentText)
        Text(tool.text, Modifier.clearAndSetSemantics { }, look.text, Type.tag.atMost(16.dp), TextAlign.Center, 1, TextOverflow.Ellipsis)
    }
}

/** Nothing there yet: what the page is for, and how to begin. */
@Composable
fun Empty(icon: ImageVector, title: String, text: String, action: String? = null, modifier: Modifier = Modifier, onAction: () -> Unit = {}) = BoxWithConstraints(modifier.fillMaxWidth(), Alignment.Center) {
    // on a phone on its side it may be too high for a page of its own; on one that scrolls anyway it takes what it needs
    val scroll = if (constraints.hasBoundedHeight) Modifier.verticalScroll(rememberScrollState()) else Modifier
    Column(scroll.fillMaxWidth().padding(32.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        IconTile(icon, 96.dp)
        Text(title, Modifier.padding(top = 4.dp).semantics { heading() }, look.text, style = Type.title.strong(), textAlign = TextAlign.Center)
        Muted(text, align = TextAlign.Center)
        if (action != null) Button(action, Modifier.padding(top = 4.dp), primary = true, onClick = onAction)
    }
}

@Composable
fun Tag(text: String, ground: Color = look.surface2, ink: Color = look.muted) = Box(
    Modifier.heightIn(min = 22.dp).widthIn(max = 140.dp).background(ground, CircleShape).padding(horizontal = 9.dp, vertical = 2.dp), Alignment.Center,
) { Text(text, color = ink, style = Type.tag, maxLines = 1, overflow = TextOverflow.Ellipsis) }

/** An icon on a square in a breath of its own colour. */
@Composable
fun IconTile(icon: ImageVector, size: Dp = 40.dp, tint: Color = look.accent) =
    Box(Modifier.size(size).background(look.tile(tint), Shapes.tile), Alignment.Center) { Pic(icon, tint, size * 0.55f) }

/** A title between parts of a list: the name of the card below it. */
@Composable
fun Section(text: String, modifier: Modifier = Modifier, color: Color = look.accentText) =
    CardTitle(text, modifier.padding(start = Sizes.edge, end = Sizes.edge, top = 16.dp, bottom = 8.dp), color)

/** How far something is, or only that it goes on. */
@Composable
fun Bar(share: Float?) = Box(Modifier.fillMaxWidth().height(4.dp).background(look.surface2, CircleShape).semantics { stateDescription = "Working" }) {
    val wide by animateFloatAsState((share ?: 0f).coerceIn(0.02f, 1f), Motion.even(Motion.STATE), label = "wide")
    Box(Modifier.fillMaxWidth(wide).height(4.dp).background(look.accent, CircleShape))
}
