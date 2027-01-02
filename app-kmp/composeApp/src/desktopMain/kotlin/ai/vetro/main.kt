package ai.vetro

import ai.vetro.ui.design.Hands
import java.awt.event.AWTEventListener
import java.awt.event.KeyEvent
import java.awt.event.MouseEvent
import ai.vetro.net.VetroHostClient
import ai.vetro.update.AppUpdateManager
import ai.vetro.update.AppUpdateState
import ai.vetro.update.SilentInstall
import androidx.compose.runtime.*
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.rememberWindowState
import java.awt.*
import java.awt.image.BaseMultiResolutionImage
import java.awt.image.BufferedImage
import javax.imageio.ImageIO
import javax.swing.JOptionPane
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull

/** The app icon as drawn by tools/make_icons.py. */
private val appIcon: BufferedImage by lazy {
    ImageIO.read(checkNotNull(TraySnapshot::class.java.getResource("/icon.png")))
}

private fun trayIcon(open: () -> Unit, stop: () -> Unit, quit: () -> Unit, ownsHost: Boolean): TrayIcon {
    // AWT shrinks one large picture badly, so the tray gets each size it may ask for.
    val image = BaseMultiResolutionImage(
        *listOf(16, 20, 24, 32, 48, 64).map { appIcon.getScaledInstance(it, it, Image.SCALE_SMOOTH) }.toTypedArray())
    val menu = PopupMenu()
    val initial = TraySnapshot(
        localProfile = readDeviceConnection().local,
        hostReachable = false,
        vramLabel = "Подключение…",
        tasksSummary = "Проверка состояния…",
        canStopLocalHost = readDeviceConnection().local && ownsHost,
        tooltip = "Vetro Mind",
    )
    populateTrayMenu(menu, initial, open, stop, quit) {}
    return TrayIcon(image, "Vetro Mind", menu).apply {
        isImageAutoSize = true
        addActionListener { open() }
    }
}

/** Restarting a hidden app is only silent if it interrupts nothing the host is doing. */
private suspend fun hostIsIdle(client: VetroHostClient, ownsHost: Boolean): Boolean {
    if (!readDeviceConnection().local) return true
    val snapshot = ClientTrayHostGateway(client).readTraySnapshot(ownsHost)
    if (!snapshot.hostReachable || snapshot.busy) return false
    return runCatching {
        client.listDownloads().none { it.status in setOf("queued", "pending", "downloading", "verifying") }
    }.getOrDefault(false)
}

fun main(args: Array<String>) {
    // A newer version already in place: this program only passes the start on to it.
    if (SilentInstall.current.handOff(args.toList())) return
    WarmClasses.start()
    runApp(startHidden = "--hidden" in args)
}

private fun runApp(startHidden: Boolean) = application {
    val host = remember { DesktopHost() }
    LaunchedEffect(host) {
        AppUpdateManager.onBeforeDesktopExit = {
            runBlocking { runCatching { host.stopOwned() } }
        }
    }
    val scope = rememberCoroutineScope()
    var visible by remember { mutableStateOf(!startHidden) }
    var trayAvailable by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(5_000)
        SilentInstall.current.markHealthy()
    }
    LaunchedEffect(visible, trayAvailable) {
        if (visible || !trayAvailable) return@LaunchedEffect
        val client = VetroHostClient(LOCAL_HOST)
        try {
            while (isActive) {
                delay(60_000)
                val state = AppUpdateManager.state.value
                if (state is AppUpdateState.Ready && state.release.silent && hostIsIdle(client, host.ownsHost)) {
                    AppUpdateManager.installWhileHidden()
                }
            }
        } finally {
            client.close()
        }
    }
    var stopping by remember { mutableStateOf(false) }
    val state = rememberWindowState(width = 1360.dp, height = 860.dp)

    Window(
        onCloseRequest = { if (trayAvailable) visible = false else exitApplication() },
        visible = visible,
        title = "Vetro Mind",
        icon = remember { BitmapPainter(appIcon.toComposeImageBitmap()) },
        state = state,
    ) {
        // The new design draws a ring around the focus only for a person who moves about with keys.
        DisposableEffect(Unit) {
            val steering = setOf(KeyEvent.VK_TAB, KeyEvent.VK_UP, KeyEvent.VK_DOWN, KeyEvent.VK_LEFT, KeyEvent.VK_RIGHT)
            val hands = AWTEventListener { event ->
                if (event.id == MouseEvent.MOUSE_PRESSED) Hands.onKeys = false
                else if (event.id == KeyEvent.KEY_PRESSED && (event as KeyEvent).keyCode in steering) Hands.onKeys = true
            }
            val toolkit = Toolkit.getDefaultToolkit()
            toolkit.addAWTEventListener(hands, AWTEvent.KEY_EVENT_MASK or AWTEvent.MOUSE_EVENT_MASK)
            onDispose { toolkit.removeAWTEventListener(hands) }
        }
        DisposableEffect(window) {
            val tray = runCatching { SystemTray.getSystemTray() }.getOrNull()
            fun open() {
                visible = true
                state.isMinimized = false
                EventQueue.invokeLater { window.toFront(); window.requestFocus() }
            }
            fun showError(message: String?) {
                val text = message ?: "Неизвестная ошибка"
                EventQueue.invokeLater { JOptionPane.showMessageDialog(window, text) }
            }
            fun stop() {
                if (stopping) return
                if (!readDeviceConnection().local) {
                    showError("В удалённом профиле управление локальным хостом недоступно.")
                    return
                }
                open()
                if (!host.ownsHost) {
                    showError("Этот интерфейс не запускал локальный хост. Другие процессы останутся в работе.")
                    return
                }
                EventQueue.invokeLater {
                    val choice = JOptionPane.showConfirmDialog(
                        window, "Остановить локальный хост и выйти? Генерации и загрузки будут прерваны.",
                        "Vetro Mind", JOptionPane.YES_NO_OPTION, JOptionPane.WARNING_MESSAGE,
                    )
                    if (choice != JOptionPane.YES_OPTION) return@invokeLater
                    stopping = true
                    scope.launch {
                        runCatching { host.stopOwned() }
                            .onSuccess { exitApplication() }
                            .onFailure { showError(it.message) }
                        stopping = false
                    }
                }
            }
            val icon = tray?.let {
                runCatching { trayIcon(::open, ::stop, ::exitApplication, host.ownsHost).also(it::add) }.getOrNull()
            }
            trayAvailable = icon != null
            if (icon == null) visible = true
            val refresh = Channel<Unit>(Channel.CONFLATED)
            val monitor = icon?.let { current ->
                scope.launch {
                    val client = VetroHostClient(LOCAL_HOST)
                    val gateway = ClientTrayHostGateway(client)
                    var last: TraySnapshot? = null
                    try {
                        while (isActive) {
                            val snapshot = gateway.readTraySnapshot(host.ownsHost)
                            if (last != snapshot && isActive) {
                                last = snapshot
                                EventQueue.invokeLater {
                                    applyTraySnapshot(current, snapshot, ::open, ::stop, ::exitApplication) { server ->
                                        scope.launch {
                                            gateway.unloadModelSafely(server.modelId, host.ownsHost)
                                                .onSuccess {
                                                    last = null
                                                    refresh.trySend(Unit)
                                                }
                                                .onFailure { showError(it.message) }
                                        }
                                    }
                                }
                            }
                            withTimeoutOrNull(6000) { refresh.receive() }
                        }
                    } finally {
                        client.close()
                    }
                }
            }
            onDispose {
                refresh.close()
                monitor?.cancel()
                if (icon != null) {
                    EventQueue.invokeLater { runCatching { tray.remove(icon) } }
                }
            }
        }
        val frame = remember(window) {
            { dark: Boolean, top: androidx.compose.ui.graphics.Color -> paintTitleBar(window, dark, top) }
        }
        CompositionLocalProvider(ai.vetro.ui.theme.LocalWindowFrame provides frame) { VetroApp(host) }
    }
}
