package ai.vetro.ui.design

import androidx.compose.foundation.border
import androidx.compose.foundation.background
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onLayoutRectChanged
import androidx.compose.ui.unit.toOffset
import ai.vetro.ui.glass.GlassSurfaceKind
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.addOutline
import androidx.compose.ui.graphics.drawOutline
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.shadow.Shadow
import androidx.compose.ui.platform.LocalGraphicsContext
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp

/** Matte glass of the new design: what lies behind, out of focus, then tint, grain, a hairline and two highlights. */
@Immutable
internal class Frost(
    val blur: Dp,
    val saturation: Float,
    val contrast: Float,
    /** Laid over the blurred background; text is readable because of it. */
    val tint: Color,
    val grain: Float,
    val rim: Color,
    val top: Color,
    val bottom: Color,
    val shadows: List<Shadow>,
)

private fun shadow(radius: Dp, drop: Dp, alpha: Float) =
    Shadow(radius = radius, color = Color.Black, offset = DpOffset(0.dp, drop), alpha = alpha)

internal fun DesignTones.frost(kind: GlassSurfaceKind): Frost {
    val thick = kind == GlassSurfaceKind.Thick
    return Frost(
        blur = 24.dp,
        saturation = if (isDark) 1.16f else 1.10f,
        contrast = if (isDark) 1.05f else 1.03f,
        tint = when (kind) {
            GlassSurfaceKind.Dock -> panel.copy(alpha = if (isDark) .60f else .62f)
            GlassSurfaceKind.Sidebar, GlassSurfaceKind.Notification -> panel.copy(alpha = if (isDark) .70f else .72f)
            GlassSurfaceKind.Thick -> page.copy(alpha = if (isDark) .84f else .86f)
        },
        grain = if (isDark) .030f else .022f,
        rim = if (isDark) Color(0x29FFFFFF) else Color(0x1F000000),
        top = if (isDark) Color(0x1FFFFFFF) else Color(0xCCFFFFFF),
        bottom = if (isDark) Color(0x0AFFFFFF) else Color(0x33FFFFFF),
        shadows = when {
            thick -> listOf(shadow(3.dp, 1.dp, if (isDark) .35f else .12f), shadow(48.dp, 8.dp, if (isDark) .45f else .25f))
            else -> listOf(shadow(3.dp, 1.dp, if (isDark) .32f else .12f), shadow(32.dp, 12.dp, if (isDark) .34f else .10f))
        },
    )
}

internal fun Outline.toPath(): Path = Path().also { it.addOutline(this) }

/** Tint, grain and the light on the edges; the blurred background is already there. */
internal fun DrawScope.drawFrost(outline: Outline, path: Path, frost: Frost) {
    clipPath(path) {
        drawRect(frost.tint)
        drawGrain(frost.grain)
        // The light falls from above and comes back a little from below.
        drawRect(Brush.verticalGradient(0f to frost.top, 1f to Color.Transparent, endY = 1.5f * density), alpha = .55f)
        drawRect(Brush.verticalGradient(0f to Color.Transparent, 1f to frost.bottom,
            startY = size.height - 2f * density, endY = size.height))
    }
    // One physical pixel, drawn inside the edge.
    clipPath(path) { drawOutline(outline, frost.rim, style = Stroke(2f)) }
}

/** The shadow of something see-through is cut out from under it, otherwise the glass turns grey. */
@Composable
internal fun Modifier.frostShadow(shape: Shape, shadows: List<Shadow>): Modifier {
    val context = LocalGraphicsContext.current.shadowContext
    val painters = remember(context, shape, shadows) { shadows.map { context.createDropShadowPainter(shape, it) } }
    return drawWithCache {
        val path = shape.createOutline(size, layoutDirection, this).toPath()
        onDrawBehind {
            clipPath(path, ClipOp.Difference) { painters.forEach { with(it) { draw(size) } } }
        }
    }
}

/** The landscape the way matte glass at [place] shows it, without a gap anywhere. */
private fun DrawScope.drawSoftScenery(scenery: Scenery?, tones: DesignTones, place: Offset) {
    drawRect(tones.page)
    val art = scenery?.art ?: return
    if (scenery.tones !== tones) return
    val at = scenery.origin - place
    translate(at.x, at.y) { drawLandscape(art, tones, scenery.window, scenery.sight(), scenery.lamp.value, soft = true) }
}

/** Where this surface is in the window, also while a page or a popover carries it along. */
private fun Modifier.placed(place: (Offset) -> Unit) = onLayoutRectChanged(0, 0) { place(it.positionInRoot.toOffset()) }

/** Live glass of the new design: [blurred] draws what lies behind, everything above it is the same on every platform. */
@Composable
internal fun Modifier.liveGlass(
    shape: Shape, kind: GlassSurfaceKind, blurred: @Composable Modifier.(Shape, Frost) -> Modifier,
): Modifier {
    val tones = LocalDesignTones.current
    val scenery = LocalScenery.current
    var place by remember { mutableStateOf(Offset.Zero) }
    val frost = remember(tones, kind) { tones.frost(kind) }
    return frostShadow(shape, frost.shadows).placed { place = it }.drawWithCache {
        // What [blurred] has to show is the content alone; the landscape behind it is painted here, already soft.
        val path = shape.createOutline(size, layoutDirection, this).toPath()
        onDrawBehind { clipPath(path) { drawSoftScenery(scenery, tones, place) } }
    }.blurred(shape, frost).drawWithCache {
        val outline = shape.createOutline(size, layoutDirection, this)
        val path = outline.toPath()
        onDrawBehind { drawFrost(outline, path, frost) }
    }
}

/**
 * A pane of glass that lies among the content, over the landscape: a card, a panel, a field. It shows the landscape
 * out of focus without blurring anything live, so a long list of them stays cheap and works on every Android.
 */
@Composable
internal fun Modifier.pane(shape: Shape, tint: Color = LocalDesignTones.current.pane): Modifier {
    val tones = LocalDesignTones.current
    val scenery = LocalScenery.current
    var place by remember { mutableStateOf(Offset.Zero) }
    val frost = remember(tones, tint, scenery == null) {
        tones.frost(GlassSurfaceKind.Sidebar).let {
            // Nothing to look through: an honest solid plate instead of a grey film.
            Frost(it.blur, 1f, 1f, if (scenery == null) tint.copy(alpha = 1f) else tint, it.grain, it.rim, it.top, it.bottom, emptyList())
        }
    }
    return placed { place = it }.drawWithCache {
        val outline = shape.createOutline(size, layoutDirection, this)
        val path = outline.toPath()
        onDrawBehind {
            if (scenery != null) clipPath(path) { drawSoftScenery(scenery, tones, place) }
            drawFrost(outline, path, frost)
        }
    }
}

/** A card of a screen that paints its own: flat and clipped in the classic design, a pane of glass in the new one. */
@Composable
internal fun Modifier.card(shape: Shape, fill: Color): Modifier =
    if (isNext) pane(shape, fill).clip(shape) else clip(shape).background(fill)

/** The same without the clip. */
@Composable
internal fun Modifier.cardFill(shape: Shape, fill: Color): Modifier = if (isNext) pane(shape, fill) else background(fill, shape)

/** The outline of a classic card; a pane of glass has a rim of its own. */
@Composable
internal fun Modifier.outline(width: Dp, color: Color, shape: Shape): Modifier = if (isNext) this else border(width, color, shape)
