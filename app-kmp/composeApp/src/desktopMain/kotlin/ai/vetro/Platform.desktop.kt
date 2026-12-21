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

// The desktop app is the host or talks to a LAN address directly; the native tunnel ships with the Android app.
internal actual fun startVetroTunnel(configJson: String): Int = -1

internal actual fun pickProjectFolder(): String? {
    val picker = javax.swing.JFileChooser().apply {
        fileSelectionMode = javax.swing.JFileChooser.DIRECTORIES_ONLY
        isAcceptAllFileFilterUsed = false
    }
    val owner = java.awt.KeyboardFocusManager.getCurrentKeyboardFocusManager().activeWindow
    return if (picker.showOpenDialog(owner) == javax.swing.JFileChooser.APPROVE_OPTION)
        picker.selectedFile.absolutePath else null
}
