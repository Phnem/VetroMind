package ai.vetro

import androidx.compose.runtime.Composable
import java.awt.FileDialog
import java.awt.Frame
import java.io.File
import java.io.ByteArrayOutputStream
import javax.sound.sampled.*
import kotlinx.coroutines.*

private fun chooseFiles(title: String, filter: (String) -> Boolean = { true }): List<File> {
    val dialog = FileDialog(null as Frame?, title, FileDialog.LOAD)
    dialog.isMultipleMode = true
    dialog.setFilenameFilter { _, name -> filter(name.lowercase()) }
    dialog.isVisible = true
    val picked = dialog.files?.toList().orEmpty().ifEmpty {
        dialog.file?.let { listOf(File(dialog.directory, it)) }.orEmpty()
    }
    dialog.dispose()
    return picked
}

private val imageExtensions = listOf(".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp")

private fun mimeOf(name: String) = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg" -> "image/jpeg"
    "png" -> "image/png"
    "webp" -> "image/webp"
    "gif" -> "image/gif"
    "bmp" -> "image/bmp"
    "svg" -> "image/svg+xml"
    "txt", "md", "log", "csv", "ini", "cfg", "env" -> "text/plain"
    "kt", "kts", "java", "rs", "py", "js", "jsx", "ts", "tsx", "mjs", "go", "c", "cpp", "h", "cs", "swift", "sh", "ps1", "sql", "html", "htm", "css", "xml", "yaml", "yml", "toml" -> "text/plain"
    "json" -> "application/json"
    "pdf" -> "application/pdf"
    "mp3", "wav", "ogg", "m4a", "flac" -> "audio/mpeg"
    "mp4", "webm", "mov", "mkv", "avi" -> "video/mp4"
    "zip", "tar", "gz", "7z", "rar" -> "application/zip"
    else -> "application/octet-stream"
}

@Composable
internal actual fun rememberChatMedia(
    insert: (String) -> Unit, notify: (String) -> Unit, attach: (PickedFile) -> Unit, start: () -> Unit,
) = ChatMedia(pick = {
    chooseFiles("Файлы").forEach { file ->
        runCatching {
            require(file.isFile)
            val mime = mimeOf(file.name)
            if (!mime.startsWith("image/") && file.length() in 1..MAX_TEXT_BYTES) {
                runCatching { attachment(file.name, file.inputStream().use { it.readNBytes(MAX_TEXT_BYTES + 1) }) }
                    .getOrNull()?.let { inline ->
                        return@runCatching attach(PickedFile(file.name, mime, file, ownsFile = false, inlineText = inline))
                    }
            }
            require(file.length() in 1..MAX_MEDIA_BYTES) { "Файл больше 100 МБ" }
            attach(PickedFile(file.name, mime, file, ownsFile = false))
        }.onFailure { notify(it.message ?: "Не удалось открыть файл") }
    }
}, photo = {
    chooseFiles("Фото") { name -> imageExtensions.any(name::endsWith) }.forEach { file ->
        if (file.isFile && file.length() in 1..MAX_MEDIA_BYTES) {
            attach(PickedFile(file.name, mimeOf(file.name), file, ownsFile = false))
        } else {
            notify("Выберите изображение до 100 МБ")
        }
    }
}, camera = null, share = { name, text ->
    if (saveTextFile(name, text)) notify("Документ сохранён")
}, microphone = start)

internal actual suspend fun recordVoice(onLevel: (Float) -> Unit, onAudio: (ByteArray) -> Unit, stop: () -> Boolean): ByteArray = withContext(Dispatchers.IO) {
    val format = AudioFormat(16000f, 16, 1, true, false)
    val mic = AudioSystem.getTargetDataLine(format)
    try {
        mic.open(format)
        mic.start()
        val data = ByteArrayOutputStream()
        val buffer = ByteArray(960)
        while (!stop() && data.size() < PCM_LIMIT) {
            ensureActive()
            val n = mic.read(buffer, 0, minOf(buffer.size, PCM_LIMIT - data.size()))
            check(n > 0) { "Запись прервана" }
            data.write(buffer, 0, n)
            onLevel(pcmLevel(buffer, n))
            onAudio(buffer.copyOf(n))
        }
        wav(data.toByteArray())
    } finally {
        mic.close()
    }
}
