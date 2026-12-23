package ai.vetro

import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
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

/** Rounds a page while it is off its resting place, so that it reads as a window being moved. */
internal fun GraphicsLayerScope.movingCorners(moving: Boolean) {
    if (!moving) return
    shape = RoundedCornerShape(32.dp)
    clip = true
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
    base: @Composable () -> Unit,
    page: @Composable () -> Unit,
) {
    val shift = remember { Animatable(if (open) 0f else 1f) }
    val scope = rememberCoroutineScope()
    val active = LocalPageActive.current
    val onScreen by remember { derivedStateOf { shift.value < 1f } }
    LaunchedEffect(open) {
        shift.animateTo(if (open) 0f else 1f, if (open) MotionTokens.sheetPresent() else MotionTokens.tweenStandard())
    }
    // Registered before either page composes, so that a Back handler inside them answers first.
    PageBackGesture(open, drag = { shift.snapTo(it * BACK_FOLLOW) },
        cancel = { scope.launch { shift.animateTo(0f, MotionTokens.springSurface()) } }, back = close)
    Box(modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize()
            .graphicsLayer {
                val covered = 1f - shift.value.coerceIn(0f, 1f)
                alpha = if (covered >= .999f) 0f else 1f
                scaleX = 1f - .06f * covered
                scaleY = scaleX
                translationX = -covered * size.width * .25f
            }
            .drawWithContent {
                drawContent()
                val covered = 1f - shift.value.coerceIn(0f, 1f)
                if (covered > 0f) drawRect(Color.Black, alpha = .28f * covered)
            }) {
            CompositionLocalProvider(LocalPageActive provides (active && !open)) { base() }
        }
        if (open || onScreen) Box(Modifier.fillMaxSize()
            .graphicsLayer {
                translationX = shift.value * size.width
                movingCorners(shift.value > .001f)
            }
            // Touches must not fall through to the page underneath.
            .pointerInput(Unit) { detectTapGestures { } }) {
            CompositionLocalProvider(LocalPageActive provides (active && open)) { page() }
        }
    }
}
