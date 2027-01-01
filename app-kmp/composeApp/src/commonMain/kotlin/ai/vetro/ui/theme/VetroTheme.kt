package ai.vetro.ui.theme

import ai.vetro.ui.design.LandscapeCanvas
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.LocalScenery
import ai.vetro.ui.design.LocalSceneryControl
import ai.vetro.ui.design.LocalVetroDesign
import ai.vetro.ui.design.NextShapes
import ai.vetro.ui.design.NextTypography
import ai.vetro.ui.design.VetroDesign
import ai.vetro.ui.design.designColors
import ai.vetro.ui.design.designTones
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.rememberTouchPhysics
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
 * - Palette & atmospheric backdrop from Vetro Fixik (charcoal dark / cool white light + Vetro Azure accent).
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
    val card: Color = if (isDark) Color.White.copy(.072f) else Color.White.copy(.61f),
    val control: Color = if (isDark) Color(0x14FFFFFF) else Color(0x0F000000),
    /** Menus open over cards, so they never share a card's tone. */
    val menu: Color = if (isDark) Color(0xFF2B2D34) else Color.White,
)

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
    val Track = 28.dp
    val Row = 24.dp
    val Control = 28.dp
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
    canvas = Color(0xFF0D0E10),
    surface = Color(0xFF151619),
    surfaceRaised = Color(0xFF1E2025),
    surfaceElevated = Color(0xFF17181C),
    field = Color(0x14FFFFFF),
    bubbleUser = Color(0xFF2B2C30),
    bubbleAssistant = Color(0x13FFFFFF),
    textPrimary = Color(0xF5FFFFFF),
    textSecondary = Color(0xA6FFFFFF),
    textMuted = Color(0x80FFFFFF),
    textQuaternary = Color(0x4DFFFFFF),
    accent = Color(0xFFFFFFFF),
    accentHover = Color(0xFFE6E6EA),
    accentPressed = Color(0xFFD0D0D6),
    accentDecorative = Color(0xFF80C0E9),
    accentText = Color(0xFF80C0E9),
    accentSoft = Color(0x2680C0E9),
    textOnAccent = Color(0xFF111214),
    actionFill = Color(0xFFFFFFFF),
    onActionFill = Color(0xFF111214),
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
    canvas = Color(0xFFFFFFFF),
    surface = Color(0xFFF7F7F8),
    surfaceRaised = Color(0xFFEEEEF0),
    surfaceElevated = Color(0xFFFFFFFF),
    field = Color(0x0D000000),
    bubbleUser = Color(0xFFECECEE),
    bubbleAssistant = Color(0xE8FFFFFF),
    textPrimary = Color(0xFF141416),
    textSecondary = Color(0xA6141416),
    textMuted = Color(0x8C141416),
    textQuaternary = Color(0x4D141416),
    accent = Color(0xFF141416),
    accentHover = Color(0xFF2A2A2E),
    accentPressed = Color(0xFF000000),
    accentDecorative = Color(0xFF00638E),
    accentText = Color(0xFF00638E),
    accentSoft = Color(0x1400638E),
    textOnAccent = Color(0xFFFFFFFF),
    actionFill = Color(0xFF141416),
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

/** Background of the desktop workspace from top to bottom. The system title bar continues the first tone. */
internal fun workspaceTones(dark: Boolean): List<Color> =
    if (dark) listOf(Color(0xFF162840), Color(0xFF121B27), Color(0xFF0F141C))
    else listOf(Color(0xFFD7EAF8), Color(0xFFEAF0F7), Color(0xFFF4F6FA))

/** Lets a platform that has its own window frame paint it in the colours of the theme. */
internal val LocalWindowFrame = staticCompositionLocalOf<(dark: Boolean, top: Color) -> Unit> { { _, _ -> } }

@Composable
fun VetroTheme(
    darkTheme: Boolean = true,
    design: VetroDesign = VetroDesign.Classic,
    content: @Composable () -> Unit,
) {
    val next = design == VetroDesign.Next
    val tones = designTones(darkTheme)
    val paintFrame = LocalWindowFrame.current
    val frame = if (next) tones.frame else workspaceTones(darkTheme).first()
    androidx.compose.runtime.LaunchedEffect(darkTheme, paintFrame, frame) { paintFrame(darkTheme, frame) }
    val target = if (next) designColors(darkTheme) else if (darkTheme) VetroDarkColors else VetroLightColors
    @Composable fun shade(value: Color) = androidx.compose.animation.animateColorAsState(
        value, ai.vetro.ui.motion.MotionTokens.springSurface(), label = "theme").value
    val colors = target.copy(
        canvas = shade(target.canvas), surface = shade(target.surface), surfaceRaised = shade(target.surfaceRaised),
        textPrimary = shade(target.textPrimary), textSecondary = shade(target.textSecondary),
        textMuted = shade(target.textMuted), accent = shade(target.accent), textOnAccent = shade(target.textOnAccent),
        field = shade(target.field), inset = shade(target.inset), segmentSelected = shade(target.segmentSelected),
    )
    val m3Scheme = if (darkTheme) {
        darkColorScheme(
            primary = colors.accent,
            onPrimary = colors.textOnAccent,
            secondary = colors.accentText,
            onSecondary = colors.textOnAccent,
            primaryContainer = colors.actionFill, onPrimaryContainer = colors.onActionFill,
            secondaryContainer = colors.fillSelected, onSecondaryContainer = colors.textPrimary,
            tertiary = colors.accentText, onTertiary = colors.textOnAccent,
            tertiaryContainer = colors.inset, onTertiaryContainer = colors.textPrimary,
            surfaceTint = colors.accentText, inversePrimary = colors.textOnAccent,
            surfaceContainer = colors.surfaceRaised, surfaceContainerHigh = colors.surfaceRaised,
            surfaceContainerLow = colors.surface, surfaceContainerLowest = colors.canvas,
            surfaceContainerHighest = colors.field,
            inverseSurface = colors.textPrimary, inverseOnSurface = colors.canvas,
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
            onSecondary = colors.textOnAccent,
            primaryContainer = colors.actionFill, onPrimaryContainer = colors.onActionFill,
            secondaryContainer = colors.fillSelected, onSecondaryContainer = colors.textPrimary,
            tertiary = colors.accentText, onTertiary = colors.textOnAccent,
            tertiaryContainer = colors.inset, onTertiaryContainer = colors.textPrimary,
            surfaceTint = colors.accentText, inversePrimary = colors.textOnAccent,
            surfaceContainer = colors.surfaceRaised, surfaceContainerHigh = colors.surfaceRaised,
            surfaceContainerLow = colors.surface, surfaceContainerLowest = colors.canvas,
            surfaceContainerHighest = colors.field,
            inverseSurface = colors.textPrimary, inverseOnSurface = colors.canvas,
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

    val typography = if (next) NextTypography else Typography(
        headlineMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 22.sp, lineHeight = 28.sp),
        titleLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 20.sp, lineHeight = 28.sp),
        titleMedium = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 15.sp, lineHeight = 20.sp),
        bodyLarge = TextStyle(fontWeight = FontWeight.Normal, fontSize = 14.sp, lineHeight = 20.sp),
        bodyMedium = TextStyle(fontWeight = FontWeight.Normal, fontSize = 13.sp, lineHeight = 18.sp),
        labelLarge = TextStyle(fontWeight = FontWeight.SemiBold, fontSize = 13.sp, lineHeight = 18.sp),
        labelMedium = TextStyle(fontWeight = FontWeight.Medium, fontSize = 12.sp, lineHeight = 16.sp),
        labelSmall = TextStyle(fontWeight = FontWeight.Medium, fontSize = 11.sp, lineHeight = 14.sp),
    )

    val shapes = if (next) NextShapes else Shapes(
        extraSmall = RoundedCornerShape(24.dp),
        small = RoundedCornerShape(50),
        medium = RoundedCornerShape(VetroRadii.Object),
        large = RoundedCornerShape(VetroRadii.CardOuter),
    )

    CompositionLocalProvider(LocalVetroColors provides colors, androidx.compose.material3.LocalContentColor provides colors.textPrimary,
        LocalVetroDesign provides design, LocalDesignTones provides tones) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = typography,
            shapes = shapes,
        ) {
            // The same tree in both designs, so that switching keeps the state of every screen: the classic list is empty.
            CompositionLocalProvider(*rememberTouchPhysics(next), content = content)
        }
    }
}

/** Shared with the animated language and theme picker. */
internal object VetroSky {
    val Dark = Color(0x88194791)
    val Light = Color(0xBFDCECF9)
    val Slate = Color(0x553E7593)
    val Mist = Color(0x66EAF3FC)
}

@Composable
fun VetroAtmosphericCanvas(
    modifier: Modifier = Modifier,
    /** New design only: false leaves the landscape to a canvas further inside, which glass can look through. */
    scenic: Boolean = true,
    content: @Composable BoxScope.() -> Unit,
) {
    val colors = LocalVetroColors.current
    val next = isNext
    // One window has one landscape: a canvas inside another one only holds its content.
    val around = LocalScenery.current
    val own = LocalSceneryControl.current.takeIf { next && scenic && around == null }
    Box(modifier = modifier.fillMaxSize().background(if (around != null) Color.Transparent else colors.canvas)) {
        if (next) own?.let { LandscapeCanvas(it, Modifier.fillMaxSize()) }
        else Canvas(modifier = Modifier.fillMaxSize()) {
            val w = size.width
            val h = size.height
            if (w <= 0f || h <= 0f) return@Canvas

            if (colors.isDark) {
                // Cobalt sky from the connection screen
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(VetroSky.Dark, Color(0x36254075), Color.Transparent),
                        center = Offset(w * 0.36f, -h * 0.04f),
                        radius = maxOf(w, h) * 0.62f,
                    )
                )
                // Cool slate subtle corner balance
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(VetroSky.Slate, Color.Transparent),
                        center = Offset(w * 0.90f, h * 0.14f),
                        radius = maxOf(w, h) * 0.50f,
                    )
                )
            } else {
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(VetroSky.Light, VetroSky.Mist, Color.Transparent),
                        center = Offset(w * 0.48f, -h * 0.04f),
                        radius = maxOf(w, h) * 0.58f,
                    )
                )
                // Subtle cool mist lower-left
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0x55E5EAF5), Color.Transparent),
                        center = Offset(w * 0.05f, h * 0.96f),
                        radius = maxOf(w, h) * 0.45f,
                    )
                )
            }
        }
        CompositionLocalProvider(LocalScenery provides (around ?: own)) { content() }
    }
}
