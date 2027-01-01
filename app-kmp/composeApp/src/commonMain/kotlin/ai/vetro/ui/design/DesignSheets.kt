package ai.vetro.ui.design

import ai.vetro.FullScreenDialog
import ai.vetro.PageBackGesture
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import androidx.compose.foundation.shape.RoundedCornerShape as FoundationCornerShape

/** What lies under the sheets of a window: it steps back while one of them is open, as far as the sheet has come up. */
@Stable
internal class Stage {
    internal val sheets = mutableStateListOf<() -> Float>()
    val away: Float get() = sheets.maxOfOrNull { it() }?.coerceIn(0f, 1f) ?: 0f
}

internal val LocalStage = staticCompositionLocalOf { Stage() }

/** The page behind a sheet: smaller, with round corners, a little darker. */
internal fun Modifier.onStage(stage: Stage): Modifier = graphicsLayer {
    val away = stage.away
    if (away <= 0f) return@graphicsLayer
    val scale = 1f - .07f * away
    scaleX = scale; scaleY = scale
    shape = FoundationCornerShape(32.dp * away)
    clip = true
}

/**
 * A sheet in the manner of iOS. It rises on a spring while the page behind steps back, follows a finger on the handle
 * and on its own content, resists being pulled up, and leaves with the speed of the throw. In a wide window the same
 * sheet is a panel in the middle. [close] runs once it has left.
 */
@Composable
internal fun NextSheet(
    close: () -> Unit,
    /** A short question: it stands in the middle on every screen. */
    alert: Boolean = false,
    header: @Composable (dismiss: () -> Unit) -> Unit,
    content: @Composable ColumnScope.(dismiss: () -> Unit) -> Unit,
) {
    val colors = LocalVetroColors.current
    val tones = LocalDesignTones.current
    val scope = rememberCoroutineScope()
    val finish by rememberUpdatedState(close)
    /** Shift of the sheet from its place, in heights of the sheet: 1 is below the edge, under 0 it is pulled up. */
    val shift = remember { Animatable(1f) }
    val pulled = remember { Animatable(0f) }
    var height by remember { mutableFloatStateOf(0f) }
    var leaving by remember { mutableStateOf(false) }
    val stage = LocalStage.current
    val own = remember { Stage() }
    DisposableEffect(stage) {
        val up: () -> Float = { 1f - shift.value - pulled.value }
        stage.sheets.add(up)
        onDispose { stage.sheets.remove(up) }
    }
    fun leave(speed: Float = 0f) {
        if (leaving) return
        leaving = true
        scope.launch {
            shift.animateTo(1f, MotionTokens.retire(), initialVelocity = speed.coerceAtLeast(shift.velocity))
            finish()
        }
    }
    val dismiss = remember { { leave() } }
    LaunchedEffect(Unit) { shift.animateTo(0f, MotionTokens.present()) }

    fun drag(by: Float) {
        if (height <= 0f || leaving) return
        // Above its place the sheet only gives: a tenth of the pull arrives.
        val share = by / height
        val next = if (shift.value + share < 0f) shift.value + share * .12f else shift.value + share
        scope.launch { shift.snapTo(next.coerceIn(-.06f, 1f)) }
    }
    fun letGo(speed: Float) {
        if (height <= 0f || leaving) return
        val throwing = speed / height
        if (shift.value + throwing * .18f > .42f) leave(throwing)
        else scope.launch { shift.animateTo(0f, MotionTokens.present(), initialVelocity = throwing) }
    }
    val fromContent = remember {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                // While the sheet is down, a finger going up first brings it back.
                if (available.y >= 0f || shift.value <= 0f || source != NestedScrollSource.UserInput) return Offset.Zero
                val take = available.y.coerceAtLeast(-shift.value * height)
                drag(take)
                return Offset(0f, take)
            }
            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
                if (available.y <= 0f || source != NestedScrollSource.UserInput) return Offset.Zero
                drag(available.y)
                return Offset(0f, available.y)
            }
            override suspend fun onPreFling(available: Velocity): Velocity {
                if (shift.value <= 0f) return Velocity.Zero
                letGo(available.y)
                return available
            }
        }
    }

    FullScreenDialog(Color.Transparent, colors.isDark, dismiss, bare = true) {
        PageBackGesture(true, drag = { pulled.snapTo(it * .3f) },
            cancel = { scope.launch { pulled.animateTo(0f, MotionTokens.present()) } }, back = dismiss)
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val window = maxHeight
            val middle = alert || maxWidth >= 840.dp
            Box(Modifier.fillMaxSize().drawBehind { drawRect(colors.scrim, alpha = (1f - shift.value - pulled.value).coerceIn(0f, 1f)) }
                .clickable(remember { MutableInteractionSource() }, null, onClick = dismiss))
            val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
            val shape = if (middle) FoundationCornerShape(32.dp) else FoundationCornerShape(topStart = 32.dp, topEnd = 32.dp)
            Box(Modifier.fillMaxSize().imePadding(), if (middle) Alignment.Center else Alignment.BottomCenter) {
                Column(Modifier.padding(horizontal = if (middle) 24.dp else 0.dp).widthIn(max = if (alert) 480.dp else 640.dp).fillMaxWidth().heightIn(max = window - top - if (middle) 64.dp else 24.dp)
                    .onSizeChanged { height = it.height.toFloat() }
                    .graphicsLayer {
                        val down = shift.value + pulled.value
                        if (middle) {
                            // A panel has no edge to come from: it grows from a little below its place.
                            alpha = (1f - down * 1.6f).coerceIn(0f, 1f)
                            translationY = down * 96.dp.toPx()
                            scaleX = 1f - .08f * down.coerceIn(0f, 1f); scaleY = scaleX
                        } else translationY = down * size.height
                    }
                    // Pulled up, the sheet shows more of itself below and no gap.
                    .drawBehind { if (!middle) drawRect(tones.page, Offset(0f, size.height - 1f), size.copy(height = size.height * .1f)) }
                    .pane(shape, tones.page.copy(alpha = .90f)).clip(shape)
                    .onStage(own).nestedScroll(fromContent)) {
                    Box(Modifier.fillMaxWidth().draggable(rememberDraggableState { drag(it) }, Orientation.Vertical,
                        onDragStopped = { letGo(it) })) {
                        Column(Modifier.fillMaxWidth()) {
                            // A question is answered, not dragged away.
                            Box(Modifier.fillMaxWidth().height(24.dp), Alignment.Center) {
                                if (!alert) Box(Modifier.size(40.dp, 4.dp).background(tones.main[50].copy(alpha = .8f), CircleShape))
                            }
                            header(dismiss)
                        }
                    }
                    CompositionLocalProvider(LocalStage provides own) {
                        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).navigationBarsPadding()) { content(dismiss) }
                    }
                }
            }
        }
    }
}
