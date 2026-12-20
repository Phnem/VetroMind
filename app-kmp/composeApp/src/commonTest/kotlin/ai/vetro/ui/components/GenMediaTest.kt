package ai.vetro.ui.components

import ai.vetro.model.GenProgress
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class GenMediaTest {
    private val message = "Вот рисунок.\n\n" +
        "```vetro-gen\n{\"chat\":\"c1\",\"path\":\"generated/ab12.png\",\"kind\":\"image\",\"width\":864,\"height\":576,\"prompt\":\"снежный домик\",\"seed\":42,\"model\":\"qwen\",\"ms\":82000}\n```"

    @Test
    fun savedBlockBecomesAMediaCardWithItsProportions() {
        val block = parseChatMarkdown(message).filterIsInstance<RenderedBlock.GenMedia>().single().gen
        assertEquals("generated/ab12.png", block.path)
        assertEquals(1.5f, block.aspect)
        assertEquals(42L, block.seed)
        assertFalse(block.isVideo)
    }

    @Test
    fun copiedTextDoesNotCarryTheBlock() {
        assertEquals("Вот рисунок.", readable(message))
    }

    @Test
    fun aBrokenBlockIsNotACard() {
        val blocks = parseChatMarkdown("```vetro-gen\nне json\n```")
        assertTrue(blocks.none { it is RenderedBlock.GenMedia })
    }

    @Test
    fun percentRisesThroughTheStages() {
        fun at(stage: String, p: Float? = null, status: String = "run") = genOverall(GenProgress(stage = stage, progress = p, status = status))
        assertNull(at("prepare"))
        assertNull(at("download", .4f))
        val steps = listOf(at("loading", .5f), at("encoding"), at("sampling", 0f), at("sampling", .5f), at("sampling", 1f), at("decoding"), at("saving"), at("done", status = "done"))
        assertTrue(steps.all { it != null })
        val values = steps.map { it!! }
        assertEquals(values.sorted(), values)
        assertEquals(1f, values.last())
        assertNull(at("sampling", .5f, status = "error"))
    }

    @Test
    fun aspectIsKeptWithinReason() {
        assertEquals(4f, GenProgress(width = 4000, height = 100).aspect)
        assertNotNull(GenProgress(width = 0, height = 0).aspect)
    }
}
