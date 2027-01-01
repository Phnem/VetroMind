package ai.vetro.ui.design

import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.layout.Spacer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.unit.toSize
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The landscape behind one window. The shell moves the camera through [sight]; the background and every pane of
 * glass over it read the same numbers while drawing, so nothing recomposes when a finger moves them.
 */
@Stable
internal class Scenery {
    var sight: () -> Sight by mutableStateOf({ Sight(pan = .30f, horizon = .40f) })
    /** The window of the house: dark without a connection, lit with one, bright while a model is running. */
    val lamp = Animatable(.6f)

    internal var origin by mutableStateOf(Offset.Zero)
    internal var window by mutableStateOf(Size.Zero)
    internal var art by mutableStateOf<LandscapeArt?>(null)
    internal var tones by mutableStateOf(NightTones)
    /** The other time of day, fading away after a change of theme. */
    internal var past by mutableStateOf<Pair<LandscapeArt, DesignTones>?>(null)
    internal val dawn = Animatable(1f)
}

/** The landscape the next background should draw. */
internal val LocalSceneryControl = staticCompositionLocalOf { Scenery() }

/** The landscape this content already lies on; null in the classic design, in dialogs and in other windows. */
internal val LocalScenery = staticCompositionLocalOf<Scenery?> { null }

/** For dialogs and popups: they are windows of their own and cannot look through to the landscape of another one. */
@Composable
internal fun Detached(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalScenery provides null, content = content)

@Composable
internal fun LandscapeCanvas(scenery: Scenery, modifier: Modifier = Modifier) {
    val tones = LocalDesignTones.current
    // Painted once per theme; from then on it is there in the first frame.
    LandscapeArt.ready(tones.isDark)?.let { if (scenery.art == null) { scenery.art = it; scenery.tones = tones } }
    LaunchedEffect(scenery, tones) {
        val art = withContext(Dispatchers.Default) { LandscapeArt.of(tones.isDark) }
        val before = scenery.art
        if (before != null && scenery.tones !== tones) {
            scenery.dawn.snapTo(0f)
            scenery.past = before to scenery.tones
        }
        scenery.art = art
        scenery.tones = tones
        scenery.dawn.animateTo(1f, MotionTokens.tweenEmphasized())
        scenery.past = null
    }
    Spacer(modifier
        .onGloballyPositioned { scenery.origin = it.positionInRoot(); scenery.window = it.size.toSize() }
        .drawBehind { drawScenery(scenery) })
}

/** The landscape over the whole drawing area, whatever it is: the window or a page pushed over another one. */
internal fun DrawScope.drawScenery(scenery: Scenery) {
    val sight = scenery.sight()
    val tones = scenery.tones
    val art = scenery.art
    if (art == null) {
        // The first moment, until the picture is ready: the same tones without clouds.
        drawRect(Brush.verticalGradient(0f to tones.main[20], sight.horizon to tones.main[if (tones.isDark) 30 else 10],
            1f to tones.page))
        drawRect(tones.page, alpha = sight.veil)
    } else {
        val past = scenery.past
        if (past != null) {
            drawRect(past.second.page)
            drawLandscape(past.first, past.second, size, sight, scenery.lamp.value)
            val fade = Paint().apply { alpha = scenery.dawn.value.coerceIn(0f, 1f) }
            drawIntoCanvas { it.saveLayer(Rect(Offset.Zero, size), fade) }
        }
        drawRect(tones.page)
        drawLandscape(art, tones, size, sight, scenery.lamp.value)
        if (past != null) drawIntoCanvas { it.restore() }
    }
    drawGrain(if (tones.isDark) .030f else .022f)
}

/**
 * How far the content of a page has been scrolled away from its beginning, px. Only what a finger or a wheel moves
 * is counted, and reaching the beginning sets it back to zero.
 */
@Stable
internal class Travel : NestedScrollConnection {
    private var own by mutableFloatStateOf(0f)
    /** Pages inside this page that scroll on their own. */
    var inner: (() -> Float)? by mutableStateOf(null)
    val px: Float get() = inner?.invoke() ?: own

    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
        own = if (available.y > .5f) 0f else (own - consumed.y).coerceAtLeast(0f)
        return Offset.Zero
    }
}

/** The travel of the page this content belongs to. */
internal val LocalTravel = staticCompositionLocalOf<Travel?> { null }

internal fun Modifier.travels(travel: Travel?): Modifier = if (travel == null) this else nestedScroll(travel)

/** Scrolled content needs calm behind it: the landscape moves away at half speed and sinks into the page tone. */
internal fun Sight.scrolled(travel: Float, density: Float): Sight {
    if (travel <= 0f) return this
    val t = (travel / (120f * density)).coerceIn(0f, 1f)
    return copy(lift = lift + travel * .5f, veil = veil + (1f - veil) * t * t * (3f - 2f * t) * .9f)
}

internal fun lerp(from: Sight, to: Sight, share: Float): Sight = when (share) {
    0f -> from
    1f -> to
    else -> Sight(from.pan + (to.pan - from.pan) * share, from.horizon + (to.horizon - from.horizon) * share,
        from.veil + (to.veil - from.veil) * share, from.lift + (to.lift - from.lift) * share)
}
