package ai.vetro

@androidx.compose.runtime.Composable
internal actual fun PageBack(enabled: Boolean, back: () -> Unit) = androidx.activity.compose.BackHandler(enabled && LocalPageActive.current, back)
