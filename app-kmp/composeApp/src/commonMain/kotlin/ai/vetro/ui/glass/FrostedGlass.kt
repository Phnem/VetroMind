package ai.vetro.ui.glass

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape

enum class GlassSurfaceKind {
    /** Floating capsule dock, round buttons, dropdown popovers. */
    Dock,
    /** Floating notification plate or toast over content. */
    Notification,
    /** Desktop floating sidebar dock, composer dock, or inspector panel. */
    Sidebar,
    /** Modal dialogs / sheets requiring higher contrast for body text. */
    Thick,
}

@Stable
expect class VetroBackdropState

@Composable
expect fun rememberVetroBackdrop(): VetroBackdropState

/** Marks the scrolling / atmospheric content plane that glass surfaces diffuse. */
expect fun Modifier.vetroBackdropSource(backdrop: VetroBackdropState): Modifier

/**
 * Applies the 8-layer Vetro Frosted Glass material:
 * 1) Live backdrop capture, 2) Local blur, 3) Saturation + contrast boost,
 * 4) Neutral tint AFTER blur, 5) Fixed-seed monochrome micro-grain (1.4-2.2%),
 * 6) 1 physical-pixel hairline rim, 7) Top internal specular highlight,
 * 8) Broad low-alpha elevation shadow.
 */
@Composable
expect fun Modifier.vetroFrostedGlass(
    backdrop: VetroBackdropState,
    shape: Shape,
    kind: GlassSurfaceKind,
    isDark: Boolean,
): Modifier
