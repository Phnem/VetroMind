package ai.vetro

import ai.vetro.model.ChatMessageRecord
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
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
internal expect suspend fun recordVoice(onLevel: (Float) -> Unit, stop: () -> Boolean): ByteArray

// ---- Binary attachments: phone cache -> UUID -> host pulls over LAN -> relay -> direct upload ----

/** A file ready to be attached in the composer tray and handed to the host. */
internal class PickedFile(
    val name: String,
    val mime: String,
    val file: java.io.File,
    /** True only for temporary cache copies owned by the app (Android outbox / camera). Never delete user's original files. */
    val ownsFile: Boolean = false,
    /** Non-null for small UTF-8 text files (<= 64 KB) shown as removable cards and inlined on send. */
    val inlineText: String? = null,
) {
    val size: Long get() = inlineText?.encodeToByteArray()?.size?.toLong() ?: file.length()
    val isImage get() = mime.startsWith("image/")
}

internal enum class DeliveryRoute { Local, Lan, Relay, Direct }

internal class MediaRef(val id: String, val name: String, val size: Long, val route: DeliveryRoute) {
    val marker get() = mediaMarker(id, name, size)
}

internal class PendingAttachment(
    val name: String,
    val size: Long,
    val mime: String = "application/octet-stream",
    val isImage: Boolean = mime.startsWith("image/"),
    val inlineText: String? = null,
    val id: String = newMediaId(),
) {
    var thumbnail by mutableStateOf<ImageBitmap?>(null)
    var ref by mutableStateOf<MediaRef?>(null)
    var error by mutableStateOf<String?>(null)
    var job: kotlinx.coroutines.Job? = null
    val isReady: Boolean get() = inlineText != null || ref != null
    val isUploading: Boolean get() = !isReady && error == null
}

internal fun formatFileSize(bytes: Long, en: Boolean = false): String = when {
    bytes >= 1L shl 20 -> {
        val v = "%.1f".format(java.util.Locale.ROOT, bytes / 1048576.0).let { if (en) it else it.replace('.', ',') }
        if (en) "$v MB" else "$v МБ"
    }
    bytes >= 1L shl 10 -> if (en) "${bytes shr 10} KB" else "${bytes shr 10} КБ"
    else -> if (en) "$bytes B" else "$bytes Б"
}

/** Builds the final outgoing user message from optional quote, ready attachments, and typed text. */
internal fun composeOutgoingMessage(
    typed: String,
    attachments: List<PendingAttachment>,
    quote: PendingQuote? = null,
): String {
    val quotePart = quote?.let(::quoteMarker).orEmpty()
    val markers = attachments.mapNotNull { it.ref?.marker }.joinToString(" ")
    val inlines = attachments.mapNotNull { file -> file.inlineText?.let { docBlock(file.name, it) } }.joinToString("\n")
    return listOf(quotePart, markers, inlines, typed.trim()).filter { it.isNotBlank() }.joinToString("\n")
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
private const val QUOTE_OPEN = "\u27E6quote:"
private const val MARKER_CLOSE = '\u27E7'
private const val DOC_OPEN = "\u27E6doc:"
private const val DOC_CLOSE = "\u27E6/doc\u27E7"
// Inside an attached text every opening bracket is followed by a word joiner, so that nothing in a file or a paste is
// ever read as a marker, here or on the host. Only inserting means that no new marker can form out of the pieces.
private const val BRACKET = "\u27E6"
private const val INERT_BRACKET = "\u27E6\u2060"

/** A text attached to a message. The model reads it where it stands; the chat shows it as a file. */
internal fun docBlock(name: String, inlineText: String): String {
    val safe = name.filterNot { it == BRACKET[0] || it == MARKER_CLOSE || it.isISOControl() }.take(80)
    val body = inlineText.removePrefix("[$name]\n").replace(BRACKET, INERT_BRACKET)
    return "$DOC_OPEN$safe$MARKER_CLOSE\n$body\n$DOC_CLOSE"
}

// Typing never adds this much at once, so such an edit is a paste.
internal const val PASTE_FILE_CHARS = 8_000
internal const val PASTE_FILE_LINES = 200

internal fun isFileSized(text: String): Boolean =
    text.length >= PASTE_FILE_CHARS || text.count { it == '\n' } >= PASTE_FILE_LINES

/**
 * Takes a huge paste out of an edit of the composer's text: what stays in the field, where the cursor goes, and the
 * pasted block. Null when the edit is an ordinary one.
 */
internal fun cutHugePaste(old: String, new: String): Triple<String, Int, String>? {
    if (new.length - old.length < PASTE_FILE_LINES) return null
    var head = 0
    while (head < old.length && head < new.length && old[head] == new[head]) head++
    var tail = 0
    while (tail < old.length - head && tail < new.length - head && old[old.length - 1 - tail] == new[new.length - 1 - tail]) tail++
    // Never split a surrogate pair.
    if (head > 0 && new[head - 1].isHighSurrogate()) head--
    if (tail > 0 && new[new.length - tail].isLowSurrogate()) tail--
    val pasted = new.substring(head, new.length - tail)
    if (!isFileSized(pasted)) return null
    return Triple(new.substring(0, head) + new.substring(new.length - tail), head, pasted)
}

internal data class PendingQuote(
    val messageId: String,
    val excerpt: String,
    val section: String? = null,
    val contextSnippet: String? = null,
)

internal fun quoteMarker(quote: PendingQuote): String {
    val cleanExcerpt = quote.excerpt.trim().take(1200)
    val payload = kotlinx.serialization.json.buildJsonObject {
        put("m", kotlinx.serialization.json.JsonPrimitive(quote.messageId))
        put("t", kotlinx.serialization.json.JsonPrimitive(cleanExcerpt))
        quote.section?.takeIf { it.isNotBlank() }?.let {
            put("s", kotlinx.serialization.json.JsonPrimitive(it.trim().take(120)))
        }
        quote.contextSnippet?.takeIf { it.isNotBlank() }?.let {
            put("c", kotlinx.serialization.json.JsonPrimitive(it.trim().take(280)))
        }
    }.toString()
    val encoded = java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(payload.encodeToByteArray())
    return QUOTE_OPEN + encoded + MARKER_CLOSE
}

internal fun parseQuoteMarker(encoded: String): PendingQuote? = runCatching {
    val raw = java.util.Base64.getUrlDecoder().decode(encoded.trim()).decodeToString()
    val obj = kotlinx.serialization.json.Json.parseToJsonElement(raw) as? kotlinx.serialization.json.JsonObject ?: return null
    fun str(k: String) = (obj[k] as? kotlinx.serialization.json.JsonPrimitive)?.content?.takeIf { it.isNotBlank() }
    val text = str("t") ?: return null
    PendingQuote(
        messageId = str("m").orEmpty(),
        excerpt = text,
        section = str("s"),
        contextSnippet = str("c"),
    )
}.getOrNull()

/**
 * Locates [selectedText] inside the assistant's [fullMarkdown] report to capture the nearest section heading
 * and surrounding context so the LLM recognizes it as its own exact earlier passage.
 */
internal fun buildPendingQuote(messageId: String, fullMarkdown: String, selectedText: String, heading: String? = null): PendingQuote {
    val excerpt = selectedText.trim().replace(Regex("\\s+"), " ").take(1200)
    val readableText = ai.vetro.ui.components.readable(fullMarkdown)
    if (excerpt.isEmpty() || readableText.isBlank()) {
        return PendingQuote(messageId = messageId, excerpt = selectedText.trim().take(1200))
    }
    val matchLen = selectedText.trim().length
    val matches = Regex(Regex.escape(selectedText.trim())).findAll(readableText).map { it.range.first }
    fun sectionAt(at: Int) = readableText.substring(0, at).lineSequence().map { it.trim() }
        .lastOrNull { it.startsWith('#') }?.trim('#', ' ')
    val matchStart = matches.singleOrNull() ?: matches.filter { heading != null && sectionAt(it) == heading }.singleOrNull() ?: -1
    var section: String? = null
    var snippet: String? = null
    if (matchStart >= 0) {
        val before = readableText.substring(0, matchStart)
        section = before.lineSequence()
            .map { it.trim() }
            .filter { it.startsWith("#") }
            .lastOrNull()
            ?.trimStart('#', ' ')
            ?.trim()
            ?.take(120)
            ?.takeIf { it.isNotBlank() }

        val ctxStart = (matchStart - 90).coerceAtLeast(0)
        val ctxEnd = (matchStart + matchLen + 90).coerceAtMost(readableText.length)
        if (ctxEnd - ctxStart > matchLen + 12) {
            val rawCtx = readableText.substring(ctxStart, ctxEnd).replace(Regex("\\s+"), " ").trim()
            val prefix = if (ctxStart > 0) "…" else ""
            val suffix = if (ctxEnd < readableText.length) "…" else ""
            snippet = "$prefix$rawCtx$suffix".take(280)
        }
    }
    return PendingQuote(
        messageId = messageId,
        excerpt = selectedText.trim().take(1200),
        section = section,
        contextSnippet = snippet,
    )
}

internal fun mediaMarker(id: String, name: String, size: Long): String =
    MARKER_OPEN + id + "|" + name.filterNot { it == '|' || it == MARKER_CLOSE || it.isISOControl() }.take(80) + "|" + size + MARKER_CLOSE

internal sealed interface MessagePart {
    data class Text(val text: String) : MessagePart
    data class Media(val id: String, val name: String, val size: Long) : MessagePart
    data class Quote(val quote: PendingQuote) : MessagePart
    data class Document(val name: String, val body: String) : MessagePart
}

internal fun splitMedia(content: String): List<MessagePart> {
    if (MARKER_OPEN !in content && QUOTE_OPEN !in content && DOC_OPEN !in content) return listOf(MessagePart.Text(content))
    val parts = mutableListOf<MessagePart>()
    var rest = content
    while (true) {
        val mStart = rest.indexOf(MARKER_OPEN)
        val qStart = rest.indexOf(QUOTE_OPEN)
        val dStart = rest.indexOf(DOC_OPEN)
        val start = listOf(mStart, qStart, dStart).filter { it >= 0 }.minOrNull() ?: break
        if (start == dStart) {
            // Whatever is inside an attached text stays text, markers included.
            val nameEnd = rest.indexOf(MARKER_CLOSE, start + DOC_OPEN.length)
            val close = if (nameEnd < 0) -1 else rest.indexOf(DOC_CLOSE, nameEnd)
            if (close < 0) break
            if (start > 0) parts += MessagePart.Text(rest.substring(0, start))
            parts += MessagePart.Document(rest.substring(start + DOC_OPEN.length, nameEnd),
                rest.substring(nameEnd + 1, close).removePrefix("\n").removeSuffix("\n").replace(INERT_BRACKET, BRACKET))
            rest = rest.substring(close + DOC_CLOSE.length)
            continue
        }
        val isQuote = start == qStart
        val openLen = if (isQuote) QUOTE_OPEN.length else MARKER_OPEN.length
        val end = rest.indexOf(MARKER_CLOSE, start + openLen)
        if (end < 0) break
        if (start > 0) parts += MessagePart.Text(rest.substring(0, start))
        val body = rest.substring(start + openLen, end)
        if (isQuote) {
            parseQuoteMarker(body)?.let { parts += MessagePart.Quote(it) }
        } else {
            val fields = body.split('|')
            parts += MessagePart.Media(fields.getOrElse(0) { "" }, fields.getOrElse(1) { "file" }, fields.getOrNull(2)?.toLongOrNull() ?: 0L)
        }
        rest = rest.substring(end + 1)
    }
    if (rest.isNotEmpty()) parts += MessagePart.Text(rest)
    return parts
}

/** Message text for exports and search: attachments and quotes become readable notes instead of raw markers. */
internal fun plainMessage(content: String): String = splitMedia(content).joinToString("") {
    when (it) {
        is MessagePart.Text -> it.text
        is MessagePart.Media -> "[вложение: ${it.name}]"
        is MessagePart.Quote -> "> ${it.quote.excerpt.replace('\n', ' ')}\n"
        is MessagePart.Document -> "[${it.name}]\n${it.body}"
    }
}.trim()

/** Expands embedded self-quote markers for LLM requests (used on direct/Cloud GPU chat completion paths). */
internal fun expandQuotesForLlm(content: String, history: List<ChatMessageRecord>): String {
    if (QUOTE_OPEN !in content) return content
    val assistantRows = history.filter { it.role == "assistant" }
    val sb = StringBuilder()
    splitMedia(content).forEach { part ->
        when (part) {
            is MessagePart.Text -> sb.append(part.text)
            is MessagePart.Media -> sb.append(mediaMarker(part.id, part.name, part.size))
            is MessagePart.Document -> sb.append(docBlock(part.name, part.body))
            is MessagePart.Quote -> {
                val source = part.quote
                source.contextSnippet?.takeIf { it.startsWith("gen:") }?.removePrefix("gen:")?.let { made ->
                    val file = made.substringBefore("|seed:")
                    val seed = made.substringAfter("|seed:", "").takeIf { it.isNotEmpty() }?.let { ", seed $it" }.orEmpty()
                    sb.append("[Пользователь хочет изменить то, что ты создал: «${source.excerpt}» (файл $file$seed). ")
                    sb.append("Вызови generate_media: возьми этот промпт, оставь тот же seed, если правка небольшая, и измени только то, о чём просит пользователь.]\n")
                    return@forEach
                }
                val idx = assistantRows.indexOfFirst { it.id == source.messageId }
                val body = assistantRows.getOrNull(idx)?.content.orEmpty()
                fun normalize(text: String) = text.replace("**", "").replace("`", "").replace(Regex("\\s+"), " ").trim()
                if (idx < 0 || normalize(source.excerpt).isEmpty() || normalize(source.excerpt) !in normalize(body)) {
                    sb.append("[Цитата пользователя, источник не подтверждён]\n> «${source.excerpt}»\n")
                    return@forEach
                }
                val q = buildPendingQuote(source.messageId, body, source.excerpt, source.section)
                val where = when {
                    idx >= 0 && idx == assistantRows.lastIndex -> "твой предыдущий ответ"
                    idx >= 0 -> "твой более ранний ответ №${idx + 1} выше"
                    else -> "твой предыдущий ответ выше"
                }
                val sec = q.section?.let { ", раздел «$it»" }.orEmpty()
                sb.append("[Контекст цитаты: пользователь выделил фрагмент из ТВОЕГО собственного ответа ($where$sec):\n")
                sb.append("> «${q.excerpt}»\n")
                q.contextSnippet?.let { sb.append("Окружающий контекст твоего ответа: «$it»\n") }
                sb.append("Отвечай с учётом того, что этот фрагмент написал именно ты в указанном месте.]\n")
            }
        }
    }
    return sb.toString().trim()
}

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

// A 30 ms window of signed little-endian PCM. Map -55…-9 dBFS to the visual range.
internal fun pcmLevel(pcm: ByteArray, count: Int): Float {
    val samples = count / 2
    if (samples == 0) return 0f
    var sum = 0.0
    repeat(samples) { i ->
        val sample = (pcm[i * 2].toInt() and 255) or (pcm[i * 2 + 1].toInt() shl 8)
        sum += sample * sample
    }
    val db = 10.0 * kotlin.math.log10((sum / samples).coerceAtLeast(1.0) / (32768.0 * 32768.0))
    return ((db + 55) / 46).toFloat().coerceIn(0f, 1f)
}
