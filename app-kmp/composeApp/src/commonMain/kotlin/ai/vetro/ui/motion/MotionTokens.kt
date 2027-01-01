package ai.vetro.ui.motion

import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.touch
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.IntOffset

/**
 * Single source of truth for all motion physics in Vetro Mind.
 * Calibrated springs from Vetro Modules (vetrostudio.bid/modules.html) and Vetro Design Guidelines.
 * UI code never invents raw spring() numbers outside this table.
 */
object MotionTokens {
    /** Каретка едет к новой позиции и вытягивается по скорости (--input-caret 700/32, ζ≈0.60). */
    fun <T> inputCaret(reduced: Boolean = false): SpringSpec<T> = referenceSpring(700f, 32f, reduced)

    /** Морфинг рамки поля при фокусе (--input-morph 300/20, ζ≈0.58). */
    fun <T> inputMorph(reduced: Boolean = false): SpringSpec<T> = referenceSpring(300f, 20f, reduced)

    /** Всплытие подписи над текстом (input.js: S(0, 420, 26), ζ≈0.63). */
    fun <T> inputLabel(reduced: Boolean = false): SpringSpec<T> = referenceSpring(420f, 26f, reduced)

    /** Встряска поля при ошибке (input.js: S(0, 700, 10), ζ≈0.19): несколько быстрых качаний. */
    fun <T> inputShake(reduced: Boolean = false): SpringSpec<T> = referenceSpring(700f, 10f, reduced)

    private fun <T> referenceSpring(stiffness: Float, damping: Float, reduced: Boolean): SpringSpec<T> =
        spring(dampingRatio = if (reduced) 1f else damping / (2f * kotlin.math.sqrt(stiffness)), stiffness = stiffness)


    // --- Period-defined springs: (zeta, T), mass 1 ---

    /** Press squeeze: zeta 1.0, T 80 ms. */
    fun <T> springPressIn(): SpringSpec<T> = specSpring(1.00f, 80)

    /** Release, toggle, chevron: zeta 0.86, T 200 ms. */
    fun <T> springSnappy(): SpringSpec<T> = specSpring(0.86f, 200)

    /** Tactile bounce release (dock buttons / chips): zeta 0.60, T 200 ms. */
    fun <T> springPressRelease(): SpringSpec<T> = specSpring(0.60f, 200)

    /** Floating dock, scroll button, toast, popping card: zeta 0.88, T 240 ms. */
    fun <T> springSurface(): SpringSpec<T> = specSpring(0.88f, 240)

    /** New object appearing in a list: zeta 0.92, T 320 ms. */
    fun <T> springObject(): SpringSpec<T> = specSpring(0.92f, 320)

    /** A sent message flying from the composer to its place, with a small settle: zeta 0.78, T 380 ms. */
    fun <T> springSend(): SpringSpec<T> = specSpring(0.78f, 380)

    /** Any close: zeta 1.0 (zero bounce), T 160 ms (~65% of enter). */
    fun <T> springExit(): SpringSpec<T> = specSpring(1.00f, 160)

    // --- Menus, popovers, sheets & dialogs ---

    /** Dropdown / context menus — slight overshoot (zeta 0.72). */
    fun <T> menuPop(): SpringSpec<T> = spring(dampingRatio = 0.72f, stiffness = 503.6f)

    /** Bottom sheet / floating dock window appearing. */
    fun <T> sheetPresent(): SpringSpec<T> = spring(dampingRatio = 0.86f, stiffness = 380f)

    /** Forced dismiss / popover close — critical damping, zero bounce. */
    fun <T> sheetDismissForced(): SpringSpec<T> = spring(dampingRatio = 1.0f, stiffness = 700f)

    /** Rubber-band return after overscroll — critical damping. */
    fun <T> overscrollReturn(): SpringSpec<T> = spring(dampingRatio = 1.0f, stiffness = 400f)

    /** Floating bar returning when scrolling up. */
    fun <T> barReveal(): SpringSpec<T> = spring(dampingRatio = 0.9f, stiffness = 500f)

    /** Popup dialog settling cleanly with a subtle tactile touch. */
    fun <T> dialogPop(): SpringSpec<T> = spring(dampingRatio = 0.75f, stiffness = 500f)

    // --- Large surfaces (heavier: longer period) ---

    fun <T> largeSurfaceEnter(): SpringSpec<T> = spring(dampingRatio = 0.92f, stiffness = 186.6f)
    fun <T> largeSurfaceExit(): SpringSpec<T> = spring(dampingRatio = 1f, stiffness = 438.6f)

    val largeSurfaceEnterBounds: SpringSpec<Rect> =
        spring(dampingRatio = 0.92f, stiffness = 186.6f, visibilityThreshold = Rect.VisibilityThreshold)
    val largeSurfaceExitBounds: SpringSpec<Rect> =
        spring(dampingRatio = 1f, stiffness = 438.6f, visibilityThreshold = Rect.VisibilityThreshold)

    // --- Content opacity curves ---

    val EaseEnter: Easing = CubicBezierEasing(0.16f, 1f, 0.3f, 1f)
    const val EaseEnterMillis: Int = 140
    val EaseExit: Easing = CubicBezierEasing(0.32f, 0.72f, 0f, 1f)
    const val EaseExitMillis: Int = 100
    const val WindowContentRevealDelayMillis: Int = 200
    const val StaggerMillis: Int = 24
    const val StaggerMaxItems: Int = 6
    const val ContentRevealDelayMillis: Int = 60

    // --- Notifications ---

    fun <T> notificationArrive(): SpringSpec<T> = specSpring(0.80f, 380)
    fun <T> notificationRebound(): SpringSpec<T> = specSpring(0.78f, 300)
    fun <T> notificationFling(): SpringSpec<T> = specSpring(1.00f, 220)
    fun <T> notificationReflow(): SpringSpec<T> = specSpring(0.72f, 340)

    fun notificationReflowOffset(order: Int): SpringSpec<IntOffset> {
        val stretch = 1f + 0.08f * order.coerceIn(0, StaggerMaxItems)
        val omega = 2f * Math.PI.toFloat() / (0.340f * stretch)
        return spring(
            dampingRatio = 0.72f,
            stiffness = omega * omega,
            visibilityThreshold = IntOffset.VisibilityThreshold,
        )
    }

    // --- New design: springs in the manner of iOS, (zeta, response in ms) ---

    /** A finger lands on something. */
    fun <T> touchDown(): SpringSpec<T> = specSpring(1.00f, 120)

    /** The finger lifts: one clear overshoot, so a tap reads as a push. */
    fun <T> touchUp(): SpringSpec<T> = specSpring(0.50f, 380)

    /** A tapped symbol hops on its own, livelier than the control around it. */
    fun <T> symbolPop(): SpringSpec<T> = specSpring(0.38f, 430)

    /** Pills, thumbs and highlights travelling from one place to another. */
    fun <T> glide(): SpringSpec<T> = specSpring(0.74f, 400)

    /** The stretch of something in flight catching up with its speed. */
    fun <T> stretch(): SpringSpec<T> = specSpring(0.60f, 300)

    /** Sheets, dialogs and windows arriving. */
    fun <T> present(): SpringSpec<T> = specSpring(0.84f, 460)

    /** The same windows leaving: no bounce. */
    fun <T> retire(): SpringSpec<T> = specSpring(1.00f, 320)

    /** A menu growing out of the button that opened it. */
    fun <T> bloom(): SpringSpec<T> = specSpring(0.70f, 360)

    /** A page pushed over another one. */
    fun <T> push(): SpringSpec<T> = specSpring(0.94f, 440)

    /** Content pulled past its end coming back. */
    fun <T> rubber(): SpringSpec<T> = specSpring(1.00f, 480)

    /** A bar with no known end goes back and forth. */
    fun shuttle(): androidx.compose.animation.core.InfiniteRepeatableSpec<Float> = androidx.compose.animation.core.infiniteRepeatable(
        tween(1_050, easing = androidx.compose.animation.core.FastOutSlowInEasing), androidx.compose.animation.core.RepeatMode.Reverse)

    /** One turn of the activity spokes takes [count] tenths of a second. */
    fun spokes(count: Int): androidx.compose.animation.core.InfiniteRepeatableSpec<Float> =
        androidx.compose.animation.core.infiniteRepeatable(tween(count * 100, easing = androidx.compose.animation.core.LinearEasing))

    /** The landscape behind the app: heavy, it follows a moment later. */
    fun <T> camera(): SpringSpec<T> = specSpring(0.95f, 900)

    // --- Light & colour transitions ---

    const val DurationFastMillis: Int = 160
    const val DurationStandardMillis: Int = 220
    const val DurationEmphasizedMillis: Int = 300

    fun <T> tweenFast(): FiniteAnimationSpec<T> = tween(DurationFastMillis)
    fun <T> tweenStandard(delayMillis: Int = 0): FiniteAnimationSpec<T> =
        tween(DurationStandardMillis, delayMillis = delayMillis)
    fun <T> tweenEmphasized(): FiniteAnimationSpec<T> = tween(DurationEmphasizedMillis)

    fun <T> easeEnter(durationMillis: Int = EaseEnterMillis, delayMillis: Int = 0): FiniteAnimationSpec<T> =
        tween(durationMillis, delayMillis = delayMillis, easing = EaseEnter)

    fun <T> easeExit(durationMillis: Int = EaseExitMillis): FiniteAnimationSpec<T> =
        tween(durationMillis, easing = EaseExit)

    fun stiffnessForPeriod(periodMillis: Int): Float {
        val omega = (2.0 * Math.PI / (periodMillis / 1000.0))
        return (omega * omega).toFloat()
    }

    private fun <T> specSpring(dampingRatio: Float, periodMillis: Int): SpringSpec<T> =
        spring(dampingRatio = dampingRatio, stiffness = stiffnessForPeriod(periodMillis))
}

/**
 * Tactile Vetro interactive modifier:
 * - Zero Material ripple waves; uses instant press highlight + 160ms fade-out.
 * - Calibrated spring squeeze on press (`springPressIn`) and snappy recovery (`springSnappy`).
 */
fun Modifier.vetroClickable(
    shape: Shape,
    hoverColor: Color = Color.Transparent,
    pressColor: Color = Color.Transparent,
    pressedScale: Float = 0.965f,
    enabled: Boolean = true,
    onClick: () -> Unit,
): Modifier = composed {
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val hovered by interactionSource.collectIsHoveredAsState()

    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) pressedScale else 1f,
        animationSpec = if (pressed) MotionTokens.springPressIn() else MotionTokens.springPressRelease(),
        label = "vetroScale",
    )
    val bgColor by animateColorAsState(
        targetValue = when {
            pressed && enabled -> pressColor
            hovered && enabled -> hoverColor
            else -> Color.Transparent
        },
        animationSpec = if (pressed) tween(0) else MotionTokens.tweenFast(),
        label = "vetroHighlight",
    )

    (if (isNext) touch(interactionSource) else graphicsLayer {
            scaleX = scale
            scaleY = scale
        })
        .clip(shape)
        .background(bgColor, shape)
        .clickable(
            interactionSource = interactionSource,
            indication = null,
            enabled = enabled,
            onClick = onClick,
        )
}
