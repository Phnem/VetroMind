package ai.vetro.ui.glass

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
actual class VetroBackdropState

@Composable
actual fun rememberVetroBackdrop(): VetroBackdropState = remember { VetroBackdropState() }

actual fun Modifier.vetroBackdropSource(backdrop: VetroBackdropState): Modifier = this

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
