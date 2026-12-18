package ai.vetro

import ai.vetro.update.AppUpdateManager
import androidx.compose.runtime.*
import kotlinx.coroutines.runBlocking
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import java.awt.*
import java.awt.image.BufferedImage
import javax.swing.JOptionPane
import kotlinx.coroutines.launch

private fun trayIcon(open: () -> Unit, stop: () -> Unit, quit: () -> Unit): TrayIcon {
    val image = BufferedImage(64, 64, BufferedImage.TYPE_INT_ARGB)
    val g = image.createGraphics()
    g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
    g.color = Color(0x191B1F)
    g.fillRoundRect(0, 0, 64, 64, 18, 18)
    g.color = Color(0x00638E)
    g.stroke = BasicStroke(8f, BasicStroke.CAP_ROUND, BasicStroke.JOIN_ROUND)
    g.drawPolyline(intArrayOf(15, 32, 49), intArrayOf(16, 48, 16), 3)
    g.dispose()
    val menu = PopupMenu().apply {
        add(MenuItem("Vetro Mind").apply { addActionListener { open() } })
        addSeparator()
        add(MenuItem("Quit UI").apply { addActionListener { quit() } })
        add(MenuItem("Stop Host & Quit…").apply { addActionListener { stop() } })
    }
    return TrayIcon(image, "Vetro Mind", menu).apply {
        isImageAutoSize = true
        addActionListener { open() }
    }
}

fun main() = application {
    val host = remember { DesktopHost() }
    LaunchedEffect(host) {
        AppUpdateManager.onBeforeDesktopExit = {
            runBlocking { runCatching { host.stopOwned() } }
        }
    }
    val scope = rememberCoroutineScope()
    var visible by remember { mutableStateOf(true) }
    var trayAvailable by remember { mutableStateOf(false) }
    var stopping by remember { mutableStateOf(false) }
    val state = rememberWindowState(width = 1360.dp, height = 860.dp)

    Window(
        onCloseRequest = { if (trayAvailable) visible = false else exitApplication() },
        visible = visible,
        title = "Vetro Mind",
        state = state,
    ) {
        DisposableEffect(window) {
            val tray = runCatching { SystemTray.getSystemTray() }.getOrNull()
            fun open() {
                visible = true
                state.isMinimized = false
                EventQueue.invokeLater { window.toFront(); window.requestFocus() }
            }
            fun stop() {
                if (stopping) return
                open()
                if (!host.ownsHost) {
                    JOptionPane.showMessageDialog(window, "Этот интерфейс не запускал локальный хост. Другие процессы останутся в работе.")
                    return
                }
                val choice = JOptionPane.showConfirmDialog(
                    window, "Остановить локальный хост и выйти? Генерации и загрузки будут прерваны.",
                    "Vetro Mind", JOptionPane.YES_NO_OPTION, JOptionPane.WARNING_MESSAGE,
                )
                if (choice != JOptionPane.YES_OPTION) return
                stopping = true
                scope.launch {
                    runCatching { host.stopOwned() }
                        .onSuccess { exitApplication() }
                        .onFailure { JOptionPane.showMessageDialog(window, it.message) }
                    stopping = false
                }
            }
            val icon = tray?.let {
                runCatching { trayIcon(::open, ::stop, ::exitApplication).also(it::add) }.getOrNull()
            }
            trayAvailable = icon != null
            onDispose { if (icon != null) tray.remove(icon) }
        }
        VetroApp(host)
    }
}
