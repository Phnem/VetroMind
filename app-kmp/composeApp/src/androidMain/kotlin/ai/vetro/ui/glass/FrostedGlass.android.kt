package ai.vetro.ui.glass

import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.frost
import ai.vetro.ui.design.frostShadow
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.liveGlass
import ai.vetro.ui.design.pane
import android.graphics.Bitmap
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.kyant.backdrop.backdrops.LayerBackdrop
import com.kyant.backdrop.backdrops.layerBackdrop
import com.kyant.backdrop.backdrops.rememberLayerBackdrop
import com.kyant.backdrop.drawBackdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.colorControls
import com.kyant.backdrop.highlight.Highlight
import com.kyant.backdrop.shadow.Shadow
import kotlin.random.Random

@Stable
actual class VetroBackdropState(internal val inner: LayerBackdrop)

@Composable
actual fun rememberVetroBackdrop(): VetroBackdropState {
    val backdrop = rememberLayerBackdrop()
    return remember(backdrop) { VetroBackdropState(backdrop) }
}

actual fun Modifier.vetroBackdropSource(backdrop: VetroBackdropState): Modifier =
    this.layerBackdrop(backdrop.inner)

@Immutable
private data class AndroidFrostedMaterial(
    val blur: Dp,
    val saturation: Float,
    val contrast: Float,
    val tint: Color,
    val noiseAlpha: Float,
    val rim: Color,
    val highlight: Highlight?,
    val shadow: Shadow?,
    val fallbackFill: Color,
)

private fun materialFor(kind: GlassSurfaceKind, isDark: Boolean): AndroidFrostedMaterial = when (kind) {
    GlassSurfaceKind.Dock -> if (isDark) {
        AndroidFrostedMaterial(
            blur = 20.dp, saturation = 1.20f, contrast = 1.06f,
            tint = Color(0xFF141414).copy(alpha = 0.48f),
            noiseAlpha = 0.020f,
            rim = Color.White.copy(alpha = 0.14f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.55f),
            shadow = Shadow(radius = 30.dp, color = Color.Black.copy(alpha = 0.26f)),
            fallbackFill = Color(0xEB1A1C20),
        )
    } else {
        AndroidFrostedMaterial(
            blur = 20.dp, saturation = 1.18f, contrast = 1.05f,
            tint = Color.White.copy(alpha = 0.54f),
            noiseAlpha = 0.014f,
            rim = Color.White.copy(alpha = 0.90f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.75f),
            shadow = Shadow(radius = 28.dp, color = Color.Black.copy(alpha = 0.14f)),
            fallbackFill = Color(0xF2F7F5F2),
        )
    }

    GlassSurfaceKind.Notification -> if (isDark) {
        AndroidFrostedMaterial(
            blur = 24.dp, saturation = 1.18f, contrast = 1.05f,
            tint = Color(0xFF121212).copy(alpha = 0.62f),
            noiseAlpha = 0.022f,
            rim = Color.White.copy(alpha = 0.16f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.50f),
            shadow = Shadow(radius = 28.dp, color = Color.Black.copy(alpha = 0.22f)),
            fallbackFill = Color(0xF01C1D21),
        )
    } else {
        AndroidFrostedMaterial(
            blur = 24.dp, saturation = 1.16f, contrast = 1.04f,
            tint = Color.White.copy(alpha = 0.66f),
            noiseAlpha = 0.016f,
            rim = Color.White.copy(alpha = 0.85f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.70f),
            shadow = Shadow(radius = 26.dp, color = Color.Black.copy(alpha = 0.12f)),
            fallbackFill = Color(0xF5FFFFFF),
        )
    }

    GlassSurfaceKind.Sidebar -> if (isDark) {
        AndroidFrostedMaterial(
            blur = 22.dp, saturation = 1.16f, contrast = 1.04f,
            tint = Color(0xFF16171B).copy(alpha = 0.62f),
            noiseAlpha = 0.018f,
            rim = Color.White.copy(alpha = 0.15f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.45f),
            shadow = Shadow(radius = 24.dp, color = Color.Black.copy(alpha = 0.20f)),
            fallbackFill = Color(0xEB1A1C20),
        )
    } else {
        AndroidFrostedMaterial(
            blur = 22.dp, saturation = 1.15f, contrast = 1.04f,
            tint = Color(0xFFFAF8F5).copy(alpha = 0.68f),
            noiseAlpha = 0.014f,
            rim = Color.White.copy(alpha = 0.88f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.65f),
            shadow = Shadow(radius = 22.dp, color = Color.Black.copy(alpha = 0.10f)),
            fallbackFill = Color(0xF2FAF8F5),
        )
    }

    GlassSurfaceKind.Thick -> if (isDark) {
        AndroidFrostedMaterial(
            blur = 26.dp, saturation = 1.15f, contrast = 1.04f,
            tint = Color(0xFF15161A).copy(alpha = 0.76f),
            noiseAlpha = 0.020f,
            rim = Color.White.copy(alpha = 0.18f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.48f),
            shadow = Shadow(radius = 32.dp, color = Color.Black.copy(alpha = 0.28f)),
            fallbackFill = Color(0xF51A1C20),
        )
    } else {
        AndroidFrostedMaterial(
            blur = 26.dp, saturation = 1.14f, contrast = 1.03f,
            tint = Color(0xFFFCFBF9).copy(alpha = 0.80f),
            noiseAlpha = 0.014f,
            rim = Color.White.copy(alpha = 0.92f),
            highlight = Highlight(width = 0.75.dp, alpha = 0.70f),
            shadow = Shadow(radius = 28.dp, color = Color.Black.copy(alpha = 0.14f)),
            fallbackFill = Color(0xFAFFFFFF),
        )
    }
}

private val SystemBlurAvailable: Boolean
    get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

@Composable
actual fun Modifier.vetroFrostedGlass(
    backdrop: VetroBackdropState,
    shape: Shape,
    kind: GlassSurfaceKind,
    isDark: Boolean,
): Modifier {
    if (isNext) {
        // Without the system's blur the surface shows the landscape out of focus instead, which needs none.
        if (!SystemBlurAvailable) return this.frostShadow(shape, LocalDesignTones.current.frost(kind).shadows).pane(shape)
        return liveGlass(shape, kind) { pane, frost ->
            val radius = with(LocalDensity.current) { frost.blur.toPx() }
            then(remember(backdrop, pane, frost, radius) {
                Modifier.drawBackdrop(
                    backdrop = backdrop.inner,
                    shape = { pane },
                    effects = {
                        colorControls(contrast = frost.contrast, saturation = frost.saturation)
                        blur(radius)
                    },
                    highlight = null,
                    shadow = null,
                )
            })
        }
    }
    val material = remember(kind, isDark) { materialFor(kind, isDark) }
    val density = LocalDensity.current
    val blurPx = with(density) { material.blur.toPx() }
    val hairline = with(density) { 1f.toDp() }
    val noiseBrush = rememberAndroidNoiseBrush()

    val body = remember(backdrop, shape, material, blurPx, noiseBrush) {
        if (SystemBlurAvailable) {
            Modifier.drawBackdrop(
                backdrop = backdrop.inner,
                shape = { shape },
                effects = {
                    blur(blurPx)
                    colorControls(
                        contrast = material.contrast,
                        saturation = material.saturation,
                    )
                },
                highlight = { material.highlight },
                shadow = { material.shadow },
                onDrawSurface = { drawRect(material.tint) },
                onDrawFront = { drawAndroidNoise(noiseBrush, material.noiseAlpha) },
            )
        } else {
            Modifier
                .background(material.fallbackFill, shape)
                .drawWithContent {
                    drawContent()
                    drawAndroidNoise(noiseBrush, material.noiseAlpha)
                }
        }
    }

    return this
        .then(body)
        .border(hairline, material.rim, shape)
}

private fun DrawScope.drawAndroidNoise(noiseBrush: ShaderBrush, alpha: Float) {
    if (alpha > 0f) drawRect(brush = noiseBrush, alpha = alpha)
}

@Composable
private fun rememberAndroidNoiseBrush(): ShaderBrush = remember {
    ShaderBrush(
        ImageShader(
            image = AndroidNoiseTile,
            tileModeX = TileMode.Repeated,
            tileModeY = TileMode.Repeated,
        ),
    )
}

private val AndroidNoiseTile: ImageBitmap by lazy {
    val size = 128
    val random = Random(0x5E7B0)
    val pixels = IntArray(size * size) {
        val v = 128 + random.nextInt(-64, 64)
        (0xFF shl 24) or (v shl 16) or (v shl 8) or v
    }
    val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
    bitmap.setPixels(pixels, 0, size, 0, 0, size, size)
    bitmap.asImageBitmap()
}
