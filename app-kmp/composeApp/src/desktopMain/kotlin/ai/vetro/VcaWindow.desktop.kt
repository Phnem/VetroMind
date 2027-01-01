package ai.vetro

import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.WindowPosition
import androidx.compose.ui.window.rememberWindowState

@Composable
internal actual fun VcaWindow(title: String, onClose: () -> Unit, content: @Composable () -> Unit) {
    val state = rememberWindowState(size = DpSize(520.dp, 700.dp), position = WindowPosition(androidx.compose.ui.Alignment.Center))
    Window(onCloseRequest = onClose, state = state, title = title) { content() }
}
