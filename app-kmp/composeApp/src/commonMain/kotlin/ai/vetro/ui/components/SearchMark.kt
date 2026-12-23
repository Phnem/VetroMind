package ai.vetro.ui.components

import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/** The place a search result leads to: the message it is in, and the words that were looked for. */
internal class SearchMark(val chatId: String, val messageId: String, needle: String) {
    val needle = needle.trim().lowercase()

    /** Set once the place has been scrolled to, so that coming past it later does not jump back. */
    var shown = false
}

/** Set around the one message a search result led to. */
internal val LocalSearchMark = compositionLocalOf<SearchMark?> { null }

/**
 * Brings the part of a message that holds the found words into view and tints it for a moment.
 * [at] is how far down the content the words are.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun SearchSpot(mark: SearchMark, at: () -> Float = { 0f }, content: @Composable () -> Unit) {
    val requester = remember(mark) { BringIntoViewRequester() }
    val tint = remember(mark) { Animatable(0f) }
    val accent = LocalVetroColors.current.accentText
    val density = LocalDensity.current
    LaunchedEffect(mark) {
        if (mark.shown) return@LaunchedEffect
        // The list first lands on the message; its text is measured a frame later.
        repeat(3) { withFrameNanos { } }
        mark.shown = true
        val top = at()
        // Room is left above for the header and below for the composer, which lie over the list.
        with(density) { requester.bringIntoView(Rect(0f, top - 120.dp.toPx(), 1f, top + 220.dp.toPx())) }
        tint.animateTo(1f, MotionTokens.easeEnter())
        delay(1800)
        tint.animateTo(0f, MotionTokens.easeExit(400))
    }
    Box(
        Modifier.bringIntoViewRequester(requester).drawBehind {
            val outX = 6.dp.toPx()
            val outY = 4.dp.toPx()
            drawRoundRect(
                accent.copy(alpha = 0.18f * tint.value), Offset(-outX, -outY),
                Size(size.width + 2 * outX, size.height + 2 * outY), CornerRadius(10.dp.toPx()),
            )
        },
    ) { content() }
}
