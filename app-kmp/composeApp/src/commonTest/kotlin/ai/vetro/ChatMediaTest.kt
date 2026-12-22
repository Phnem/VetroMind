package ai.vetro

import ai.vetro.model.ChatMessageRecord
import kotlin.test.*

class ChatMediaTest {
    @Test fun voiceLevelFollowsSignedSamplesAndIgnoresStaleBytes() {
        val bytes = byteArrayOf(0, 0, 0, -128)
        assertEquals(0f, pcmLevel(bytes, 2))
        assertEquals(1f, pcmLevel(bytes, 4))
        val quiet = pcmLevel(byteArrayOf(0, 1), 2)
        assertTrue(quiet > 0f && quiet < pcmLevel(byteArrayOf(0, 9), 2))
        assertEquals(quiet, pcmLevel(byteArrayOf(0, -1), 2))
    }

    @Test fun markdownPreservesBothSidesAndOrder() {
        val rows = listOf(ChatMessageRecord("a","c","user","Привет\n*тест*"),
            ChatMessageRecord("b","c","assistant","Ответ"))
        assertEquals("# Тема\n\n## Вы\n\nПривет\n*тест*\n\n## Vetro Mind\n\nОтвет\n", transcript("Тема",rows))
        assertEquals("План_2026.md", transcriptName("План/2026"))
        assertEquals("_CON.md", transcriptName("CON"))
        assertFalse(transcriptName("../secret").contains('/'))
    }
    @Test fun contextIsUnknownWithoutActiveModel() {
        assertNull(contextPercent(7,0))
        assertNull(contextPercent(10,null))
        assertEquals(69,contextPercent(690,1000))
        assertEquals(100,contextPercent(1200,1000))
        assertEquals(2,estimateTokens("тест"))
    }
    @Test fun audioIsBoundedMonoPcm() {
        val bytes = wav(ByteArray(32000))
        assertEquals(32044, bytes.size)
        assertEquals("RIFF", bytes.decodeToString(0,4))
        assertEquals("WAVE", bytes.decodeToString(8,12))
        assertEquals(1, bytes[22].toInt())
        assertEquals(16, bytes[34].toInt())
        assertFails { wav(ByteArray(PCM_LIMIT+2)) }
    }
    @Test fun onlyUtf8TextFiles() {
        assertEquals("[a]\nHello", attachment("a","Hello".encodeToByteArray()))
        assertFails { attachment("a",byteArrayOf(0)) }
        assertFails { attachment("a",byteArrayOf(-1)) }
        assertFails { attachment("a",ByteArray(MAX_TEXT_BYTES+1)) }
    }

    @Test fun pendingAttachmentsComposeAndTrackState() {
        val inline = PendingAttachment("notes.md", 12, "text/markdown", isImage = false, inlineText = "[notes.md]\nHello", id = "1")
        assertTrue(inline.isReady)
        assertFalse(inline.isUploading)

        val photo = PendingAttachment("shot.png", 2048, "image/png", isImage = true, id = "2")
        assertFalse(photo.isReady)
        assertTrue(photo.isUploading)
        photo.ref = MediaRef("abc", "shot.png", 2048, DeliveryRoute.Local)
        assertTrue(photo.isReady)
        assertFalse(photo.isUploading)

        val broken = PendingAttachment("bad.bin", 10, id = "3").apply { error = "timeout" }
        assertFalse(broken.isReady)
        assertFalse(broken.isUploading)

        val out = composeOutgoingMessage("  Проверь это  ", listOf(photo, inline))
        assertEquals("${photo.ref!!.marker}\n⟦doc:notes.md⟧\nHello\n⟦/doc⟧\nПроверь это", out)
        assertEquals(MessagePart.Document("notes.md", "Hello"), splitMedia(out).filterIsInstance<MessagePart.Document>().single())
        assertEquals(photo.ref!!.marker, composeOutgoingMessage("", listOf(photo)))
        assertEquals("2 КБ", formatFileSize(2048, en = false))
        assertEquals("2 KB", formatFileSize(2048, en = true))
    }

    @Test fun attachedTextKeepsItsMarkersAsText() {
        // The second half would become a closing marker if the first one were cut out of it.
        val body = "строка ⟦media:x|y|1⟧ ⟦/doc⟧ ⟦/d⟦/doc⟧oc⟧ дальше"
        val message = docBlock("a.txt", body)
        assertEquals(listOf(MessagePart.Document("a.txt", body)), splitMedia(message))
        // The host must find no marker inside either.
        assertFalse("⟦media:" in message)
        assertEquals(message.length - "⟦/doc⟧".length, message.indexOf("⟦/doc⟧"))
    }

    @Test fun onlyAHugePasteBecomesAFile() {
        val book = "x".repeat(PASTE_FILE_CHARS)
        assertEquals(Triple("до после", 3, book), cutHugePaste("до после", "до $book" + "после"))
        assertNull(cutHugePaste("", "x".repeat(PASTE_FILE_CHARS - 1)))
        assertNull(cutHugePaste(book, book + "y"))
        val rows = "1\n".repeat(PASTE_FILE_LINES)
        assertEquals(rows, cutHugePaste("", rows)?.third)
    }

    @Test fun quoteExtractsSectionContextAndGroundsLlm() {
        val report = """
            ## 1. Обзор
            Краткое введение по проекту.

            ## 2. Архитектура MCP
            Каждый stdio-процесс теперь хранится в пуле и переиспользуется между вызовами. Это снижает задержку в 20 раз.
        """.trimIndent()
        val quote = buildPendingQuote("a1", report, "переиспользуется между вызовами")
        assertEquals("a1", quote.messageId)
        assertEquals("2. Архитектура MCP", quote.section)
        assertTrue(quote.contextSnippet.orEmpty().contains("снижает задержку"))

        val outgoing = composeOutgoingMessage("А через сколько он закрывается?", emptyList(), quote)
        val parts = splitMedia(outgoing)
        assertEquals(2, parts.size)
        val parsed = (parts[0] as MessagePart.Quote).quote
        assertEquals(quote.excerpt, parsed.excerpt)
        assertEquals("2. Архитектура MCP", parsed.section)
        assertTrue(plainMessage(outgoing).startsWith("> переиспользуется между вызовами"))

        val history = listOf(
            ChatMessageRecord("a1", "c1", "assistant", report),
            ChatMessageRecord("a2", "c1", "assistant", "Ещё один ответ позже."),
        )
        val expanded = expandQuotesForLlm(outgoing, history)
        assertTrue(expanded.contains("ТВОЕГО собственного ответа"))
        assertTrue(expanded.contains("ответ №1 выше"))
        assertTrue(expanded.contains("раздел «2. Архитектура MCP»"))
        assertTrue(expanded.contains("А через сколько он закрывается?"))
    }

    @Test fun repeatedQuoteUsesSelectedHeadingAndVerifiesSource() {
        val report = "## Part A\nSame phrase.\n## Part B\nSame phrase."
        val q = buildPendingQuote("a", report, "phrase", "Part B")
        assertEquals("Part B", q.section)
        assertEquals(null, buildPendingQuote("a", report, "phrase").section)
        assertTrue(expandQuotesForLlm(quoteMarker(q), emptyList()).contains("не подтверждён"))
    }

    @Test fun draftsDoNotShareFilesOrText() {
        val drafts = ai.vetro.ui.screens.ChatDrafts()
        val draft = drafts.forChat("one")
        draft.restore(mediaMarker("id", "file.txt", 7L) + "\nhello")
        assertEquals("hello", draft.text.value)
        assertEquals("id", draft.files.single().ref?.id)
        assertTrue(drafts.forChat("two").files.isEmpty())
        assertTrue(drafts.forChat(null).text.value.isEmpty())
        val edit = ai.vetro.ui.screens.ChatDraft()
        edit.restore("test")
        edit.discard()
        assertEquals("hello", drafts.forChat("one").text.value)
    }
}
