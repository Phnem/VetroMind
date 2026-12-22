package ai.vetro

import kotlinx.coroutines.*
import kotlin.test.*

class SpeechNarrationTest {
    @Test fun serviceBlocksCodeTablesAndAddressesAreNotRead() {
        val reply = """
            ```vetro-steps
            {"steps":[1]}
            ```

            # План

            Сначала откройте **настройки**. Потом `нажмите` «Сохранить».

            | a | b |
            |---|---|
            | 1 | 2 |

            - первый пункт
            - второй пункт

            ```kotlin
            secret()
            ```
            Подробности: https://example.org/docs и [справка](https://example.org/help).
        """.trimIndent()
        val text = speechParts(reply).joinToString(" ")
        for (hidden in listOf("steps", "secret", "|", "https", "**", "`", "#")) assertFalse(hidden in text, hidden)
        assertTrue("План." in text)
        assertTrue("Сначала откройте настройки." in text)
        assertTrue("первый пункт." in text && "второй пункт." in text)
        assertTrue("справка" in text)
    }

    @Test fun soundStartsWithAShortFragmentAndNoFragmentIsHuge() {
        val sentence = "Это довольно длинное предложение для проверки разбиения на фразы. "
        val parts = speechParts(sentence.repeat(30))
        assertTrue(parts.first().length <= 170, parts.first().length.toString())
        assertTrue(parts.all { it.length <= 360 }, parts.maxOf { it.length }.toString())
        assertEquals(sentence.repeat(30).trim().replace(Regex("\\s+"), " "), parts.joinToString(" "))
    }

    @Test fun aLongWordlessRunIsCutWithoutSplittingASurrogatePair() {
        val sample = "x".repeat(359) + "🙂" + "y".repeat(40)
        val parts = speechParts(sample)
        assertEquals(sample, parts.joinToString(""))
        for (part in parts) {
            assertFalse(part.last().isHighSurrogate())
            assertFalse(part.first().isLowSurrogate())
        }
    }

    @Test fun theVoiceFollowsTheScriptOfTheText() {
        assertEquals("ru", speechLang("Откройте настройки и включите голос", "en"))
        assertEquals("en", speechLang("Open the settings and enable the voice", "ru"))
        assertEquals("ru", speechLang("Установи пакет npm install left-pad глобально", "en"))
        assertEquals("en", speechLang("OK", "en"))
        assertEquals("ru", speechLang("12 + 30 = 42", "ru"))
    }

    @Test fun theNextFragmentIsPreparedWhileTheCurrentOneIsPlaying() = runBlocking {
        val secondStarted = CompletableDeferred<Unit>()
        val played = mutableListOf<String>()
        withTimeout(3000) {
            narrate(listOf("one", "two", "three"),
                synthesize = { part ->
                    if (part == "two") secondStarted.complete(Unit)
                    part.encodeToByteArray()
                },
                play = { wav ->
                    val part = wav.decodeToString()
                    // Playing the first fragment can only finish once the second is already being made.
                    if (part == "one") secondStarted.await()
                    played += part
                })
        }
        assertEquals(listOf("one", "two", "three"), played)
    }

    @Test fun cancellingStopsPlaybackAndFurtherSynthesis() = runBlocking {
        val made = mutableListOf<String>()
        val playing = CompletableDeferred<Unit>()
        var stopped = false
        val job = launch {
            narrate(listOf("a", "b", "c", "d"),
                synthesize = { made += it; it.encodeToByteArray() },
                play = {
                    playing.complete(Unit)
                    try { awaitCancellation() } finally { stopped = true }
                })
        }
        withTimeout(3000) { playing.await() }
        job.cancelAndJoin()
        assertTrue(stopped)
        assertTrue(made.size <= 2, made.toString())
    }

    @Test fun aFailedSynthesisEndsTheReadingWithTheError() = runBlocking {
        val played = mutableListOf<String>()
        val failure = assertFailsWith<IllegalStateException> {
            narrate(listOf("ok", "bad", "never"),
                synthesize = { if (it == "bad") error("host offline") else it.encodeToByteArray() },
                play = { played += it.decodeToString() })
        }
        assertEquals("host offline", failure.message)
        assertTrue("never" !in played)
    }

    @Test fun aFailedPlayerStopsTheSynthesisBehindIt() = runBlocking {
        val made = mutableListOf<String>()
        assertFailsWith<IllegalStateException> {
            narrate(List(10) { "p$it" },
                synthesize = { made += it; it.encodeToByteArray() },
                play = { error("no audio device") })
        }
        assertTrue(made.size <= 3, made.toString())
    }
}
