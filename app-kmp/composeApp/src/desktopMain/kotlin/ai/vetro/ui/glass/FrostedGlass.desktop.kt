package ai.vetro.ui.glass

import ai.vetro.ui.design.Frost
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.liveGlass
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.addOutline
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.GlobalPositionAwareModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.node.requireGraphicsContext
import androidx.compose.ui.unit.IntSize
import kotlin.math.roundToInt
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.awt.image.BufferedImage
import kotlin.random.Random

@Stable
actual class VetroBackdropState {
    /** Only the new design looks through its glass; the classic one paints a solid plate and records nothing. */
    internal var live by mutableStateOf(false)
    internal var layer: GraphicsLayer? = null
    internal var origin by mutableStateOf(Offset.Zero)
    /** Grows with every drawing of the source, so that the glass over it is drawn again. */
    internal var drawn by mutableIntStateOf(0)
}

@Composable
actual fun rememberVetroBackdrop(): VetroBackdropState {
    val next = isNext
    return remember { VetroBackdropState() }.also { it.live = next }
}

actual fun Modifier.vetroBackdropSource(backdrop: VetroBackdropState): Modifier =
    if (backdrop.live) this then BackdropSourceElement(backdrop) else this

private data class BackdropSourceElement(val backdrop: VetroBackdropState) : ModifierNodeElement<BackdropSourceNode>() {
    override fun create() = BackdropSourceNode(backdrop)
    override fun update(node: BackdropSourceNode) = node.follow(backdrop)
}

private class BackdropSourceNode(private var backdrop: VetroBackdropState) :
    Modifier.Node(), DrawModifierNode, GlobalPositionAwareModifierNode {
    private var layer: GraphicsLayer? = null

    fun follow(next: VetroBackdropState) {
        if (next === backdrop) return
        if (backdrop.layer === layer) backdrop.layer = null
        backdrop = next
        next.layer = layer
        invalidateDraw()
    }

    override fun onAttach() {
        layer = requireGraphicsContext().createGraphicsLayer()
        backdrop.layer = layer
    }

    override fun onDetach() {
        if (backdrop.layer === layer) backdrop.layer = null
        layer?.let { requireGraphicsContext().releaseGraphicsLayer(it) }
        layer = null
    }

    override fun onGloballyPositioned(coordinates: LayoutCoordinates) { backdrop.origin = coordinates.positionInRoot() }

    override fun ContentDrawScope.draw() {
        val target = layer ?: return drawContent()
        target.record { this@draw.drawContent() }
        drawLayer(target)
        Snapshot.withoutReadObservation { backdrop.drawn++ }
    }
}

private data class BackdropBlurElement(
    val backdrop: VetroBackdropState, val shape: Shape, val frost: Frost,
) : ModifierNodeElement<BackdropBlurNode>() {
    override fun create() = BackdropBlurNode(backdrop, shape, frost)
    override fun update(node: BackdropBlurNode) {
        node.backdrop = backdrop; node.shape = shape; node.frost = frost
        node.invalidateDraw()
    }
}

/** What the source drew under this surface, out of focus and a little more vivid. */
private class BackdropBlurNode(var backdrop: VetroBackdropState, var shape: Shape, var frost: Frost) :
    Modifier.Node(), DrawModifierNode, GlobalPositionAwareModifierNode {
    private var layer: GraphicsLayer? = null
    private var place by mutableStateOf(Offset.Zero)

    override fun onAttach() { layer = requireGraphicsContext().createGraphicsLayer() }

    override fun onDetach() {
        layer?.let { requireGraphicsContext().releaseGraphicsLayer(it) }
        layer = null
    }

    override fun onGloballyPositioned(coordinates: LayoutCoordinates) { place = coordinates.positionInRoot() }

    override fun ContentDrawScope.draw() {
        backdrop.drawn
        val source = backdrop.layer
        val pane = layer
        if (source != null && pane != null && size.width >= 1f && size.height >= 1f) {
            val radius = frost.blur.toPx()
            val at = backdrop.origin - place
            // A wider piece than the surface itself, so that its edges blur like its middle, but nothing from outside the source.
            val piece = Rect(Offset.Zero, size).inflate(radius * 2f)
                .intersect(Rect(at, Size(source.size.width.toFloat(), source.size.height.toFloat())))
            if (piece.width >= 1f && piece.height >= 1f) {
                pane.renderEffect = BlurEffect(radius, radius, TileMode.Clamp)
                pane.colorFilter = vivid(frost.saturation, frost.contrast)
                pane.record(size = IntSize(piece.width.roundToInt(), piece.height.roundToInt())) {
                    translate(at.x - piece.left, at.y - piece.top) { drawLayer(source) }
                }
                val path = Path().apply { addOutline(shape.createOutline(size, layoutDirection, this@draw)) }
                clipPath(path) { translate(piece.left, piece.top) { drawLayer(pane) } }
            }
        }
        drawContent()
    }
}

/** Saturation first, then contrast around the middle grey. */
private fun vivid(saturation: Float, contrast: Float): ColorFilter {
    val matrix = ColorMatrix().apply { setToSaturation(saturation) }
    for (row in 0..2) {
        for (column in 0..2) matrix[row, column] *= contrast
        matrix[row, 4] = 127.5f * (1f - contrast)
    }
    return ColorFilter.colorMatrix(matrix)
}

@Immutable
private data class DesktopGlassSpec(
    val tint: Color,
    val noiseAlpha: Float,
    val rim: Color,
    val highlightTop: Color,
    val highlightBottom: Color,
    val shadowElevation: Dp,
    val shadowAmbient: Color,
    val shadowSpot: Color,
)

private fun desktopSpecFor(kind: GlassSurfaceKind, isDark: Boolean): DesktopGlassSpec = when (kind) {
    GlassSurfaceKind.Dock -> if (isDark) {
        DesktopGlassSpec(
            tint = Color(0xCC16181C),
            noiseAlpha = 0.020f,
            rim = Color.White.copy(alpha = 0.16f),
            highlightTop = Color.White.copy(alpha = 0.14f),
            highlightBottom = Color.White.copy(alpha = 0.04f),
            shadowElevation = 18.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.30f),
            shadowSpot = Color.Black.copy(alpha = 0.24f),
        )
    } else {
        DesktopGlassSpec(
            tint = Color(0xCCFAF8F5),
            noiseAlpha = 0.014f,
            rim = Color.White.copy(alpha = 0.90f),
            highlightTop = Color.White.copy(alpha = 0.78f),
            highlightBottom = Color.White.copy(alpha = 0.24f),
            shadowElevation = 14.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.10f),
            shadowSpot = Color.Black.copy(alpha = 0.08f),
        )
    }

    GlassSurfaceKind.Sidebar -> if (isDark) {
        DesktopGlassSpec(
            tint = Color(0xBF181A1F),
            noiseAlpha = 0.018f,
            rim = Color.White.copy(alpha = 0.14f),
            highlightTop = Color.White.copy(alpha = 0.10f),
            highlightBottom = Color.White.copy(alpha = 0.03f),
            shadowElevation = 12.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.24f),
            shadowSpot = Color.Black.copy(alpha = 0.18f),
        )
    } else {
        DesktopGlassSpec(
            tint = Color(0xD4FAF8F5),
            noiseAlpha = 0.014f,
            rim = Color(0x1F000000),
            highlightTop = Color.White.copy(alpha = 0.75f),
            highlightBottom = Color.White.copy(alpha = 0.20f),
            shadowElevation = 10.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.08f),
            shadowSpot = Color.Black.copy(alpha = 0.06f),
        )
    }

    GlassSurfaceKind.Notification -> if (isDark) {
        DesktopGlassSpec(
            tint = Color(0xDB17191E),
            noiseAlpha = 0.022f,
            rim = Color.White.copy(alpha = 0.17f),
            highlightTop = Color.White.copy(alpha = 0.14f),
            highlightBottom = Color.White.copy(alpha = 0.04f),
            shadowElevation = 16.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.28f),
            shadowSpot = Color.Black.copy(alpha = 0.22f),
        )
    } else {
        DesktopGlassSpec(
            tint = Color(0xE0FFFFFF),
            noiseAlpha = 0.016f,
            rim = Color.White.copy(alpha = 0.88f),
            highlightTop = Color.White.copy(alpha = 0.80f),
            highlightBottom = Color.White.copy(alpha = 0.25f),
            shadowElevation = 14.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.11f),
            shadowSpot = Color.Black.copy(alpha = 0.09f),
        )
    }

    GlassSurfaceKind.Thick -> if (isDark) {
        DesktopGlassSpec(
            tint = Color(0xEA181A1F),
            noiseAlpha = 0.020f,
            rim = Color.White.copy(alpha = 0.18f),
            highlightTop = Color.White.copy(alpha = 0.12f),
            highlightBottom = Color.White.copy(alpha = 0.04f),
            shadowElevation = 24.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.36f),
            shadowSpot = Color.Black.copy(alpha = 0.28f),
        )
    } else {
        DesktopGlassSpec(
            tint = Color(0xEEFCFBF9),
            noiseAlpha = 0.014f,
            rim = Color(0x22000000),
            highlightTop = Color.White.copy(alpha = 0.85f),
            highlightBottom = Color.White.copy(alpha = 0.30f),
            shadowElevation = 20.dp,
            shadowAmbient = Color.Black.copy(alpha = 0.14f),
            shadowSpot = Color.Black.copy(alpha = 0.10f),
        )
    }
}

@Composable
actual fun Modifier.vetroFrostedGlass(
    backdrop: VetroBackdropState,
    shape: Shape,
    kind: GlassSurfaceKind,
    isDark: Boolean,
): Modifier {
    if (isNext) return liveGlass(shape, kind) { pane, frost -> this then BackdropBlurElement(backdrop, pane, frost) }
    val spec = remember(kind, isDark) { desktopSpecFor(kind, isDark) }
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val noiseBrush = rememberDesktopNoiseBrush()
    val highlightBrush = remember(spec) {
        Brush.verticalGradient(
            0f to spec.highlightTop,
            0.35f to Color.Transparent,
            1f to spec.highlightBottom,
        )
    }

    return this
        .shadow(
            elevation = spec.shadowElevation,
            shape = shape,
            clip = false,
            ambientColor = spec.shadowAmbient,
            spotColor = spec.shadowSpot,
        )
        .clip(shape)
        .background(spec.tint, shape)
        .drawWithContent {
            drawContent()
            // Subtle fixed-seed monochrome micro-grain (1.4% - 2.2%)
            if (spec.noiseAlpha > 0f) {
                drawRect(brush = noiseBrush, alpha = spec.noiseAlpha)
            }
        }
        .border(hairline, highlightBrush, shape)
        .border(hairline, spec.rim, shape)
}

@Composable
private fun rememberDesktopNoiseBrush(): ShaderBrush = remember {
    ShaderBrush(
        ImageShader(
            image = DesktopNoiseTile,
            tileModeX = TileMode.Repeated,
            tileModeY = TileMode.Repeated,
        ),
    )
}

private val DesktopNoiseTile: ImageBitmap by lazy {
    val size = 128
    val random = Random(0x5E7B0)
    val img = BufferedImage(size, size, BufferedImage.TYPE_INT_ARGB)
    val pixels = IntArray(size * size) {
        val v = 128 + random.nextInt(-64, 64)
        (0xFF shl 24) or (v shl 16) or (v shl 8) or v
    }
    img.setRGB(0, 0, size, size, pixels, 0, size)
    img.toComposeImageBitmap()
}
