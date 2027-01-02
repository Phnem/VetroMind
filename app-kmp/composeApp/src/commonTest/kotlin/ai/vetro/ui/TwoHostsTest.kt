package ai.vetro.ui

import ai.vetro.ui.components.RenderedBlock
import ai.vetro.ui.components.clock
import ai.vetro.ui.components.parseChatMarkdown
import ai.vetro.ui.components.readable
import ai.vetro.ui.components.worthShow
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class TwoHostsTest {
    private fun words(n: Int) = List(n) { "слово" }.joinToString(" ")
    private fun steps(tps: String) = "```vetro-steps\n{\"steps\":[],\"tps\":$tps}\n```\n\n"

    @Test
    fun aLocalModelMustBeFasterThanFifteenTokens() {
        assertTrue(worthShow(steps("15.1") + words(200), "qwen"))
        assertFalse(worthShow(steps("15.0") + words(200), "qwen"))
        assertFalse(worthShow(steps("null") + words(200), "qwen"))
        assertFalse(worthShow(words(200), "qwen"))
        for (id in listOf("api:openrouter:x", "vast:7", "runpod:a", "colab:b", "tpu:c")) assertTrue(worthShow(words(200), id), id)
        assertFalse(worthShow(words(200), "apiary"))
    }

    @Test
    fun aShortAnswerHasNoButton() {
        assertFalse(worthShow(words(179), "api:x"))
        assertTrue(worthShow(words(180), "api:x"))
        assertTrue(worthShow(List(4) { "## Часть\n" + words(12) }.joinToString("\n\n"), "api:x"))
        assertFalse(worthShow(List(3) { words(12) }.joinToString("\n\n"), "api:x"))
        assertFalse(worthShow(List(9) { "Да." }.joinToString("\n\n"), "api:x"))
    }

    @Test
    fun codeAndTablesAreNotProse() {
        assertFalse(worthShow("Вот код:\n\n```kotlin\n${words(400)}\n```", "api:x"))
        assertFalse(worthShow(List(60) { "| один | два | три | четыре |" }.joinToString("\n"), "api:x"))
    }

    @Test
    fun aFinishedConversationIsACardAndNotText() {
        val saved = words(200) + "\n\n```vetro-show\n{\"chat\":\"c1\",\"lang\":\"ru\",\"ms\":50160,\"path\":\"generated/show-1.opus\"}\n```"
        assertFalse(worthShow(saved, "api:x"))
        assertEquals(words(200), readable(saved))
        val card = parseChatMarkdown(saved).filterIsInstance<RenderedBlock.Show>().single().show
        assertEquals(listOf("c1", "generated/show-1.opus", "50160"), listOf(card.chat, card.path, card.ms.toString()))
        assertEquals("0:50", clock(card.ms))
    }
}
