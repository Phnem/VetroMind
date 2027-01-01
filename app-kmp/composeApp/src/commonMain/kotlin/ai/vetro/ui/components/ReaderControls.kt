package ai.vetro.ui.components

import ai.vetro.ui.design.NextChip
import ai.vetro.ui.design.NextSlider
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.input.key.*
import androidx.compose.ui.input.pointer.*
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.*
import kotlin.math.roundToInt

@Composable
internal fun SelectionPill(selected: Boolean, onClick: () -> Unit, label: @Composable () -> Unit) {
    if (isNext) return NextChip(selected, onClick, label)
    val c = LocalVetroColors.current
    val fill by androidx.compose.animation.animateColorAsState(if (selected) c.actionFill else c.card, MotionTokens.springSurface())
    val ink by androidx.compose.animation.animateColorAsState(if (selected) c.onActionFill else c.textSecondary, MotionTokens.springSurface())
    Box(Modifier.heightIn(min = 38.dp).background(fill, CircleShape).semantics { this.selected = selected }
        .vetroClickable(shape = CircleShape, onClick = onClick).padding(horizontal = 15.dp, vertical = 6.dp),
        contentAlignment = Alignment.Center) {
        CompositionLocalProvider(LocalContentColor provides ink) { label() }
    }
}

// ReaderChrome track and Fixik's four-position detent share the same input and accessibility path.
@Composable
internal fun ReaderSlider(
    value: Float, onValueChange: (Float) -> Unit, valueRange: ClosedFloatingPointRange<Float>,
    effort: String? = null, label: String = "Значение",
) {
    if (isNext) return NextSlider(value, onValueChange, valueRange, effort, label)
    val c = LocalVetroColors.current
    val detents = effort != null
    val span = valueRange.endInclusive - valueRange.start
    val fraction = ((value - valueRange.start) / span).coerceIn(0f, 1f)
    val shown by animateFloatAsState(fraction, MotionTokens.springObject(), label = "readerSlider")
    val update by rememberUpdatedState(onValueChange)
    fun set(next: Float) = update((if (detents) next.roundToInt().toFloat() else next).coerceIn(valueRange))
    val step = if (detents) 1f else span / 100
    Box(Modifier.fillMaxWidth().height(48.dp)
        .semantics {
            contentDescription = label
            if (effort != null) stateDescription = effort
            progressBarRangeInfo = ProgressBarRangeInfo(value, valueRange, if (detents) 2 else 0)
            setProgress { set(it); true }
        }.onKeyEvent {
            if (it.type != KeyEventType.KeyDown) false else when(it.key) {
                Key.DirectionRight, Key.DirectionUp -> { set(value + step); true }
                Key.DirectionLeft, Key.DirectionDown -> { set(value - step); true }
                else -> false
            }
        }.focusable()
        .pointerInput(valueRange, detents) {
            awaitEachGesture {
                val down = awaitFirstDown()
                val pad = if (detents) size.width * .31f else 14.dp.toPx()
                fun select(x: Float) = set(valueRange.start + span * ((x - pad) / (size.width - 2 * pad).coerceAtLeast(1f)).coerceIn(0f, 1f))
                val drag = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() }
                if (drag != null) {
                    select(drag.position.x)
                    horizontalDrag(drag.id) { change -> select(change.position.x); change.consume() }
                } else if (currentEvent.changes.none { it.pressed || it.isConsumed }) select(down.position.x)
            }
        }, contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxWidth().height(if (detents) 48.dp else 28.dp)) {
            val r = size.height / 2
            val pad = if (detents) size.width * .31f else r
            val x = pad + shown * (size.width - pad * 2)
            val capsule = Path().apply { addRoundRect(RoundRect(Rect(Offset.Zero, size), CornerRadius(r))) }
            clipPath(capsule) {
                drawRect(c.textPrimary.copy(alpha = .07f))
                drawRect(if (detents) c.fillSelected else c.actionFill, size = Size(x, size.height))
                if (detents) {
                    repeat(4) { drawCircle(c.textMuted, 2.dp.toPx(), Offset(pad + it * (size.width - pad * 2) / 3, r)) }
                    drawLine(c.textPrimary, Offset(x, r - 10.dp.toPx()), Offset(x, r + 10.dp.toPx()), 2.dp.toPx(), StrokeCap.Round)
                } else for (i in 1..11) {
                    val t = size.width * i / 12
                    drawLine(if (t < x) c.onActionFill.copy(.45f) else c.textPrimary.copy(.22f),
                        Offset(t, r * .54f), Offset(t, r * 1.46f), 2.dp.toPx(), StrokeCap.Round)
                }
            }
            if (!detents) {
                drawCircle(Color.Black.copy(.16f), r + 2.dp.toPx(), Offset(x, r + 1.dp.toPx()))
                drawCircle(c.surfaceRaised, r + 1.dp.toPx(), Offset(x, r))
                drawCircle(c.actionFill, r - 1.5.dp.toPx(), Offset(x, r))
            }
        }
        if (effort != null) Row(Modifier.fillMaxSize().border(1.dp, c.rim, CircleShape).padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text(label, fontSize = 13.sp, color = c.textPrimary)
            Text(effort, fontSize = 13.sp, color = c.textPrimary)
        }
    }
}
