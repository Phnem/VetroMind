package ai.vetro

import ai.vetro.ui.design.LocalScenery
import ai.vetro.ui.design.LocalTravel
import ai.vetro.ui.design.Scenery
import ai.vetro.ui.design.Travel
import ai.vetro.ui.design.drawScenery
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.travels
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.foundation.shape.RoundedCornerShape
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** How far a page under a held back gesture goes: a little short of the finger, so it still reads as held. */
internal const val BACK_FOLLOW = .9f

/** The new design moves the page below by this share of the width, like a pushed screen on iOS. */
private const val PARALLAX = .30f

/** Rounds a page while it is off its resting place, so that it reads as a window being moved. */
internal fun GraphicsLayerScope.movingCorners(moving: Boolean) {
    if (!moving) return
    shape = RoundedCornerShape(32.dp)
    clip = true
}

/** A page over another one shows the same landscape in the same place while it moves, and a soft shadow at its edge. */
private fun Modifier.pushed(scenery: Scenery, shift: () -> Float) = drawBehind {
    val off = shift() * size.width
    // In its place the page lies right over the window's own landscape: the page below is hidden by then.
    if (off < .5f) return@drawBehind
    val edge = 24.dp.toPx()
    translate(-edge) { drawRect(Brush.horizontalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = .22f)), 0f, edge),
        size = Size(edge, size.height)) }
    clipRect { translate(-off) { drawScenery(scenery) } }
}

/**
 * [page] lies over [base]: it slides in from the right, follows the back gesture under the finger and slides
 * away, while [base] comes back up from underneath. Both reach the screen edges and pad their own content.
 */
@Composable
internal fun PageSlide(
    open: Boolean,
    close: () -> Unit,
    modifier: Modifier = Modifier,
    /** Where the page is: 1 is off the screen on the right, 0 in its place. */
    shift: Animatable<Float, AnimationVector1D> = remember { Animatable(if (open) 0f else 1f) },
    base: @Composable () -> Unit,
    page: @Composable () -> Unit,
) {
    val next = isNext
    val scenery = LocalScenery.current
    val scope = rememberCoroutineScope()
    val active = LocalPageActive.current
    val onScreen by remember { derivedStateOf { shift.value < 1f } }
    LaunchedEffect(open) {
        shift.animateTo(if (open) 0f else 1f, if (next) MotionTokens.push()
            else if (open) MotionTokens.sheetPresent() else MotionTokens.tweenStandard())
    }
    // Registered before either page composes, so that a Back handler inside them answers first.
    PageBackGesture(open, drag = { shift.snapTo(it * BACK_FOLLOW) },
        cancel = { scope.launch { shift.animateTo(0f, if (next) MotionTokens.push() else MotionTokens.springSurface()) } }, back = close)
    // The landscape goes with whichever of the two pages is on the screen.
    val around = LocalTravel.current
    val below = remember { Travel() }
    val above = remember { Travel() }
    DisposableEffect(around) {
        around?.inner = { above.px + (below.px - above.px) * shift.value.coerceIn(0f, 1f) }
        onDispose { around?.inner = null }
    }
    Box(modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize()
            .graphicsLayer {
                val covered = 1f - shift.value.coerceIn(0f, 1f)
                alpha = if (covered >= .999f) 0f else 1f
                if (next) { translationX = -covered * size.width * PARALLAX; return@graphicsLayer }
                scaleX = 1f - .06f * covered
                scaleY = scaleX
                translationX = -covered * size.width * .25f
            }
            .drawWithContent {
                drawContent()
                val covered = 1f - shift.value.coerceIn(0f, 1f)
                if (covered > 0f) drawRect(Color.Black, alpha = (if (next) .12f else .28f) * covered)
            }.travels(below.takeIf { next })) {
            CompositionLocalProvider(LocalPageActive provides (active && !open), LocalTravel provides below) { base() }
        }
        if (open || onScreen) Box(Modifier.fillMaxSize()
            .graphicsLayer {
                translationX = shift.value * size.width
                if (!next) movingCorners(shift.value > .001f)
            }
            .then(if (next && scenery != null) Modifier.pushed(scenery) { shift.value } else Modifier)
            .travels(above.takeIf { next })
            // Touches must not fall through to the page underneath.
            .pointerInput(Unit) { detectTapGestures { } }) {
            CompositionLocalProvider(LocalPageActive provides (active && open), LocalTravel provides above) { page() }
        }
    }
}
