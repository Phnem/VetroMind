package ai.vetro.ui.design

import androidx.compose.foundation.layout.Spacer
import kotlin.math.floor
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.roundToInt

private val Slot = 56.dp
private val Inset = 8.dp

/**
 * The glass dock. Its highlight hangs on a spring behind the pages, stretches with its speed, and can be picked up:
 * the finger carries it along the symbols and lets it go on the one it wants.
 */
@Composable
internal fun <T> NextDock(
    items: List<Pair<T, ImageVector>>, selected: T, onSelect: (T) -> Unit, backdrop: VetroBackdropState, modifier: Modifier,
    actionIcon: ImageVector?, actionDescription: String, onActionClick: (() -> Unit)?,
    description: (T) -> String, onItemBounds: ((T, Rect) -> Unit)?, position: (() -> Float)?,
) {
    val tones = LocalDesignTones.current
    val haptic = LocalHapticFeedback.current
    val index = items.indexOfFirst { it.first == selected }
    val current by rememberUpdatedState(index)
    val pages by rememberUpdatedState(position)
    val choose by rememberUpdatedState(onSelect)
    /** Where a finger holds the highlight, in symbols; negative while it is free. */
    var held by remember { mutableFloatStateOf(-1f) }
    val pill = rememberFollower(MotionTokens.glide()) {
        if (held >= 0f) held else pages?.invoke() ?: current.coerceAtLeast(0).toFloat()
    }
    val lift by animateFloatAsState(if (held >= 0f) 1f else 0f, MotionTokens.touchUp(), label = "pillLift")
    val shown by animateFloatAsState(if (index >= 0) 1f else 0f, MotionTokens.springSurface(), label = "pillShown")
    val lit by remember { derivedStateOf { if (current < 0) -1 else pill.value.roundToInt() } }

    Row(modifier, spacedBy(8.dp), Alignment.CenterVertically) {
        Box(Modifier.graphicsLayer { scaleX = 1f + .02f * lift; scaleY = scaleX }
            .vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, tones.isDark)
            .pointerInput(items.size) {
                val slot = Slot.toPx()
                fun place(x: Float) = ((x - Inset.toPx()) / slot - .5f).coerceIn(0f, items.size - 1f)
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    if (current < 0 || abs(place(down.position.x) - pill.value) > .55f) return@awaitEachGesture
                    val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, _ -> change.consume() } ?: return@awaitEachGesture
                    held = place(start.position.x)
                    var over = held.roundToInt()
                    val finished = horizontalDrag(start.id) { change ->
                        held = place(change.position.x)
                        if (held.roundToInt() != over) { over = held.roundToInt(); haptic.performHapticFeedback(HapticFeedbackType.SegmentTick) }
                        change.consume()
                    }
                    held = -1f
                    if (finished && over != current) choose(items[over].first)
                }
            }
            .drawBehind {
                if (shown <= 0f) return@drawBehind
                val slot = Slot.toPx()
                val rush = (abs(pill.velocity) * .03f).coerceAtMost(.4f)
                val w = (slot * (1f + rush) + 8.dp.toPx() * lift) * (.6f + .4f * shown)
                val h = (size.height - 2 * Inset.toPx()) * (1f - rush * .3f) + 6.dp.toPx() * lift
                drawRoundRect(tones.active, Offset(Inset.toPx() + slot * (pill.value + .5f) - w / 2f, (size.height - h) / 2f),
                    Size(w, h), CornerRadius(h / 2f), alpha = shown.coerceIn(0f, 1f))
            }
            .padding(horizontal = Inset)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                items.forEachIndexed { i, (id, icon) ->
                    val tint by animateColorAsState(if (i == lit) tones.ink else tones.inkSoft, MotionTokens.tweenFast(), label = "dockInk")
                    val source = remember { MutableInteractionSource() }
                    Box(Modifier.size(Slot, 64.dp).ring(source, CircleShape)
                        .onGloballyPositioned { onItemBounds?.invoke(id, it.boundsInRoot()) }
                        .semantics { this.selected = i == index }
                        .clickable(source, TouchIndication, role = Role.Tab) {
                            if (i != current) haptic.performHapticFeedback(HapticFeedbackType.SegmentTick)
                            choose(id)
                        }
                        // The symbol under the highlight stands a little closer.
                        .graphicsLayer {
                            val near = (1f - abs(pill.value - i)).coerceIn(0f, 1f) * shown
                            scaleX = 1f + .10f * near; scaleY = scaleX
                        }, Alignment.Center) { Icon(icon, description(id), Modifier.size(24.dp), tint) }
                }
            }
        }
        if (actionIcon != null && onActionClick != null) {
            val source = remember { MutableInteractionSource() }
            Box(Modifier.size(64.dp).touch(source).vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, tones.isDark)
                .clip(CircleShape).ring(source, CircleShape).clickable(source, null, role = Role.Button, onClick = onActionClick), Alignment.Center) {
                Icon(actionIcon, actionDescription, Modifier.size(24.dp), tones.ink)
            }
        }
    }
}

/** One row of [NextRail]. An item without [active] is an action and never takes the highlight. */
internal class RailItem(val icon: ImageVector, val label: String, val active: Boolean = false, val click: () -> Unit)

/**
 * The same dock standing upright at the edge of a computer window. It opens to its labels under the pointer; the
 * highlight travels between the sections.
 */
@Composable
internal fun NextRail(groups: List<List<RailItem>>, backdrop: VetroBackdropState, modifier: Modifier, scroll: ScrollState = rememberScrollState()) {
    val tones = LocalDesignTones.current
    val hover = remember { MutableInteractionSource() }
    val open by hover.collectIsHoveredAsState()
    val spread = rememberFollower(MotionTokens.present()) { if (open) 1f else 0f }
    val items = groups.flatten()
    // Rows of 48dp, a gap of 16dp between groups.
    val tops = groups.foldIndexed(emptyList<Float>()) { at, all, group -> all + group.indices.map { (all.size + it) * 48f + at * 16f } }
    val current by rememberUpdatedState(items.indexOfFirst { it.active })
    val pill = rememberFollower(MotionTokens.glide()) { current.coerceAtLeast(0).toFloat() }
    Column(modifier.layout { measurable, limits ->
        val w = (64.dp.toPx() + (240 - 64).dp.toPx() * spread.value).roundToInt().coerceAtLeast(0)
        val body = measurable.measure(Constraints(w, w, 0, limits.maxHeight))
        layout(w, body.height) { body.place(0, 0) }
    }.hoverable(hover).vetroFrostedGlass(backdrop, RoundedCornerShape(32.dp), GlassSurfaceKind.Dock, tones.isDark)
        .clip(RoundedCornerShape(32.dp)).verticalScroll(scroll)
        .drawBehind {
            if (current < 0) return@drawBehind
            val rush = (abs(pill.velocity) * .03f).coerceAtMost(.4f)
            val h = 48.dp.toPx() * (1f + rush)
            val w = (size.width - 16.dp.toPx()) * (1f - rush * .12f)
            val left = floor(pill.value).toInt().coerceIn(0, tops.lastIndex)
            val right = (left + 1).coerceAtMost(tops.lastIndex)
            val top = tops[left] + (tops[right] - tops[left]) * (pill.value - left)
            drawRoundRect(tones.active, Offset((size.width - w) / 2f, (32f + top) * density - h / 2f),
                Size(w, h), CornerRadius(24.dp.toPx()))
        }
        .padding(8.dp)) {
        items.forEachIndexed { i, item ->
            if (i > 0 && tops[i] - tops[i - 1] > 48f) Spacer(Modifier.height(16.dp))
            val ink by animateColorAsState(if (item.active) tones.ink else tones.inkSoft, MotionTokens.tweenFast(), label = "railInk")
            Row(Modifier.fillMaxWidth().height(48.dp).semantics { selected = item.active }.pressable(CircleShape, onClick = item.click),
                verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(48.dp), Alignment.Center) { Icon(item.icon, item.label, Modifier.size(24.dp), ink) }
                Text(item.label, Modifier.width(176.dp).graphicsLayer {
                    // Each label comes a moment after the one above it.
                    val late = ((spread.value - .25f - i * .03f) / .5f).coerceIn(0f, 1f)
                    alpha = late; translationX = (1f - late) * -8.dp.toPx()
                }, color = ink, fontSize = TextRole.Body.size, fontWeight = if (item.active) FontWeight.SemiBold else FontWeight.Medium,
                    softWrap = false, maxLines = 1)
            }
        }
    }
}
