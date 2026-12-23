package ai.vetro

@androidx.compose.runtime.Composable
internal actual fun PageBack(enabled: Boolean, back: () -> Unit) = Unit

@androidx.compose.runtime.Composable
internal actual fun PageBackGesture(enabled: Boolean, drag: suspend (Float) -> Unit, cancel: () -> Unit, back: () -> Unit) = Unit
