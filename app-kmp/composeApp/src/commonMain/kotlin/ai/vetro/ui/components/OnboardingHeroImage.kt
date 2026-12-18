package ai.vetro.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.ImageBitmap

@Composable
expect fun rememberOnboardingHeroBitmap(): ImageBitmap?

@Composable
internal expect fun heroFont(): androidx.compose.ui.text.font.FontFamily
