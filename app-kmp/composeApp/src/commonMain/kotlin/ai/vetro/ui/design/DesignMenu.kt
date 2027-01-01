package ai.vetro.ui.design

import androidx.compose.foundation.layout.wrapContentSize
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import androidx.compose.foundation.shape.RoundedCornerShape as FoundationCornerShape

/** Counts the rows of one opened menu, so that each of them starts a moment after the one before. */
private class MenuOrder { var rows = 0 }

private val LocalMenuOrder = staticCompositionLocalOf<MenuOrder?> { null }

/** The room a popup keeps around the plate: shadow and overshoot are drawn there. */
private val MenuRoom = 32.dp

/** Under the button, or above it when there is no room below; [place] learns which corner the menu grows from. */
private class MenuPlace(val room: Int, val gap: Int, val edge: Int, val place: (TransformOrigin) -> Unit) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        val w = popupContentSize.width - 2 * room
        val h = popupContentSize.height - 2 * room
        // The side of the button that leaves the menu more space.
        val toRight = anchorBounds.left + w <= windowSize.width - edge
        val x = (if (toRight) anchorBounds.left else anchorBounds.right - w).coerceIn(edge, (windowSize.width - w - edge).coerceAtLeast(edge))
        val down = anchorBounds.bottom + gap + h <= windowSize.height - edge || anchorBounds.top - gap - h < edge
        val y = (if (down) anchorBounds.bottom + gap else anchorBounds.top - gap - h)
            .coerceIn(edge, (windowSize.height - h - edge).coerceAtLeast(edge))
        val middle = ((anchorBounds.center.x - x).toFloat() / w.coerceAtLeast(1)).coerceIn(0f, 1f)
        place(TransformOrigin(middle, if (down) 0f else 1f))
        return IntOffset(x - room, y - room)
    }
}

/** A part of a menu that unfolds later: its rows follow each other from the beginning again. */
@Composable
internal fun NextMenuPart(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalMenuOrder provides remember { MenuOrder() }, content)

/**
 * A menu that grows out of the button that opened it, overshoots a little and folds back into it. It is as wide as its
 * longest row, unless [modifier] gives the plate a width of its own.
 */
@Composable
internal fun NextMenu(open: Boolean, close: () -> Unit, modifier: Modifier, content: @Composable ColumnScope.() -> Unit) {
    val grown = remember { Animatable(0f) }
    var there by remember { mutableStateOf(false) }
    LaunchedEffect(open) {
        if (open) { there = true; grown.animateTo(1f, MotionTokens.bloom()) }
        else { grown.animateTo(0f, MotionTokens.springExit()); there = false }
    }
    if (!open && !there) return
    val tones = LocalDesignTones.current
    val density = LocalDensity.current
    var origin by remember { mutableStateOf(TransformOrigin(.5f, 0f)) }
    val position = remember(density) {
        with(density) { MenuPlace(MenuRoom.roundToPx(), 8.dp.roundToPx(), 8.dp.roundToPx()) { origin = it } }
    }
    val order = remember(open) { MenuOrder() }
    val shape = remember { FoundationCornerShape(24.dp) }
    val frost = remember(tones) { tones.frost(GlassSurfaceKind.Sidebar) }
    Popup(position, onDismissRequest = close, properties = PopupProperties(focusable = true, clippingEnabled = false)) {
        Detached {
            CompositionLocalProvider(LocalMenuOrder provides order) {
                Column(Modifier.padding(MenuRoom).graphicsLayer {
                    val at = grown.value
                    val scale = .4f + .6f * at
                    scaleX = scale; scaleY = scale
                    alpha = (at * 2.2f).coerceIn(0f, 1f)
                    transformOrigin = origin
                }.frostShadow(shape, frost.shadows).pane(shape, tones.panel).clip(shape)
                    .then(modifier).widthIn(min = 192.dp, max = 320.dp).width(IntrinsicSize.Max)
                    .verticalScroll(rememberScrollState()).padding(8.dp), content = content)
            }
        }
    }
}

@Composable
internal fun NextMenuItem(
    title: String, icon: ImageVector?, act: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, lit: Boolean = false,
    mark: (@Composable () -> Unit)? = null,
) {
    val tones = LocalDesignTones.current
    val order = LocalMenuOrder.current
    val row = remember { order?.let { it.rows++ } ?: 0 }
    val shown = remember { Animatable(if (order == null) 1f else 0f) }
    LaunchedEffect(Unit) {
        delay(MotionTokens.StaggerMillis * (1L + row.coerceAtMost(MotionTokens.StaggerMaxItems)))
        shown.animateTo(1f, MotionTokens.springSurface())
    }
    val ink = if (enabled) tones.ink else tones.inkSoft.copy(alpha = .6f)
    Row(modifier.graphicsLayer { alpha = shown.value.coerceIn(0f, 1f); translationY = (1f - shown.value) * -8.dp.toPx() }
        .fillMaxWidth().heightIn(min = 48.dp).pressable(FoundationCornerShape(16.dp), enabled,
            fill = if (lit) tones.active else androidx.compose.ui.graphics.Color.Transparent, onClick = act)
        .padding(horizontal = 16.dp), spacedBy(16.dp), Alignment.CenterVertically) {
        if (icon != null) Icon(icon, null, Modifier.size(24.dp).wrapContentSize().size(20.dp), if (enabled) tones.inkSoft else ink)
        Text(title, Modifier.weight(1f, fill = mark != null), ink, TextRole.Body.size, fontWeight = if (lit) FontWeight.SemiBold else null,
            maxLines = 2, overflow = TextOverflow.Ellipsis)
        mark?.invoke()
    }
}
