package ai.vetro

import androidx.compose.runtime.Composable

/** The narration screen in a window of its own; where there are no windows, over the whole screen. */
@Composable
internal expect fun VcaWindow(title: String, onClose: () -> Unit, content: @Composable () -> Unit)
