package ai.vetro

import ai.vetro.model.ChatMessageRecord
import kotlin.test.*

class ChatMediaTest {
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
}
