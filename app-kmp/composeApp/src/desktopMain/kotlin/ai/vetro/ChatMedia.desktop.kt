package ai.vetro

import androidx.compose.runtime.Composable
import java.awt.FileDialog
import java.awt.Frame
import java.io.File
import java.io.ByteArrayOutputStream
import javax.sound.sampled.*
import kotlinx.coroutines.*

private fun chooseFile(title: String, filter: (String) -> Boolean = { true }): File? {
    val dialog = FileDialog(null as Frame?, title, FileDialog.LOAD)
    dialog.setFilenameFilter { _, name -> filter(name.lowercase()) }
    dialog.isVisible = true
    val picked = dialog.file?.let { File(dialog.directory, it) }
    dialog.dispose()
    return picked
}

private val imageExtensions = listOf(".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp")

private fun mimeOf(name: String) = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg" -> "image/jpeg"
    "png" -> "image/png"
    "webp" -> "image/webp"
    "gif" -> "image/gif"
    "txt", "md", "log" -> "text/plain"
    "json" -> "application/json"
    "pdf" -> "application/pdf"
    else -> "application/octet-stream"
}

@Composable
internal actual fun rememberChatMedia(
    insert: (String) -> Unit, notify: (String) -> Unit, attach: (PickedFile) -> Unit, start: () -> Unit,
) = ChatMedia(pick = {
    chooseFile("Файл")?.let { file ->
        runCatching {
            require(file.isFile)
            if (file.length() <= MAX_TEXT_BYTES) {
                runCatching { attachment(file.name, file.inputStream().use { it.readNBytes(MAX_TEXT_BYTES + 1) }) }
                    .getOrNull()?.let { return@runCatching insert(it) }
            }
            require(file.length() in 1..MAX_MEDIA_BYTES) { "Файл больше 100 МБ" }
            attach(PickedFile(file.name, mimeOf(file.name), file))
        }.onFailure { notify(it.message ?: "Не удалось открыть файл") }
    }
}, photo = {
    chooseFile("Фото") { name -> imageExtensions.any(name::endsWith) }?.let { file ->
        if (file.isFile && file.length() in 1..MAX_MEDIA_BYTES) attach(PickedFile(file.name, mimeOf(file.name), file))
        else notify("Выберите изображение до 100 МБ")
    }
}, camera = null, share = { name, text ->
    if (saveTextFile(name, text)) notify("Документ сохранён")
}, microphone = start)

internal actual suspend fun recordVoice(stop: () -> Boolean): ByteArray = withContext(Dispatchers.IO) {
    val format = AudioFormat(16000f, 16, 1, true, false)
    val mic = AudioSystem.getTargetDataLine(format)
    try {
        mic.open(format)
        mic.start()
        val data = ByteArrayOutputStream()
        val buffer = ByteArray(3200)
        while (!stop() && data.size() < PCM_LIMIT) {
            ensureActive()
            val n = mic.read(buffer, 0, minOf(buffer.size, PCM_LIMIT - data.size()))
            check(n > 0) { "Запись прервана" }
            data.write(buffer, 0, n)
        }
        wav(data.toByteArray())
    } finally {
        mic.close()
    }
}
