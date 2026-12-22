package ai.vetro.ui.screens

import ai.vetro.*
import ai.vetro.model.ChatMessageRecord
import kotlin.test.*

class CanvasSpeechTest {
    @Test fun selectedPathAndLiveVersions() {
        val msg = ChatMessageRecord("1","c","assistant","```html page.html\nA\n```")
        val items = artifacts(listOf(msg.copy(role = "user"), msg), "```html page.html\nB\n```\n```rust\nC\n```")
        assertEquals(listOf("A","B"), items.map { it.source })
        assertEquals(setOf("page.html"), items.map { it.name }.toSet())
        assertEquals(listOf("  X","- A","+ B"), lineDiff("X\nA","X\nB"))
        assertEquals("<svg>", streamingArtifacts("```svg\n<svg>").single().source)
        assertTrue(artifacts(emptyList(),"```svg\nincomplete").isEmpty())
    }

    @Test fun narrationSkipsCodeAndPreservesUnicode() {
        val sample = "x".repeat(1599) + "🙂"
        assertEquals(sample, speechParts("```html\nsecret()\n```\n$sample").joinToString(""))
        assertEquals(listOf("visit site"), speechParts("visit [site](https://example.org)"))
        val pause = SpeechPause()
        assertFalse(pause.ended(0f,3000))
        repeat(4) { assertFalse(pause.ended(.5f, 3050L + it*30)) }
        assertFalse(pause.ended(.1f,4000))
        assertTrue(pause.ended(.1f,4650))
    }
}
