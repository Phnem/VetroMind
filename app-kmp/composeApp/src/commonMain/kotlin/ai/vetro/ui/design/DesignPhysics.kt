package ai.vetro.ui.design

import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.ui.graphics.Shape
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.animate
import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.LocalOverscrollFactory
import androidx.compose.foundation.OverscrollEffect
import androidx.compose.foundation.OverscrollFactory
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalRippleConfiguration
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ProvidedValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.layout.Measurable
import androidx.compose.ui.layout.MeasureResult
import androidx.compose.ui.layout.MeasureScope
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.LayoutModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.node.TraversableNode
import androidx.compose.ui.node.TraversableNode.Companion.TraverseDescendantsAction
import androidx.compose.ui.node.traverseDescendants
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.max
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import androidx.compose.material3.Icon as MaterialIcon

/** What the whole app feels like under a finger in the new design. Classic gets an empty list and keeps its own. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun rememberTouchPhysics(next: Boolean): Array<ProvidedValue<*>> = remember(next) {
    if (!next) emptyArray() else arrayOf(
        LocalIndication provides TouchIndication,
        LocalRippleConfiguration provides null,
        LocalOverscrollFactory provides RubberBands,
    )
}

// --- Touch ---

private object TouchKey

/** How far an edge gives in under a finger. In dp, so a wide row sinks as deep as a small button. */
private val TouchDepth = 7.dp
private const val TOUCH_LIMIT = .10f

/**
 * A control that gives in while it is held, jumps back with one overshoot when it is let go, and passes the
 * push on to the symbols inside it, see [Icon].
 */
private class TouchNode(var source: InteractionSource) : Modifier.Node(), LayoutModifierNode, TraversableNode {
    override val traverseKey: Any get() = TouchKey
    private val press = Animatable(0f)
    private var watching: Job? = null
    private var moving: Job? = null
    private val layer: GraphicsLayerScope.() -> Unit = {
        val give = (TouchDepth.toPx() / max(size.width, size.height).coerceAtLeast(1f)).coerceAtMost(TOUCH_LIMIT)
        val scale = 1f - give * press.value
        scaleX = scale; scaleY = scale
    }

    override fun MeasureScope.measure(measurable: Measurable, constraints: Constraints): MeasureResult {
        val body = measurable.measure(constraints)
        return layout(body.width, body.height) { body.placeWithLayer(0, 0, layerBlock = layer) }
    }

    override fun onAttach() = watch()

    fun watch() {
        watching?.cancel()
        watching = coroutineScope.launch {
            var held = 0
            source.interactions.collect {
                when (it) {
                    is PressInteraction.Press -> { held++; hold() }
                    is PressInteraction.Release -> { held--; if (held <= 0) letGo(tapped = true) }
                    is PressInteraction.Cancel -> { held--; if (held <= 0) letGo(tapped = false) }
                }
            }
        }
    }

    private fun hold() {
        moving?.cancel()
        moving = coroutineScope.launch { press.animateTo(1f, MotionTokens.touchDown()) }
    }

    private fun letGo(tapped: Boolean) {
        moving?.cancel()
        moving = coroutineScope.launch {
            // A quick tap ends before the control has moved: it sinks first, otherwise nothing would be seen.
            if (tapped && press.value < .8f) press.animateTo(1f, MotionTokens.touchDown())
            if (tapped) push()
            press.animateTo(0f, MotionTokens.touchUp())
        }
    }

    private fun push() = traverseDescendants(TouchKey) {
        if (it is SymbolNode) { it.hop(); TraverseDescendantsAction.ContinueTraversal }
        // A button inside a button answers for its own symbols.
        else TraverseDescendantsAction.SkipSubtreeAndContinueTraversal
    }
}

private data class TouchElement(val source: InteractionSource) : ModifierNodeElement<TouchNode>() {
    override fun create() = TouchNode(source)
    override fun update(node: TouchNode) {
        if (node.source !== source) { node.source = source; node.watch() }
    }
}

/** For controls that draw their own background: the whole of it moves, not only the label. */
internal fun Modifier.touch(source: InteractionSource): Modifier = this then TouchElement(source)

/**
 * Whether the person moves about with keys. A ring around the focus helps them find it, while a finger or a mouse is
 * already there. A touched phone takes the focus off its controls by itself, so only the desktop app has to tell.
 */
internal object Hands { var onKeys by mutableStateOf(true) }

/** The ring around the control that the keys have reached. */
@Composable
internal fun Modifier.ring(source: InteractionSource, shape: Shape): Modifier {
    val focused by source.collectIsFocusedAsState()
    return if (focused && Hands.onKeys) border(2.dp, LocalDesignTones.current.ink, shape) else this
}

internal object TouchIndication : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = TouchNode(interactionSource)
    override fun equals(other: Any?) = other === this
    override fun hashCode() = 0x70C4
}

/** The symbol inside a tapped control: it gets a push and rings out on its own, livelier spring. */
private class SymbolNode : Modifier.Node(), LayoutModifierNode, TraversableNode {
    override val traverseKey: Any get() = TouchKey
    private val swing = Animatable(0f)
    private val layer: GraphicsLayerScope.() -> Unit = { scaleX = 1f + swing.value; scaleY = scaleX }

    override fun MeasureScope.measure(measurable: Measurable, constraints: Constraints): MeasureResult {
        val body = measurable.measure(constraints)
        return layout(body.width, body.height) { body.placeWithLayer(0, 0, layerBlock = layer) }
    }

    fun hop() {
        coroutineScope.launch { swing.animateTo(0f, MotionTokens.symbolPop(), initialVelocity = swing.velocity + 5.2f) }
    }
}

private object SymbolElement : ModifierNodeElement<SymbolNode>() {
    override fun create() = SymbolNode()
    override fun update(node: SymbolNode) = Unit
    override fun equals(other: Any?) = other === this
    override fun hashCode() = 0x5B01
}

internal fun Modifier.symbol(): Modifier = this then SymbolElement

/** Material's Icon. In the new design it hops when the control around it is tapped. */
@Composable
internal fun Icon(
    imageVector: ImageVector, contentDescription: String?, modifier: Modifier = Modifier,
    tint: Color = LocalContentColor.current,
) = MaterialIcon(imageVector, contentDescription, if (isNext) Modifier.symbol().then(modifier) else modifier, tint)

// --- Rubber edges ---

/** Lists pulled past their end stretch less and less and come back on a spring, with the speed they had. */
internal object RubberBands : OverscrollFactory {
    override fun createOverscrollEffect(): OverscrollEffect = RubberBand()
    override fun equals(other: Any?) = other === this
    override fun hashCode() = 0x2BBE
}

/** How far something goes when a finger pulls it [pull] past its end, [extent] being its own size. */
internal fun rubber(pull: Float, extent: Float): Float {
    if (pull == 0f || extent <= 0f) return 0f
    return pull * .55f * extent / (extent + .55f * abs(pull))
}

private class RubberBand : OverscrollEffect {
    /** How far the finger went past the end; the content follows by [rubber]. */
    private var pull by mutableStateOf(Offset.Zero)
    private val body = Body()
    override val node: DelegatableNode get() = body
    override val isInProgress: Boolean get() = pull != Offset.Zero

    override fun applyToScroll(delta: Offset, source: NestedScrollSource, performScroll: (Offset) -> Offset): Offset {
        // Going back first takes up the stretch, only then does the list move again.
        val back = Offset(givenBack(pull.x, delta.x), givenBack(pull.y, delta.y))
        if (back != Offset.Zero) pull += back
        val rest = delta - back
        val used = performScroll(rest)
        if (source == NestedScrollSource.UserInput) pull += rest - used
        return back + used
    }

    private fun givenBack(stretch: Float, delta: Float): Float = when {
        stretch * delta >= 0f -> 0f
        abs(delta) <= abs(stretch) -> delta
        else -> -stretch
    }

    override suspend fun applyToFling(velocity: Velocity, performFling: suspend (Velocity) -> Velocity) {
        val left = if (pull == Offset.Zero) velocity - performFling(velocity) else velocity
        val from = pull
        if (from == Offset.Zero && abs(left.x) < 1f && abs(left.y) < 1f) return
        val speed = Offset(left.x, left.y)
        animate(Offset.VectorConverter, from, Offset.Zero, speed, MotionTokens.rubber()) { value, _ ->
            pull = Offset(sameSide(from.x, speed.x, value.x), sameSide(from.y, speed.y, value.y))
        }
    }

    /** A hard throw back must not stretch the other end. */
    private fun sameSide(from: Float, speed: Float, value: Float): Float =
        if (from != 0f && from * value < 0f) 0f else if (from == 0f && speed * value < 0f) 0f else value

    private inner class Body : Modifier.Node(), LayoutModifierNode {
        override fun MeasureScope.measure(measurable: Measurable, constraints: Constraints): MeasureResult {
            val content = measurable.measure(constraints)
            return layout(content.width, content.height) {
                content.placeWithLayer(0, 0) {
                    translationX = rubber(pull.x, size.width)
                    translationY = rubber(pull.y, size.height)
                }
            }
        }
    }
}
