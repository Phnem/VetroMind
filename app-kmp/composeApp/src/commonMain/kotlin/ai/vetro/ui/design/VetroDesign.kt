package ai.vetro.ui.design

import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * The look of the app, chosen in Settings. [Classic] is the default: every helper of this package then calls
 * the original code with the original numbers, so switching back restores the old look exactly.
 */
enum class VetroDesign { Classic, Next }

val LocalVetroDesign = staticCompositionLocalOf { VetroDesign.Classic }

internal val isNext: Boolean
    @Composable @ReadOnlyComposable get() = LocalVetroDesign.current == VetroDesign.Next
