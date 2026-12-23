package ai.vetro

import androidx.compose.runtime.getValue

@androidx.compose.runtime.Composable
internal actual fun PageBack(enabled: Boolean, back: () -> Unit) = androidx.activity.compose.BackHandler(enabled && LocalPageActive.current, back)

@androidx.compose.runtime.Composable
internal actual fun PageBackGesture(enabled: Boolean, drag: suspend (Float) -> Unit, cancel: () -> Unit, back: () -> Unit) {
    val onDrag by androidx.compose.runtime.rememberUpdatedState(drag)
    val onCancel by androidx.compose.runtime.rememberUpdatedState(cancel)
    val onBack by androidx.compose.runtime.rememberUpdatedState(back)
    // With three-button navigation the flow is empty and this is an ordinary Back.
    androidx.activity.compose.PredictiveBackHandler(enabled && LocalPageActive.current) { events ->
        try {
            events.collect { onDrag(it.progress) }
            onBack()
        } catch (cancelled: kotlin.coroutines.cancellation.CancellationException) {
            onCancel()
            throw cancelled
        }
    }
}
