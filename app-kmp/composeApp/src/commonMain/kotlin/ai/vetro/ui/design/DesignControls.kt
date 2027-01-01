package ai.vetro.ui.design

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.ui.layout.Placeable
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.layout.Layout
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.semantics.selected
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.focusable
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.ProgressIndicatorDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.roundToInt
import androidx.compose.material3.CircularProgressIndicator as MaterialCircularProgress
import androidx.compose.material3.LinearProgressIndicator as MaterialLinearProgress

/** Heights whose half, the radius of a capsule, stays on the grid: 32, 48 and 64. */
internal fun Dp.controlHeight(): Dp = if (value < 36f) 32.dp else if (value < 58f) 48.dp else 64.dp

/** Symbols come in three sizes: next to captions, next to text, on their own. */
internal fun Dp.symbolSize(): Dp = if (value < 17.5f) 16.dp else if (value < 21.5f) 20.dp else 24.dp

/** How much a control stands out. There is one [Action] on a screen; everything else is quieter. */
internal enum class Weight { Action, Tonal, Quiet }

/** The whole control sinks under the finger, background included, and answers with a ring when it has the focus. */
@Composable
internal fun Modifier.pressable(
    shape: Shape, enabled: Boolean = true, role: Role? = Role.Button, fill: Color = Color.Transparent,
    onClick: () -> Unit,
): Modifier {
    val source = remember { MutableInteractionSource() }
    val hovered by source.collectIsHoveredAsState()
    val pressed by source.collectIsPressedAsState()
    val colors = LocalVetroColors.current
    val veil by animateColorAsState(when {
        !enabled -> Color.Transparent
        pressed -> colors.fillPressed
        hovered -> colors.fillHover
        else -> Color.Transparent
    }, MotionTokens.tweenFast(), label = "veil")
    return touch(source).clip(shape).background(fill).background(veil).ring(source, shape)
        .clickable(source, null, enabled, role = role, onClick = onClick)
}

@Composable
internal fun NextButton(
    text: String, onClick: () -> Unit, modifier: Modifier, icon: ImageVector?, enabled: Boolean, height: Dp, weight: Weight,
) {
    val tones = LocalDesignTones.current
    val tall = height.controlHeight() >= 48.dp
    val fill by animateColorAsState(when {
        !enabled -> tones.idle
        weight == Weight.Action -> tones.action
        weight == Weight.Tonal -> tones.active
        else -> tones.idle
    }, MotionTokens.tweenFast(), label = "buttonFill")
    val ink by animateColorAsState(when {
        !enabled -> tones.inkSoft
        weight == Weight.Action -> tones.onAction
        else -> tones.ink
    }, MotionTokens.tweenFast(), label = "buttonInk")
    Row(
        // A label that is too long for one line takes more of them, and the capsule grows with it.
        modifier.heightIn(min = height.controlHeight()).pressable(CircleShape, enabled, fill = fill, onClick = onClick)
            .padding(if (tall) 24.dp else 16.dp, if (tall) 8.dp else 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) Icon(icon, null, Modifier.size(if (tall) 20.dp else 16.dp), tint = ink)
        Text(text, color = ink, fontSize = if (tall) TextRole.Body.size else TextRole.Caption.size,
            fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center, maxLines = 3, overflow = TextOverflow.Ellipsis)
    }
}

/** Things beside each other. In the new design the last ones go to the next line when there is no room, instead of being squeezed. */
@Composable
internal fun SideBySide(across: Arrangement.Horizontal, modifier: Modifier = Modifier, align: Alignment.Vertical = Alignment.Top, content: @Composable () -> Unit) {
    if (isNext) FlowRow(modifier, across, Arrangement.spacedBy(8.dp), itemVerticalAlignment = Alignment.CenterVertically) { content() }
    else Row(modifier, across, align) { content() }
}

/**
 * Buttons side by side. In the new design they go below each other, as in an iOS alert, as soon as one label would be cut;
 * [mainLast] tells that the main button stands at the end of the row, and then it takes the top of the column.
 */
@Composable
internal fun ButtonRow(
    gap: Dp, modifier: Modifier = Modifier, equal: Boolean = true, mainLast: Boolean = false, buttons: @Composable (Modifier) -> Unit,
) {
    if (!isNext) return Row(modifier, Arrangement.spacedBy(gap)) { buttons(if (equal) Modifier.weight(1f) else Modifier) }
    Layout({ buttons(Modifier) }, modifier.fillMaxWidth()) { parts, limits ->
        val space = 8.dp.roundToPx()
        val room = limits.maxWidth
        val each = (room - space * (parts.size - 1)) / parts.size.coerceAtLeast(1)
        val abreast = parts.all { it.maxIntrinsicWidth(Constraints.Infinity) <= each }
        val placed = parts.map { it.measure(Constraints.fixedWidth(if (abreast) each else room)) }
        val order = if (!abreast && mainLast) placed.asReversed() else placed
        val height = if (abreast) placed.maxOfOrNull { it.height } ?: 0 else placed.sumOf { it.height } + space * (placed.size - 1).coerceAtLeast(0)
        layout(room, height) {
            var at = 0
            order.forEach { part ->
                part.placeRelative(if (abreast) at else 0, if (abreast) 0 else at)
                at += (if (abreast) each else part.height) + space
            }
        }
    }
}

/**
 * What can be done with a card: words at the start and round tools at the end. When all of it does not fit in one line,
 * the first button takes a line of its own and the others go below it, so that no word is ever torn in two.
 * With [stretch] the first button also fills what is left of a single line.
 */
@Composable
internal fun ActionRow(modifier: Modifier = Modifier, stretch: Boolean = false, tools: @Composable () -> Unit = {}, buttons: @Composable () -> Unit) {
    Layout(listOf(buttons, tools), modifier.fillMaxWidth()) { (words, marks), limits ->
        val gap = 8.dp.roundToPx()
        val room = limits.maxWidth
        val widths = words.map { it.maxIntrinsicWidth(Constraints.Infinity).coerceAtMost(room) }
        val tail = marks.map { it.measure(Constraints(maxWidth = room)) }
        val tailWidth = tail.sumOf { it.width + gap }
        val lines = mutableListOf<List<Placeable>>()
        val rest = room - widths.sum() - gap * (widths.size - 1).coerceAtLeast(0) - tailWidth
        if (rest >= 0) lines += words.mapIndexed { i, word -> word.measure(Constraints.fixedWidth(widths[i] + if (stretch && i == 0) rest else 0)) }
        else {
            lines += listOf(words.first().measure(Constraints.fixedWidth(room)))
            var line = mutableListOf<Placeable>()
            var used = 0
            words.drop(1).forEachIndexed { i, word ->
                val width = if (marks.isEmpty()) room else widths[i + 1]
                if (line.isNotEmpty() && used + gap + width > room) { lines += line; line = mutableListOf(); used = 0 }
                used += width + if (line.isEmpty()) 0 else gap
                line += word.measure(Constraints.fixedWidth(width))
            }
            if (line.isNotEmpty()) lines += line
        }
        // The tools end the last line, or take one more when it is full.
        val last = lines.last()
        val below = tail.isNotEmpty() && last.sumOf { it.width + gap } - gap + tailWidth > room
        if (below) lines += emptyList<Placeable>()
        val heights = lines.mapIndexed { i, line -> (line + if (i == lines.lastIndex) tail else emptyList()).maxOfOrNull { it.height } ?: 0 }
        layout(room, heights.sum() + gap * (lines.size - 1)) {
            var y = 0
            lines.forEachIndexed { i, line ->
                var x = 0
                line.forEach { it.placeRelative(x, y + (heights[i] - it.height) / 2); x += it.width + gap }
                if (i == lines.lastIndex) {
                    x = room - tailWidth + gap
                    tail.forEach { it.placeRelative(x, y + (heights[i] - it.height) / 2); x += it.width + gap }
                }
                y += heights[i] + gap
            }
        }
    }
}

/** A symbol that turns into another one: the old one shrinks away, the new one pops in its place. */
@Composable
internal fun SwappingIcon(icon: ImageVector, description: String?, tint: Color, size: Dp) {
    AnimatedContent(icon, transitionSpec = {
        (scaleIn(MotionTokens.symbolPop(), .4f) + fadeIn(MotionTokens.easeEnter())) togetherWith
            (scaleOut(MotionTokens.springExit(), .4f) + fadeOut(MotionTokens.easeExit()))
    }, label = "symbol") { current -> Icon(current, description, Modifier.size(size), tint = tint) }
}

// --- Segments ---

/** One highlight that glides under the labels and can be dragged along them. */
@Composable
internal fun NextSegments(
    count: Int, index: Int, onPick: (Int) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    label: (Int) -> String,
) {
    if (count <= 0) return
    val tones = LocalDesignTones.current
    val haptic = LocalHapticFeedback.current
    val pick by rememberUpdatedState(onPick)
    val current by rememberUpdatedState(index)
    /** Where the finger drags the highlight, in segments; negative while nobody does. */
    var held by remember { mutableFloatStateOf(-1f) }
    val thumb = rememberFollower(MotionTokens.glide()) { if (held >= 0f) held else current.coerceAtLeast(0).toFloat() }
    val lift by animateFloatAsState(if (held >= 0f) 1f else 0f, MotionTokens.touchUp(), label = "thumbLift")
    Row(
        modifier.fillMaxWidth().height(48.dp).clip(CircleShape).background(tones.idle)
            .pointerInput(count, enabled) {
                if (!enabled) return@pointerInput
                val inset = 8.dp.toPx()
                fun place(x: Float) = ((x - inset) / ((size.width - 2 * inset) / count) - .5f).coerceIn(0f, count - 1f)
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    // Only the highlight itself can be picked up; anywhere else a tap is a tap.
                    if (abs(place(down.position.x) - current) > .5f) return@awaitEachGesture
                    val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() } ?: return@awaitEachGesture
                    held = place(start.position.x)
                    var over = held.roundToInt()
                    val finished = horizontalDrag(start.id) { change ->
                        held = place(change.position.x)
                        if (held.roundToInt() != over) { over = held.roundToInt(); haptic.performHapticFeedback(HapticFeedbackType.SegmentTick) }
                        change.consume()
                    }
                    held = -1f
                    if (finished && over != current) pick(over)
                }
            }
            .drawBehind {
                if (index < 0) return@drawBehind
                val inset = 8.dp.toPx()
                val slot = (size.width - 2 * inset) / count
                val rush = (abs(thumb.velocity) * .035f).coerceAtMost(.35f)
                val w = slot * (1f + rush) + 4.dp.toPx() * lift
                val h = (size.height - 2 * inset) * (1f - rush * .35f) + 4.dp.toPx() * lift
                drawRoundRect(tones.active, Offset(inset + slot * (thumb.value + .5f) - w / 2f, (size.height - h) / 2f),
                    Size(w, h), CornerRadius(h / 2f))
            }
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        repeat(count) { i ->
            val lit = i == index
            val ink by animateColorAsState(if (!enabled) tones.inkSoft.copy(alpha = .6f) else if (lit) tones.ink else tones.inkSoft,
                MotionTokens.tweenFast(), label = "segmentInk")
            val source = remember { MutableInteractionSource() }
            Box(Modifier.weight(1f).height(48.dp).touch(source).ring(source, CircleShape)
                .clickable(source, null, enabled, role = Role.Tab) {
                    if (i != current) haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
                    pick(i)
                }.semantics { this.selected = lit }, Alignment.Center) {
                Text(label(i), color = ink, fontSize = TextRole.Caption.size, fontWeight = if (lit) FontWeight.SemiBold else FontWeight.Medium,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** A filter: filled with the tone of a selection while it is on. */
@Composable
internal fun NextChip(selected: Boolean, onClick: () -> Unit, label: @Composable () -> Unit) {
    val tones = LocalDesignTones.current
    val fill by animateColorAsState(if (selected) tones.active else tones.idle, MotionTokens.springSurface(), label = "chipFill")
    Box(Modifier.height(32.dp).pressable(CircleShape, role = Role.Tab, fill = fill, onClick = onClick)
        .semantics { this.selected = selected }.padding(horizontal = 16.dp), Alignment.Center) {
        CompositionLocalProvider(LocalContentColor provides if (selected) tones.ink else tones.inkSoft) { label() }
    }
}

/** A short status. The accent lives here and nowhere else. */
@Composable
internal fun NextBadge(label: String, color: Color, fill: Color, modifier: Modifier, dot: Boolean) {
    Row(modifier.height(24.dp).clip(CircleShape).background(fill).padding(horizontal = 8.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        if (dot) Box(Modifier.size(8.dp).background(LocalDesignTones.current.signal, CircleShape))
        Text(label, color = color, fontSize = TextRole.Caption.size, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

// --- Switch ---

/** The thumb slides on a spring, stretches while it is held and while it flies. [source] is the row that is being tapped. */
@Composable
internal fun NextSwitch(checked: Boolean, modifier: Modifier = Modifier, enabled: Boolean = true, source: MutableInteractionSource? = null) {
    val tones = LocalDesignTones.current
    val own = remember { MutableInteractionSource() }
    val held by (source ?: own).collectIsPressedAsState()
    val at = rememberFollower(MotionTokens.glide()) { if (checked) 1f else 0f }
    val grip by animateFloatAsState(if (held && enabled) 1f else 0f, MotionTokens.touchUp(), label = "switchGrip")
    Canvas(modifier.ring(source ?: own, CircleShape).size(56.dp, 32.dp)) {
        val on = at.value.coerceIn(0f, 1f)
        val radius = size.height / 2f
        val fade = if (enabled) 1f else .5f
        drawRoundRect(lerp(tones.main[50].copy(alpha = .45f), tones.main[80], on), cornerRadius = CornerRadius(radius), alpha = fade)
        val inset = 4.dp.toPx()
        val body = size.height - 2 * inset
        val long = body + 6.dp.toPx() * grip + (abs(at.velocity) * 1.1f).dp.toPx().coerceAtMost(10.dp.toPx())
        val left = inset + (size.width - 2 * inset - long) * at.value
        val thumb = if (tones.isDark) tones.ink else tones.ground
        drawRoundRect(Color.Black, Offset(left, inset + 1.dp.toPx()), Size(long, body), CornerRadius(body / 2f), alpha = .16f * fade)
        drawRoundRect(thumb, Offset(left, inset), Size(long, body), CornerRadius(body / 2f), alpha = fade)
    }
}

// --- Slider ---

/** The track swells while it is held and gives a little when it is pulled past its end. */
@Composable
internal fun NextSlider(
    value: Float, onValueChange: (Float) -> Unit, range: ClosedFloatingPointRange<Float>, effort: String?, label: String,
) {
    val tones = LocalDesignTones.current
    val haptic = LocalHapticFeedback.current
    val detents = effort != null
    val span = (range.endInclusive - range.start).coerceAtLeast(.0001f)
    val update by rememberUpdatedState(onValueChange)
    val now by rememberUpdatedState(value)
    var held by remember { mutableStateOf(false) }
    /** How far the finger went past an end, px. */
    var pull by remember { mutableFloatStateOf(0f) }
    fun set(next: Float) {
        val goal = (if (detents) next.roundToInt().toFloat() else next).coerceIn(range)
        if (detents && goal != now) haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
        update(goal)
    }
    val step = if (detents) 1f else span / 100
    val at = rememberFollower(if (detents) MotionTokens.glide() else MotionTokens.touchDown()) { ((now - range.start) / span).coerceIn(0f, 1f) }
    val swell by animateFloatAsState(if (held) 1f else 0f, MotionTokens.touchUp(), label = "sliderSwell")
    val stretch by animateFloatAsState(pull, MotionTokens.stretch(), label = "sliderStretch")
    val source = remember { MutableInteractionSource() }
    val body = Modifier.fillMaxWidth().height(48.dp).ring(source, CircleShape)
        .semantics {
            contentDescription = label
            if (effort != null) stateDescription = effort
            progressBarRangeInfo = ProgressBarRangeInfo(now, range, if (detents) (span.roundToInt() - 1).coerceAtLeast(0) else 0)
            setProgress { set(it); true }
        }.onKeyEvent {
            if (it.type != KeyEventType.KeyDown) false else when (it.key) {
                Key.DirectionRight, Key.DirectionUp -> { set(now + step); true }
                Key.DirectionLeft, Key.DirectionDown -> { set(now - step); true }
                else -> false
            }
        }.focusable(interactionSource = source)
        .pointerInput(range, detents) {
            awaitEachGesture {
                val down = awaitFirstDown()
                val pad = 16.dp.toPx()
                fun select(x: Float) {
                    val share = (x - pad) / (size.width - 2 * pad).coerceAtLeast(1f)
                    pull = if (share < 0f) x - pad else if (share > 1f) x - (size.width - pad) else 0f
                    set(range.start + span * share.coerceIn(0f, 1f))
                }
                held = true
                val drag = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }
                if (drag != null) {
                    select(drag.position.x)
                    horizontalDrag(drag.id) { change -> select(change.position.x); change.consume() }
                } else if (currentEvent.changes.none { it.pressed || it.isConsumed }) select(down.position.x)
                held = false; pull = 0f
            }
        }
    Column {
        if (effort != null) Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            Text(label, color = tones.inkSoft, fontSize = TextRole.Caption.size)
            Text(effort, color = tones.ink, fontSize = TextRole.Caption.size, fontWeight = FontWeight.SemiBold)
        }
        SliderTrack(body, span, detents, { at.value }, { swell }, { stretch })
    }
}

@Composable
private fun SliderTrack(modifier: Modifier, span: Float, detents: Boolean, at: () -> Float, swelling: () -> Float, stretching: () -> Float) {
    val tones = LocalDesignTones.current
    Canvas(modifier) {
        val swell = swelling()
        val give = rubber(stretching(), size.width * .2f)
        val left = 4.dp.toPx() + give.coerceAtMost(0f) * .5f
        val right = size.width - 4.dp.toPx() + give.coerceAtLeast(0f) * .5f
        val thick = 8.dp.toPx() + 8.dp.toPx() * swell - abs(give) * .06f
        val middle = size.height / 2f
        val radius = CornerRadius(thick / 2f)
        val grip = 12.dp.toPx()
        val x = left + grip + at() * (right - left - 2 * grip) + give * .5f
        drawRoundRect(tones.idle, Offset(left, middle - thick / 2f), Size(right - left, thick), radius)
        drawRoundRect(tones.main[80], Offset(left, middle - thick / 2f), Size((x - left).coerceAtLeast(thick), thick), radius)
        if (detents) {
            val marks = span.roundToInt().coerceAtLeast(1)
            for (i in 0..marks) {
                val mark = left + grip + (right - left - 2 * grip) * i / marks
                drawCircle(if (mark < x) tones.ground else tones.inkSoft, 2.dp.toPx(), Offset(mark, middle))
            }
        }
        val thumb = grip * (1f + .16f * swell)
        drawCircle(Color.Black, thumb + 1.dp.toPx(), Offset(x, middle + 2.dp.toPx()), alpha = .14f)
        drawCircle(if (tones.isDark) tones.ink else tones.ground, thumb, Offset(x, middle))
        drawCircle(tones.hairline, thumb, Offset(x, middle), style = Stroke(1.dp.toPx()))
    }
}

// --- Progress ---

/** Material's bar; in the new design its fill moves on a spring. */
@Composable
internal fun LinearProgressIndicator(
    progress: () -> Float, modifier: Modifier = Modifier, color: Color = ProgressIndicatorDefaults.linearColor,
    trackColor: Color = ProgressIndicatorDefaults.linearTrackColor,
) {
    if (!isNext) return MaterialLinearProgress(progress, modifier, color, trackColor)
    val at = rememberFollower(MotionTokens.springObject()) { progress().let { if (it.isNaN()) 0f else it.coerceIn(0f, 1f) } }
    val idle = LocalDesignTones.current.idle
    Canvas(Modifier.height(8.dp).then(modifier).semantics { progressBarRangeInfo = ProgressBarRangeInfo(progress().coerceIn(0f, 1f), 0f..1f) }) {
        drawRoundRect(idle, cornerRadius = CornerRadius(size.height / 2f))
        val full = at.value.coerceAtLeast(0f)
        if (full > .001f) drawRoundRect(color, size = Size((size.width * full).coerceIn(size.height, size.width), size.height),
            cornerRadius = CornerRadius(size.height / 2f))
    }
}

/** Something is going on and nobody knows for how long. */
@Composable
internal fun LinearProgressIndicator(
    modifier: Modifier = Modifier, color: Color = ProgressIndicatorDefaults.linearColor,
    trackColor: Color = ProgressIndicatorDefaults.linearTrackColor,
) {
    if (!isNext) return MaterialLinearProgress(modifier, color, trackColor)
    val idle = LocalDesignTones.current.idle
    val pass by rememberInfiniteTransition(label = "shuttle").animateFloat(0f, 1f, MotionTokens.shuttle(), label = "pass")
    Canvas(Modifier.height(8.dp).then(modifier).semantics { progressBarRangeInfo = ProgressBarRangeInfo.Indeterminate }) {
        val round = CornerRadius(size.height / 2f)
        drawRoundRect(idle, cornerRadius = round)
        // Longest in the middle of the way, where it is fastest.
        val long = size.width * (.18f + .22f * (1f - abs(pass * 2f - 1f)))
        drawRoundRect(color, Offset((size.width - long) * pass, 0f), Size(long, size.height), round)
    }
}

private const val SPOKES = 8

@Composable
internal fun CircularProgressIndicator(
    modifier: Modifier = Modifier, color: Color = ProgressIndicatorDefaults.circularColor,
    strokeWidth: Dp = ProgressIndicatorDefaults.CircularStrokeWidth,
) {
    if (!isNext) return MaterialCircularProgress(modifier, color, strokeWidth)
    val turn by rememberInfiniteTransition(label = "spokes").animateFloat(0f, SPOKES.toFloat(), MotionTokens.spokes(SPOKES), label = "turn")
    val tones = LocalDesignTones.current
    Canvas(modifier.size(32.dp).semantics { progressBarRangeInfo = ProgressBarRangeInfo.Indeterminate }) {
        spokes(turn.toInt(), if (color == Color.White) color else tones.ink)
    }
}

private fun DrawScope.spokes(first: Int, color: Color) {
    val radius = size.minDimension / 2f
    val width = radius * .24f
    repeat(SPOKES) { i ->
        val age = (first - i).mod(SPOKES)
        rotate(360f * i / SPOKES) {
            drawLine(color, Offset(center.x, center.y - radius * .48f), Offset(center.x, center.y - radius + width / 2f), width,
                StrokeCap.Round, alpha = (1f - age * .115f).coerceAtLeast(.18f))
        }
    }
}

@Composable
internal fun CircularProgressIndicator(
    progress: () -> Float, modifier: Modifier = Modifier, color: Color = ProgressIndicatorDefaults.circularColor,
    strokeWidth: Dp = ProgressIndicatorDefaults.CircularStrokeWidth,
    trackColor: Color = ProgressIndicatorDefaults.circularDeterminateTrackColor,
) {
    if (!isNext) return MaterialCircularProgress(progress, modifier, color, strokeWidth, trackColor)
    val at = rememberFollower(MotionTokens.springObject()) { progress().coerceIn(0f, 1f) }
    val idle = LocalDesignTones.current.idle
    Canvas(modifier.size(40.dp).semantics { progressBarRangeInfo = ProgressBarRangeInfo(progress().coerceIn(0f, 1f), 0f..1f) }) {
        val stroke = Stroke(strokeWidth.toPx(), cap = StrokeCap.Round)
        val inset = stroke.width / 2f
        val box = Size(size.width - stroke.width, size.height - stroke.width)
        drawArc(idle, 0f, 360f, false, Offset(inset, inset), box, style = stroke)
        drawArc(color, -90f, 360f * at.value, false, Offset(inset, inset), box, style = stroke)
    }
}
