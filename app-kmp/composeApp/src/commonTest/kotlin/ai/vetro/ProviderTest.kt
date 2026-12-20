package ai.vetro

import ai.vetro.model.*
import kotlinx.serialization.json.Json
import kotlin.test.*

class ProviderTest {
    @Test fun autoDetectionDoesNotGuessForSharedPrefixes() {
        assertEquals("openrouter", detectProvider("  sk-or-v1-example  "))
        assertEquals("anthropic", detectProvider("sk-ant-api03-example"))
        assertEquals("openai", detectProvider("sk-proj-example"))
        assertEquals("gemini", detectProvider("AIzaExample"))
        assertNull(detectProvider("sk-ambiguous"))
        assertNull(detectProvider("opaque"))
    }

    @Test fun onlyActiveSelectionsAreRoutableAndNamesCannotCollide() {
        val a = Json.decodeFromString<ApiAccount>("""{
            "id":"first","provider":"openrouter","active":true,
            "models":[{"id":"a/m:free","name":"M","context":8192},{"id":"b","name":"B","context":0}],
            "selected":["a/m:free"]
        }""")
        val b = a.copy(id = "second", active = false)
        val c = a.copy(id = "third", provider = "groq")
        val sources = listOf(a, b, c)
        assertEquals(2, sources.chatModels().size)
        assertEquals(a, sources.chatModel("api:first:a/m:free")?.first)
        assertNull(sources.chatModel("api:first:b"))
        assertNull(sources.chatModel("api:second:a/m:free"))
        assertNull(sources.chatModel("local"))
        assertEquals(c, sources.chatModel(c.route("a/m:free"))?.first)
        assertNull(listOf(a.copy(active = false), b.copy(active = true)).chatModel(a.route("a/m:free")))
    }
}
