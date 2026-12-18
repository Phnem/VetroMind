package ai.vetro.ui.theme

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Vetro Mind visual system:
 * - Palette & atmospheric backdrop from Vetro Fixik (calm charcoal dark / warm linen light + Vetro Azure accent).
 * - Geometry, concentricity, spacing grid (4dp), and motion tokens from Vetro Design Guidelines & Vetro Modules.
 */
@Immutable
data class VetroColors(
    val isDark: Boolean,
    // Ground & surfaces
    val canvas: Color,
    val surface: Color,
    val surfaceRaised: Color,
    val surfaceElevated: Color,
    val field: Color,
    // Chat bubbles (Vetro Fixik v5: calm neutral bubbles, user bubble slightly lighter)
    val bubbleUser: Color,
    val bubbleAssistant: Color,
    // Typography ink
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val textQuaternary: Color,
    // Vetro Fixik Azure accent
    val accent: Color,
    val accentHover: Color,
    val accentPressed: Color,
    val accentDecorative: Color,
    val accentText: Color,
    val accentSoft: Color,
    val textOnAccent: Color,
    val actionFill: Color,
    val onActionFill: Color,
    // Interactive fills (zero ripple waves)
    val fillHover: Color,
    val fillPressed: Color,
    val fillSelected: Color,
    val inset: Color,
    val segmentSelected: Color,
    // Structural lines & rims (1 physical px)
    val rim: Color,
    val divider: Color,
    val separator: Color,
    val scrim: Color,
    val switchTrackOff: Color,
    val switchTrackOn: Color,
    // Semantic feedback
    val successSurface: Color,
    val onSuccess: Color,
    val warningSurface: Color,
    val onWarning: Color,
    val dangerSurface: Color,
    val onDanger: Color,
    val danger: Color,
    val dangerActionFill: Color,
    val onDangerAction: Color,
    // Syntax highlighting (calm editorial tones)
    val codeBackground: Color,
    val codeKeyword: Color,
    val codeString: Color,
    val codeNumber: Color,
    val codeComment: Color,
    val codeType: Color,
    val codeFunction: Color,
) {
    val card: Color get() = if (isDark) Color(0xCC1E2025) else Color(0xE0FFFFFF)
    val control: Color get() = if (isDark) Color(0x14FFFFFF) else Color(0x0F000000)
}

/** Concentric radii following Vetro Collection & Vetro Fixik geometry (R_inner = R_outer - inset). */
object VetroRadii {
    val Sheet = 34.dp
    val DockCapsule = 29.dp
    val DockActivePill = 22.dp // 29 - 7
    val Composer = 24.dp
    val CardOuter = 24.dp
    val CardInner = 18.dp      // 24 - 6
    val Sidebar = 20.dp
    val Object = 18.dp
    val Menu = 16.dp
    val Choice = 16.dp
    val Track = 14.dp
    val Row = 12.dp
    val Control = 10.dp
    val Pill = 999.dp
}

object VetroStack {
    const val Base = 0f
    const val Title = 5f
    const val Dock = 10f
    const val FloatingButton = 15f
    const val Dropdown = 20f
    const val Popover = 30f
    const val Sheet = 40f
    const val Toast = 60f
}

val VetroDarkColors = VetroColors(
    isDark = true,
    canvas = Color(0xFF191B1F),
    surface = Color(0xFF1F2126),
    surfaceRaised = Color(0xFF272A30),
    surfaceElevated = Color(0xFF22242A),
    field = Color(0x14FFFFFF),
    bubbleUser = Color(0xFF333336),
    bubbleAssistant = Color(0xD91E1E20),
    textPrimary = Color(0xEBFFFFFF),
    textSecondary = Color(0xA6FFFFFF),
    textMuted = Color(0x80FFFFFF),
    textQuaternary = Color(0x4DFFFFFF),
    accent = Color(0xFF00638E),
    accentHover = Color(0xFF0A739F),
    accentPressed = Color(0xFF074D6F),
    accentDecorative = Color(0xFF0A739F),
    accentText = Color(0xFF80C0E9),
    accentSoft = Color(0x3300638E),
    textOnAccent = Color(0xFFFFFFFF),
    actionFill = Color(0xFF00638E),
    onActionFill = Color(0xFFFFFFFF),
    fillHover = Color(0x14FFFFFF),
    fillPressed = Color(0x1FFFFFFF),
    fillSelected = Color(0x1FFFFFFF),
    inset = Color(0x14FFFFFF),
    segmentSelected = Color(0x2EFFFFFF),
    rim = Color(0x29FFFFFF),
    divider = Color(0x1FFFFFFF),
    separator = Color(0x1FFFFFFF),
    scrim = Color(0x80000000),
    switchTrackOff = Color(0x33FFFFFF),
    switchTrackOn = Color(0xFF0A739F),
    successSurface = Color(0x2434D399),
    onSuccess = Color(0xFF86EFAC),
    warningSurface = Color(0x29F59E0B),
    onWarning = Color(0xFFFCD34D),
    dangerSurface = Color(0x2BE05252),
    onDanger = Color(0xFFFCA5A5),
    danger = Color(0xFFF87171),
    dangerActionFill = Color(0xFFC42B1C),
    onDangerAction = Color(0xFFFFFFFF),
    codeBackground = Color(0xFF131519),
    codeKeyword = Color(0xFF80C0E9),
    codeString = Color(0xFF9DE6B8),
    codeNumber = Color(0xFFF3C38F),
    codeComment = Color(0xFF8C929C),
    codeType = Color(0xFFA5D8FF),
    codeFunction = Color(0xFFFDE68A),
)

val VetroLightColors = VetroColors(
    isDark = false,
    canvas = Color(0xFFF3F0EC),
    surface = Color(0xFFFAF8F5),
    surfaceRaised = Color(0xFFEDE9E3),
    surfaceElevated = Color(0xFFFFFFFF),
    field = Color(0x0F000000),
    bubbleUser = Color(0xFFE4E0DB),
    bubbleAssistant = Color(0xD9FFFFFF),
    textPrimary = Color(0xFF141414),
    textSecondary = Color(0xA6141414),
    textMuted = Color(0x99141414),
    textQuaternary = Color(0x4D141414),
    accent = Color(0xFF00638E),
    accentHover = Color(0xFF005579),
    accentPressed = Color(0xFF074D6F),
    accentDecorative = Color(0xFF00638E),
    accentText = Color(0xFF00638E),
    accentSoft = Color(0x1A00638E),
    textOnAccent = Color(0xFFFFFFFF),
    actionFill = Color(0xFF00638E),
    onActionFill = Color(0xFFFFFFFF),
    fillHover = Color(0x0F000000),
    fillPressed = Color(0x1A000000),
    fillSelected = Color(0x14000000),
    inset = Color(0x0F000000),
    segmentSelected = Color(0xFFFFFFFF),
    rim = Color(0x1F000000),
    divider = Color(0x14000000),
    separator = Color(0x14000000),
    scrim = Color(0x33000000),
    switchTrackOff = Color(0x26000000),
    switchTrackOn = Color(0xFF00638E),
    successSurface = Color(0xFFE6F4EC),
    onSuccess = Color(0xFF155D30),
    warningSurface = Color(0xFFFFF3E0),
    onWarning = Color(0xFF8A4B08),
    dangerSurface = Color(0xFFFCEAE8),
    onDanger = Color(0xFFB3261E),
    danger = Color(0xFFC42B1C),
    dangerActionFill = Color(0xFFC42B1C),
    onDangerAction = Color(0xFFFFFFFF),
    codeBackground = Color(0xFFECE8E2),
    codeKeyword = Color(0xFF005579),
    codeString = Color(0xFF1B6B3A),
    codeNumber = Color(0xFF8F4700),
    codeComment = Color(0xFF706B65),
    codeType = Color(0xFF185699),
    codeFunction = Color(0xFF6B3E00),
)

val LocalVetroColors = staticCompositionLocalOf { VetroDarkColors }

@Composable
fun VetroTheme(
    darkTheme: Boolean = true,
    content: @Composable () -> Unit,
) {
    val colors = if (darkTheme) VetroDarkColors else VetroLightColors
    val m3Scheme = if (darkTheme) {
        darkColorScheme(
            primary = colors.accent,
            onPrimary = colors.textOnAccent,
            secondary = colors.accentText,
            background = colors.canvas,
            onBackground = colors.textPrimary,
            surface = colors.surface,
            onSurface = colors.textPrimary,
            surfaceVariant = colors.surfaceRaised,
            onSurfaceVariant = colors.textSecondary,
            outline = colors.rim,
            outlineVariant = colors.divider,
            error = colors.dangerActionFill,
            onError = colors.onDangerAction,
        )
    } else {
        lightColorScheme(
            primary = colors.accent,
            onPrimary = colors.textOnAccent,
            secondary = colors.accentText,
            background = colors.canvas,
            onBackground = colors.textPrimary,
            surface = colors.surface,
            onSurface = colors.textPrimary,
            surfaceVariant = colors.surfaceRaised,
            onSurfaceVariant = colors.textSecondary,
            outline = colors.rim,
            outlineVariant = colors.divider,
            error = colors.dangerActionFill,
            onError = colors.onDangerAction,
        )
    }

    val typography = Typography(
        headlineMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 22.sp, lineHeight = 28.sp),
        titleLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 20.sp, lineHeight = 28.sp),
        titleMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 15.sp, lineHeight = 20.sp),
        bodyLarge = TextStyle(fontWeight = FontWeight.Normal, fontSize = 14.sp, lineHeight = 20.sp),
        bodyMedium = TextStyle(fontWeight = FontWeight.Normal, fontSize = 13.sp, lineHeight = 18.sp),
        labelLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 13.sp, lineHeight = 18.sp),
        labelMedium = TextStyle(fontWeight = FontWeight.Medium, fontSize = 12.sp, lineHeight = 16.sp),
        labelSmall = TextStyle(fontWeight = FontWeight.Medium, fontSize = 11.sp, lineHeight = 14.sp),
    )

    val shapes = Shapes(
        small = RoundedCornerShape(VetroRadii.Control),
        medium = RoundedCornerShape(VetroRadii.Object),
        large = RoundedCornerShape(VetroRadii.CardOuter),
    )

    CompositionLocalProvider(LocalVetroColors provides colors) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = typography,
            shapes = shapes,
            content = content,
        )
    }
}

/**
 * Vetro Fixik atmospheric canvas:
 * Quiet charcoal (dark) or warm linen (light) ground with three restrained radial light pools
 * so frosted glass surfaces have real tonal nuance to diffuse.
 */
@Composable
fun VetroAtmosphericCanvas(
    modifier: Modifier = Modifier,
    content: @Composable BoxScope.() -> Unit,
) {
    val colors = LocalVetroColors.current
    Box(modifier = modifier.fillMaxSize().background(colors.canvas)) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val w = size.width
            val h = size.height
            if (w <= 0f || h <= 0f) return@Canvas

            if (colors.isDark) {
                // Cool slate top-left glow
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0x55283039), Color.Transparent),
                        center = Offset(w * 0.04f, h * 0.08f),
                        radius = maxOf(w, h) * 0.62f,
                    )
                )
                // Subtle warm ember upper-mid glow
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0x66553B31), Color(0x3048322C), Color.Transparent),
                        center = Offset(w * 0.30f, h * 0.05f),
                        radius = maxOf(w, h) * 0.50f,
                    )
                )
                // Restrained warm pool lower-right
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0x75B2765C), Color(0x3D6C5147), Color.Transparent),
                        center = Offset(w * 0.96f, h * 0.95f),
                        radius = maxOf(w, h) * 0.60f,
                    )
                )
            } else {
                // Cool soft mist top-left
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0xB8E1E4EE), Color.Transparent),
                        center = Offset(w * 0.05f, h * 0.02f),
                        radius = maxOf(w, h) * 0.60f,
                    )
                )
                // Petal-peach glow bottom-right
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0xCCF4CDAF), Color.Transparent),
                        center = Offset(w * 0.92f, h * 0.98f),
                        radius = maxOf(w, h) * 0.68f,
                    )
                )
                // Soft warm linen bottom-left
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0xB3F1D9C7), Color.Transparent),
                        center = Offset(w * 0.02f, h * 0.95f),
                        radius = maxOf(w, h) * 0.48f,
                    )
                )
            }
        }
        content()
    }
}
