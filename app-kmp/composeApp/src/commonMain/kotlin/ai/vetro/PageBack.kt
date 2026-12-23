package ai.vetro

@androidx.compose.runtime.Composable
internal expect fun PageBack(enabled: Boolean, back: () -> Unit)

/**
 * Back that follows the finger (Android's predictive back). While the gesture is held [drag] receives how
 * far it has come, 0..1; then exactly one of [back] or [cancel] follows. Desktop has no such gesture.
 */
@androidx.compose.runtime.Composable
internal expect fun PageBackGesture(enabled: Boolean, drag: suspend (Float) -> Unit, cancel: () -> Unit, back: () -> Unit)
