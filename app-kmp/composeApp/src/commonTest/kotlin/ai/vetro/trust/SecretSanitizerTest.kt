package ai.vetro.trust

import kotlin.test.Test
import kotlin.test.assertEquals

class SecretSanitizerTest {
    private val key = "sk-" + "1234567890abcdefghijklmnop"

    @Test
    fun findsKeysNextToCyrillicPunctuationAndPaths() {
        listOf("ааааа  $key", "Вот ключ: $key.", "path/$key").forEach { text ->
            val span = SecretSanitizer.scan(text).single()
            assertEquals(key, text.substring(span.start, span.end), text)
        }
    }

    @Test
    fun hidesEverythingAfterAKey() {
        val aws = "AKIA" + "IOSFODNN7EXAMPLE"
        val tail = "b".repeat(24)
        listOf("$key/sk-$tail", "$aws/$tail", "$key.$tail").forEach { text ->
            val span = SecretSanitizer.scan(text).single()
            assertEquals(text, text.substring(span.start, span.end), text)
        }
    }
}
