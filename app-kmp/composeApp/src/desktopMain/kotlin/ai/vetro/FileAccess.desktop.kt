package ai.vetro

import ai.vetro.net.VetroHostClient
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.toComposeImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.awt.Desktop
import java.awt.FileDialog
import java.awt.Frame
import java.io.File
import javax.sound.sampled.AudioSystem

internal actual suspend fun exportFile(source: File, name: String, mime: String): String? {
    val dialog = FileDialog(null as Frame?, "Сохранить файл", FileDialog.SAVE).apply { file = name; isVisible = true }
    val target = File(dialog.directory ?: return null, dialog.file ?: return null)
    withContext(Dispatchers.IO) { source.copyTo(target, overwrite = true) }
    return "Сохранено: ${target.name}"
}

internal actual fun openLocalFile(file: File, mime: String, choose: Boolean): Boolean = runCatching {
    if (choose && currentPlatform() == PlatformKind.Windows) ProcessBuilder("rundll32.exe", "shell32.dll,OpenAs_RunDLL", file.absolutePath).start()
    else Desktop.getDesktop().open(file)
}.isSuccess

/** A computer has no common "send" window: the file itself goes to the clipboard, ready to paste into a chat or a letter. */
internal actual fun shareFile(file: File, mime: String): String? {
    val content = object : java.awt.datatransfer.Transferable {
        override fun getTransferDataFlavors() = arrayOf(java.awt.datatransfer.DataFlavor.javaFileListFlavor)
        override fun isDataFlavorSupported(flavor: java.awt.datatransfer.DataFlavor) = flavor == java.awt.datatransfer.DataFlavor.javaFileListFlavor
        override fun getTransferData(flavor: java.awt.datatransfer.DataFlavor): Any = listOf(file)
    }
    java.awt.Toolkit.getDefaultToolkit().systemClipboard.setContents(content, null)
    return "Файл скопирован, вставьте его в чат или письмо"
}

/** The desktop has no video decoder of its own; the card shows a plate and the system player opens on a tap. */
internal actual suspend fun videoPoster(file: File): ImageBitmap? = null

internal actual fun copyPicture(file: File, mime: String): Boolean = runCatching {
    val image = checkNotNull(javax.imageio.ImageIO.read(file)) { "format" }
    val content = object : java.awt.datatransfer.Transferable {
        override fun getTransferDataFlavors() = arrayOf(java.awt.datatransfer.DataFlavor.imageFlavor)
        override fun isDataFlavorSupported(flavor: java.awt.datatransfer.DataFlavor) = flavor == java.awt.datatransfer.DataFlavor.imageFlavor
        override fun getTransferData(flavor: java.awt.datatransfer.DataFlavor): Any = image
    }
    java.awt.Toolkit.getDefaultToolkit().systemClipboard.setContents(content, null)
}.isSuccess

@Composable
internal actual fun FullScreenDialog(
    canvas: androidx.compose.ui.graphics.Color, dark: Boolean, close: () -> Unit, bare: Boolean, content: @Composable () -> Unit,
) = androidx.compose.ui.window.Dialog(close, if (bare) androidx.compose.ui.window.DialogProperties(
    usePlatformDefaultWidth = false, scrimColor = androidx.compose.ui.graphics.Color.Transparent)
    else androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false), content)

internal actual val shareTitle = "Копировать файл"

internal actual fun sharedCache(): File {
    val dir = File(System.getProperty("java.io.tmpdir"), "vetro-mind-files").apply { mkdirs() }
    dir.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 86_400_000L }?.forEach { it.deleteRecursively() }
    return dir
}

internal actual fun decodePicture(bytes: ByteArray): ImageBitmap? = runCatching { org.jetbrains.skia.Image.makeFromEncoded(bytes).toComposeImageBitmap() }.getOrNull()

// The computer opens generated pages in its own browser.
internal actual val sitePagesSupported = false

@Composable
internal actual fun SitePage(client: VetroHostClient, remote: String, modifier: Modifier) = Unit

internal actual val videoSupported = false

@Composable
internal actual fun VideoPlayer(file: File, modifier: Modifier) = Unit

internal actual fun openSound(file: File): Sound? = runCatching {
    val clip = AudioSystem.getClip()
    AudioSystem.getAudioInputStream(file).use(clip::open)
    object : Sound {
        override val durationMs get() = (clip.microsecondLength / 1000).toInt()
        override val positionMs get() = (clip.microsecondPosition / 1000).toInt()
        override val playing get() = clip.isRunning
        override fun play() { if (clip.framePosition >= clip.frameLength) clip.framePosition = 0; clip.start() }
        override fun pause() = clip.stop()
        override fun seek(ms: Int) { clip.microsecondPosition = ms * 1000L }
        override fun close() = clip.close()
    }
}.getOrNull()
