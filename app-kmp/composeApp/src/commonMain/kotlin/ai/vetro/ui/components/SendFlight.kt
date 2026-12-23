package ai.vetro.ui.components

import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import kotlin.math.roundToInt
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * A message on its way from the composer to its place in the chat. The chat shows it at once under [key];
 * [before] are the messages there were, so that the host's copy of this one can be told apart and take over.
 */
internal class SendFlight(val key: String, val text: String, val before: Set<String>) {
    /** Where the typed text was, in root coordinates. */
    var from = Offset.Zero

    /** Where the bubble lies in the list. It moves while the list scrolls to the end. */
    var to by mutableStateOf<Offset?>(null)
    var width by mutableStateOf(0)
    val progress = Animatable(0f, visibilityThreshold = 0.001f)
}

/** Records where the real bubble lies and keeps it unseen while its double is in the air. */
internal fun Modifier.landing(flight: SendFlight?): Modifier = if (flight == null) this else
    onGloballyPositioned { flight.to = it.positionInRoot(); flight.width = it.size.width }.graphicsLayer { alpha = 0f }

/** The double that flies, drawn over the composer so that it is seen leaving it. */
@Composable
internal fun BoxScope.SendGhost(flight: SendFlight, landed: () -> Unit, bubble: @Composable () -> Unit) {
    var origin by remember { mutableStateOf(Offset.Zero) }
    LaunchedEffect(flight) {
        // With no place to land, the double does not stay on screen.
        val placed = withTimeoutOrNull(1_000) { snapshotFlow { flight.to }.first { it != null } }
        if (placed != null) flight.progress.animateTo(1f, MotionTokens.springSend())
        landed()
    }
    Box(Modifier.matchParentSize().onGloballyPositioned { origin = it.positionInRoot() }) {
        if (flight.to == null) return@Box
        Box(
            Modifier.offset {
                val end = flight.to ?: flight.from
                // A wide bubble starts no further right than it ends, or it would hang over the edge.
                val start = Offset(minOf(flight.from.x, end.x), flight.from.y)
                val at = start + (end - start) * flight.progress.value - origin
                IntOffset(at.x.roundToInt(), at.y.roundToInt())
            }.width(with(LocalDensity.current) { flight.width.toDp() }),
        ) { bubble() }
    }
}
