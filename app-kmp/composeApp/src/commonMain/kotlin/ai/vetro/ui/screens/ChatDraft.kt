package ai.vetro.ui.screens

import ai.vetro.*
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf

internal class ChatDraft {
    val text = mutableStateOf("")
    val quote = mutableStateOf<PendingQuote?>(null)
    val files = mutableStateListOf<PendingAttachment>()

    fun restore(message: String) {
        val parts = splitMedia(message)
        text.value = parts.filterIsInstance<MessagePart.Text>().joinToString("\n") { it.text.trim() }.trim()
        quote.value = parts.filterIsInstance<MessagePart.Quote>().firstOrNull()?.quote
        parts.filterIsInstance<MessagePart.Document>().forEach { doc ->
            files.add(PendingAttachment(doc.name, doc.body.encodeToByteArray().size.toLong(), "text/plain",
                inlineText = doc.body))
        }
        parts.filterIsInstance<MessagePart.Media>().forEach { media ->
            files.add(PendingAttachment(media.name, media.size).apply {
                ref = MediaRef(media.id, media.name, media.size, DeliveryRoute.Local)
            })
        }
    }
    fun discard() {
        files.forEach { it.job?.cancel() }
        files.clear()
        quote.value = null
        text.value = ""
    }
}

internal class ChatDrafts {
    private val drafts = mutableMapOf<Pair<String?, String?>, ChatDraft>()
    fun forChat(id: String?, projectId: String? = null) =
        drafts.getOrPut(id to projectId.takeIf { id == null }) { ChatDraft() }
}
