package ai.vetro

import kotlinx.serialization.json.Json

import java.awt.FileDialog
import java.awt.Frame
import java.awt.Toolkit
import java.awt.datatransfer.StringSelection
import java.io.File

actual fun currentPlatform(): PlatformKind {
    val os = System.getProperty("os.name").lowercase()
    return when {
        os.contains("win") -> PlatformKind.Windows
        os.contains("mac") -> PlatformKind.MacOs
        else -> PlatformKind.Linux
    }
}

actual fun pickLocalModelFile(): String? {
    val dialog = FileDialog(null as Frame?, "Выберите файл модели (.gguf, .safetensors)", FileDialog.LOAD)
    dialog.setFilenameFilter { _, name ->
        val l = name.lowercase()
        l.endsWith(".gguf") || l.endsWith(".safetensors") || l.endsWith(".bin")
    }
    dialog.isVisible = true
    val dir = dialog.directory ?: return null
    val file = dialog.file ?: return null
    return File(dir, file).absolutePath
}

actual fun saveTextFile(suggestedName: String, content: String): Boolean {
    val dialog = FileDialog(null as Frame?, "Сохранить файл", FileDialog.SAVE)
    dialog.file = suggestedName
    dialog.isVisible = true
    val dir = dialog.directory ?: return false
    val file = dialog.file ?: return false
    return runCatching {
        File(dir, file).writeText(content, Charsets.UTF_8)
        true
    }.getOrDefault(false)
}

actual fun copyToClipboard(text: String) {
    runCatching {
        val clipboard = Toolkit.getDefaultToolkit().systemClipboard
        clipboard.setContents(StringSelection(text), null)
    }
}

private val connectionFile: File get() {
    val root = System.getenv("LOCALAPPDATA")?.let { local ->
        val mind = File(local, "VetroMind")
        val legacy = File(local, "VetroAI")
        if (!mind.exists() && legacy.exists()) legacy else mind
    } ?: run {
        val home = System.getProperty("user.home")
        val mind = File(home, ".vetro-mind")
        val legacy = File(home, ".vetro-ai")
        if (!mind.exists() && legacy.exists()) legacy else mind
    }
    return File(root, "desktop.json")
}

internal actual fun readDeviceConnection() = runCatching {
    Json.decodeFromString<DeviceConnection>(connectionFile.readText())
}.getOrDefault(DeviceConnection())

internal actual fun writeDeviceConnection(connection: DeviceConnection) {
    val file = connectionFile
    file.parentFile.mkdirs()
    val temp = File.createTempFile("desktop-", ".tmp", file.parentFile)
    try {
        temp.writeText(Json.encodeToString(connection))
        java.nio.file.Files.move(temp.toPath(), file.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING)
    } finally {
        temp.delete()
    }
}

// A desktop that is another computer's client goes through the same tunnel the phone uses.
internal actual fun startVetroTunnel(configJson: String): Int =
    if (ai.vetro.net.VetroTunnelNative.available) {
        runCatching { ai.vetro.net.VetroTunnelNative.start(configJson) }.getOrDefault(-1)
    } else -1

internal actual fun speechFolder(): java.io.File? =
    if (ai.vetro.net.VetroTunnelNative.available) java.io.File(connectionFile.parentFile, "speech") else null
internal actual fun speechStart(dir: String, lang: String) = ai.vetro.net.VetroAsrNative.start(dir, lang)
internal actual fun speechPush(pcm: ByteArray): String = ai.vetro.net.VetroAsrNative.push(pcm)
internal actual fun speechFinish(): String? = ai.vetro.net.VetroAsrNative.finish()

internal actual fun newTunnelKey(): String? =
    if (ai.vetro.net.VetroTunnelNative.available) {
        runCatching { ai.vetro.net.VetroTunnelNative.newKey() }.getOrNull()
    } else null

internal actual fun finishTunnelPairing(config: String, hostPublic: String, sealedToken: String): String? =
    runCatching { ai.vetro.net.VetroTunnelNative.finishPairing(config, hostPublic, sealedToken) }
        .getOrNull()?.takeIf { it.isNotBlank() }

internal actual fun pickProjectFolder(): String? {
    val picker = javax.swing.JFileChooser().apply {
        fileSelectionMode = javax.swing.JFileChooser.DIRECTORIES_ONLY
        isAcceptAllFileFilterUsed = false
    }
    val owner = java.awt.KeyboardFocusManager.getCurrentKeyboardFocusManager().activeWindow
    return if (picker.showOpenDialog(owner) == javax.swing.JFileChooser.APPROVE_OPTION)
        picker.selectedFile.absolutePath else null
}
