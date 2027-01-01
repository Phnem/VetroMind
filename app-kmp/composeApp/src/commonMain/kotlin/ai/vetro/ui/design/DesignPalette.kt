package ai.vetro.ui.design

import androidx.compose.runtime.Composable
import ai.vetro.ui.theme.VetroColors
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color

/** One base colour as ten steps, `scale[10]`..`scale[100]`; step 100 is the base colour itself. */
@Immutable
class ToneScale(private vararg val steps: Int) {
    init { require(steps.size == 10) }
    operator fun get(percent: Int): Color {
        require(percent in 10..100 && percent % 10 == 0)
        return Color(0xFF000000.toInt() or steps[percent / 10 - 1])
    }
}

/**
 * The palette of the new design: three colours measured on Levitan's "Above Eternal Peace" (1894), ten steps each.
 * - Main is the storm sky, the largest area (#828C9E), darkened along its own hue until text on it is readable.
 * - Accent is the light in the chapel window, the brightest small detail (#B18839).
 * - Text is the darkest foliage (#1F211A).
 * Steps are mixed with the paper tone [ground] in OKLab. The night theme mirrors the scales, the roles stay.
 */
@Immutable
class DesignTones(
    val isDark: Boolean,
    val ground: Color,
    val main: ToneScale,
    val accent: ToneScale,
    val text: ToneScale,
) {
    /** Main 10: the page. */
    val page get() = main[10]
    /** Main 20: cards, panels and idle blocks. */
    val panel get() = main[20]
    /** Main 40: whatever is active or selected. */
    val active get() = main[40]
    /** Main 100: the one primary action of a screen, and nothing else. */
    val action get() = main[100]
    val onAction get() = ground
    /** Text 100: headings and key content. */
    val ink get() = text[100]
    /** Text 70: captions and secondary text. */
    val inkSoft get() = text[70]
    /** Accent: statuses, badges and small markers only. */
    val signal get() = accent[100]
    /** Main 20 as glass: the landscape shows through, text on it still has more than 4.5:1. */
    val pane get() = main[20].copy(alpha = .70f)
    /** An idle block that may lie on the page, on a panel or on glass. */
    val idle get() = main[50].copy(alpha = if (isDark) .30f else .20f)
    val hairline get() = text[100].copy(alpha = if (isDark) .14f else .10f)
    /** The frame of a desktop window goes on where the sky ends. */
    val frame get() = if (isDark) main[10] else main[20]
}

val DayTones = DesignTones(
    isDark = false,
    ground = Color(0xFFFBFCFD),
    main = ToneScale(0xEEF0F3, 0xDDE0E6, 0xCACFD8, 0xB6BDC9, 0xA2AAB9, 0x8E97A9, 0x798498, 0x647188, 0x505E77, 0x3B4B66),
    accent = ToneScale(0xF3F1EE, 0xE8E3DA, 0xDCD4C5, 0xD0C4AE, 0xC3B397, 0xB6A17F, 0xA89066, 0x9A7E4C, 0x8C6C2F, 0x7D5903),
    text = ToneScale(0xCACBCA, 0xACAEAC, 0x949592, 0x7E807C, 0x6B6D68, 0x595B56, 0x494B45, 0x3A3C35, 0x2C2E27, 0x1F211A),
)

val NightTones = DesignTones(
    isDark = true,
    ground = Color(0xFF080B10),
    main = ToneScale(0x11141B, 0x1C2129, 0x2A2F3A, 0x39404D, 0x495261, 0x5C6678, 0x6F7B90, 0x8491AA, 0x99A9C4, 0xB0C2E1),
    accent = ToneScale(0x131416, 0x23211D, 0x352F25, 0x493F2E, 0x605136, 0x78643F, 0x937848, 0xAF8D52, 0xCCA45C, 0xEBBC65),
    text = ToneScale(0x2E3134, 0x484B4D, 0x606364, 0x777979, 0x8D8E8D, 0xA2A3A0, 0xB6B7B3, 0xCACAC5, 0xDEDED7, 0xF1F1E9),
)

fun designTones(dark: Boolean): DesignTones = if (dark) NightTones else DayTones

/** Meant for the new design only; the classic look never reads it. */
internal val LocalDesignTones = staticCompositionLocalOf { NightTones }

private val dayColors = DayTones.vetroColors()
private val nightColors = NightTones.vetroColors()

internal fun designColors(dark: Boolean): VetroColors = if (dark) nightColors else dayColors

/** A colour written down for the classic look, and what the new design has in its place. */
@Composable
internal fun Color.orNext(next: DesignTones.() -> Color): Color = if (isNext) LocalDesignTones.current.next() else this

/** The app's existing colour slots filled from the thirty tokens, so that screens keep reading the same names. */
private fun DesignTones.vetroColors(): VetroColors = VetroColors(
    isDark = isDark,
    canvas = page,
    surface = panel,
    surfaceRaised = panel,
    surfaceElevated = page,
    field = idle,
    bubbleUser = main[30],
    bubbleAssistant = Color.Transparent,
    textPrimary = ink,
    textSecondary = inkSoft,
    textMuted = inkSoft,
    textQuaternary = text[40],
    accent = action,
    accentHover = main[90],
    accentPressed = main[80],
    accentDecorative = main[80],
    // Words stay in the tone of text, whatever they say: on a selected block the main tone would be too pale.
    accentText = ink,
    accentSoft = active,
    textOnAccent = onAction,
    actionFill = action,
    onActionFill = onAction,
    fillHover = main[50].copy(alpha = .16f),
    fillPressed = main[50].copy(alpha = .30f),
    fillSelected = active,
    inset = idle,
    segmentSelected = active,
    rim = hairline,
    divider = hairline,
    separator = hairline,
    // By day the page behind a sheet sinks into the blue of the storm, not into grey.
    scrim = if (isDark) ground.copy(alpha = .60f) else main[100].copy(alpha = .38f),
    switchTrackOff = main[50].copy(alpha = .45f),
    switchTrackOn = main[80],
    successSurface = accent[20],
    onSuccess = signal,
    warningSurface = accent[30],
    onWarning = ink,
    dangerSurface = accent[40],
    onDanger = ink,
    danger = signal,
    dangerActionFill = action,
    onDangerAction = onAction,
    codeBackground = panel,
    codeKeyword = main[90],
    codeString = signal,
    codeNumber = signal,
    codeComment = text[60],
    codeType = main[90],
    codeFunction = ink,
    card = pane,
    control = idle,
    menu = panel,
)
