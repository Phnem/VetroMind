package ai.vetro.net

import ai.vetro.model.InferenceQueue
import kotlinx.serialization.json.Json
import kotlin.test.*

class InferenceTest {
    @Test
    fun readsQueueWithoutPrompts() {
        val json = Json { ignoreUnknownKeys = true }
        val queue = json.decodeFromString<InferenceQueue>(
            """{"serial":true,"memory_pressure":false,"jobs":[
              {"id":"a","model_id":"test","source":"chat","status":"running","response_bytes":158,"submitted_at_ms":0}
            ]}"""
        )
        assertTrue(queue.serial)
        assertEquals(158L, queue.jobs.single().responseBytes)
    }

    @Test
    fun handlesContentAndNulls() {
        assertEquals("текст", decodeDelta("""{"choices":[{"delta":{"content":"текст"}}]}"""))
        assertNull(decodeDelta("""{"choices":[{"delta":{"content":null}}]}"""))
        assertNull(decodeDelta("""{"choices":[]}"""))
    }

    @Test
    fun cancellationIsDistinctFromAnUpstreamError() {
        assertFailsWith<GenerationCancelled> { decodeDelta("""{"error":{"code":"cancelled"}}""") }
        assertFailsWith<IllegalStateException> { decodeDelta("""{"error":{"message":"failed"}}""") }
    }
}
