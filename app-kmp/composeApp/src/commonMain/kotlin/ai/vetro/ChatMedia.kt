package ai.vetro

import ai.vetro.model.ChatMessageRecord
import androidx.compose.runtime.Composable
import kotlin.math.ceil
import kotlin.math.roundToInt

internal const val MAX_TEXT_BYTES = 65536
internal const val MAX_MEDIA_BYTES = 100L * 1024 * 1024
internal const val PCM_LIMIT = 32_000 * 40 // 16 kHz, mono, signed 16-bit. Below the API's 2 MiB JSON limit.

internal fun attachment(name: String, bytes: ByteArray): String {
    require(bytes.size in 1..MAX_TEXT_BYTES && bytes.none { it == 0.toByte() }) { "Нужен текстовый файл до 64 КБ" }
    val text = bytes.decodeToString(throwOnInvalidSequence = true)
    return "[$name]\n$text"
}

internal fun transcriptName(title: String): String {
    val safe = title.replace(Regex("""[\\/:*?"<>|\p{Cntrl}]"""), "_").trim(' ', '.').take(80).ifEmpty { "Vetro Mind" }
    return (if (safe.substringBefore('.').uppercase() in setOf("AUX", "CON", "NUL", "PRN") ||
        safe.substringBefore('.').matches(Regex("(?i)(COM|LPT)[1-9]"))) "_$safe" else safe) + ".md"
}

internal fun transcript(title: String, rows: List<ChatMessageRecord>): String = buildString {
    appendLine("# $title")
    rows.forEach {
        appendLine()
        appendLine("## " + when (it.role) {
            "user" -> "Вы"
            "assistant" -> "Vetro Mind"
            else -> "Инструмент"
        })
        appendLine()
        appendLine(plainMessage(ai.vetro.ui.components.readable(it.content)))
    }
}

// Estimate for servers without usage deltas. SSE chunks are not individual tokens.
internal fun estimateTokens(text: String): Int {
    var units = 0
    for (ch in text) units += when {
        ch.code < 128 -> 1
        ch.code < 0x2800 -> 2
        else -> 4
    }
    return ceil(units / 4.0).toInt()
}

internal fun contextPercent(used: Int, capacity: Int?): Int? =
    capacity?.takeIf { it > 0 }?.let { (100.0 * used / it).roundToInt().coerceIn(0, 100) }

internal fun wav(pcm: ByteArray): ByteArray {
    require(pcm.size in 2..PCM_LIMIT) { "Нет звука с микрофона" }
    val bytes = ByteArray(44 + pcm.size)
    fun tag(offset: Int, s: String) { s.encodeToByteArray().copyInto(bytes, offset) }
    fun number(offset: Int, v: Int, n: Int = 4) { repeat(n) { bytes[offset + it] = (v ushr (8 * it)).toByte() } }
    tag(0, "RIFF"); number(4, 36 + pcm.size); tag(8, "WAVE"); tag(12, "fmt ")
    number(16, 16); number(20, 1, 2); number(22, 1, 2)
    number(24, 16000); number(28, 32000); number(32, 2, 2); number(34, 16, 2)
    tag(36, "data"); number(40, pcm.size)
    pcm.copyInto(bytes, 44)
    return bytes
}

internal class ChatMedia(
    val pick: () -> Unit,
    val photo: () -> Unit,
    /** Null where the device has no camera flow (desktop). */
    val camera: (() -> Unit)?,
    val share: (String, String) -> Unit,
    val microphone: () -> Unit,
)

@Composable
internal expect fun rememberChatMedia(
    insert: (String) -> Unit, notify: (String) -> Unit, attach: (PickedFile) -> Unit, start: () -> Unit,
): ChatMedia
internal expect suspend fun recordVoice(stop: () -> Boolean): ByteArray

// ---- Binary attachments: phone cache -> UUID -> host pulls over LAN -> relay -> direct upload ----

/** A file that already sits in the device's temporary cache and is ready to be handed to the host. */
internal class PickedFile(val name: String, val mime: String, val file: java.io.File) {
    val size: Long get() = file.length()
    val isImage get() = mime.startsWith("image/")
}

internal enum class DeliveryRoute { Local, Lan, Relay, Direct }

internal class MediaRef(val id: String, val name: String, val size: Long, val route: DeliveryRoute) {
    val marker get() = mediaMarker(id, name, size)
}

/** A temporary HTTP endpoint on the phone that serves one file to the host. */
internal interface LanServer {
    val urls: List<String>
    fun stop()
}

/** Android serves the cached file to the host; desktop is the host itself and needs no server. */
internal expect fun startLanServer(file: PickedFile, id: String, token: String): LanServer?
internal expect fun newMediaId(): String

private const val MARKER_OPEN = "\u27E6media:"
private const val MARKER_CLOSE = '\u27E7'

internal fun mediaMarker(id: String, name: String, size: Long): String =
    MARKER_OPEN + id + "|" + name.filterNot { it == '|' || it == MARKER_CLOSE || it.isISOControl() }.take(80) + "|" + size + MARKER_CLOSE

internal sealed interface MessagePart {
    data class Text(val text: String) : MessagePart
    data class Media(val id: String, val name: String, val size: Long) : MessagePart
}

internal fun splitMedia(content: String): List<MessagePart> {
    if (MARKER_OPEN !in content) return listOf(MessagePart.Text(content))
    val parts = mutableListOf<MessagePart>()
    var rest = content
    while (true) {
        val start = rest.indexOf(MARKER_OPEN)
        if (start < 0) break
        val end = rest.indexOf(MARKER_CLOSE, start)
        if (end < 0) break
        if (start > 0) parts += MessagePart.Text(rest.substring(0, start))
        val fields = rest.substring(start + MARKER_OPEN.length, end).split('|')
        parts += MessagePart.Media(fields.getOrElse(0) { "" }, fields.getOrElse(1) { "file" }, fields.getOrNull(2)?.toLongOrNull() ?: 0L)
        rest = rest.substring(end + 1)
    }
    if (rest.isNotEmpty()) parts += MessagePart.Text(rest)
    return parts
}

/** Message text for exports and search: attachments become short notes instead of raw markers. */
internal fun plainMessage(content: String): String = splitMedia(content).joinToString("") {
    when (it) {
        is MessagePart.Text -> it.text
        is MessagePart.Media -> "[вложение: ${it.name}]"
    }
}.trim()

private fun friendlyRelayFailure(cause: Throwable) = cause.message ?: "relay недоступен"

/**
 * One tap for the user, three paths for the app:
 * 1. On the host's own machine the file goes straight to the loopback API.
 * 2. A phone starts a one-file server and tells the host only the UUID and its LAN addresses;
 *    the host pulls the bytes itself, so size is limited by phone storage and Wi-Fi speed.
 * 3. If the host cannot reach the phone, the file goes through the user's Cloudflare relay
 *    (100 MB on the free plan), and the host pulls it from there.
 * Direct upload to the host API is the last resort, because it works whenever chat works.
 */
internal suspend fun deliverAttachment(
    client: ai.vetro.net.VetroHostClient, file: PickedFile, localHost: Boolean,
): MediaRef {
    val id = newMediaId()
    suspend fun bytes() = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { file.file.readBytes() }
    if (localHost) {
        client.mediaPut(id, file.name, file.mime, bytes())
        return MediaRef(id, file.name, file.size, DeliveryRoute.Local)
    }
    val token = newMediaId().replace("-", "")
    val failures = mutableListOf<String>()
    startLanServer(file, id, token)?.let { server ->
        try {
            client.mediaPull(id, file.name, file.mime, server.urls, token)
            return MediaRef(id, file.name, file.size, DeliveryRoute.Lan)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            failures += "LAN: ${e.message}"
        } finally {
            server.stop()
        }
    }
    val ticket = client.relayTicket()
    if (ticket != null && file.size <= ticket.maxBytes) {
        try {
            val url = client.uploadToRelay(ticket, file.name, file.mime, bytes())
            client.mediaPull(id, file.name, file.mime, listOf(url), null)
            return MediaRef(id, file.name, file.size, DeliveryRoute.Relay)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            failures += "relay: ${friendlyRelayFailure(e)}"
        }
    }
    try {
        client.mediaPut(id, file.name, file.mime, bytes())
        return MediaRef(id, file.name, file.size, DeliveryRoute.Direct)
    } catch (e: kotlinx.coroutines.CancellationException) {
        throw e
    } catch (e: Exception) {
        failures += "host: ${e.message}"
    }
    error(failures.joinToString("; ").ifBlank { "Не удалось передать файл" })
}
