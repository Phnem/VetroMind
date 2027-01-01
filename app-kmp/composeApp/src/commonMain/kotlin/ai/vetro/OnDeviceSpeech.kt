package ai.vetro

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import java.net.URL
import java.util.zip.GZIPInputStream
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** Where the speech model lives on this device; null where the native library is missing. */
internal expect fun speechFolder(): File?
internal expect fun speechStart(dir: String, lang: String)

/** Takes 16 kHz mono 16-bit audio and returns the text recognized so far. */
internal expect fun speechPush(pcm: ByteArray): String

/** The whole text, or null when recognition did not work. */
internal expect fun speechFinish(): String?

/**
 * Dictation on the device itself (Telegram's TinyASR): words appear while the user speaks and nothing has to reach
 * the PC first. The model is not part of the app and is downloaded when the user asks for it.
 */
internal object OnDeviceSpeech {
    const val DOWNLOAD_MB = 35
    private const val SOURCE = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/"
    private val files = listOf("en-ru-uk.tzf", "silero_vad.onnx")
    private val languages = setOf("ru", "en", "uk")
    private val downloads = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    var downloading by mutableStateOf(false)
        private set

    /** The user said no; do not ask again until the app is restarted. */
    var declined by mutableStateOf(false)

    fun ready(lang: String): Boolean {
        val dir = speechFolder() ?: return false
        return lang in languages && files.all { File(dir, it).isFile }
    }

    fun canOffer(lang: String) = lang in languages && speechFolder() != null && !ready(lang) && !downloading && !declined

    /** Runs on its own: leaving the screen does not stop it. */
    fun download(done: (Exception?) -> Unit) {
        val dir = speechFolder() ?: return
        if (downloading) return
        downloading = true
        downloads.launch {
            var failure: Exception? = null
            try {
                check(dir.isDirectory || dir.mkdirs()) { "Cannot create $dir" }
                for (name in files) if (!File(dir, name).isFile) fetch("$SOURCE$name.gz", File(dir, name))
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failure = e
            } finally {
                downloading = false
            }
            done(failure)
        }
    }

    /** A half-written file never takes the model's name. */
    private fun fetch(url: String, target: File) {
        val part = File(target.parentFile, target.name + ".part")
        val connection = URL(url).openConnection().apply { connectTimeout = 15_000; readTimeout = 60_000 }
        connection.getInputStream().use { raw ->
            GZIPInputStream(raw).use { unpacked -> part.outputStream().use { unpacked.copyTo(it) } }
        }
        check(part.renameTo(target)) { "Cannot save ${target.name}" }
    }
}
