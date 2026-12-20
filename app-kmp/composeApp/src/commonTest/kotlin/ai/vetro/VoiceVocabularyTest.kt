package ai.vetro

import ai.vetro.model.importVoiceEntries
import ai.vetro.model.voiceEntries
import kotlin.test.*

class VoiceVocabularyTest {
    @Test fun pasteAndMerge() {
        assertEquals(listOf("Vetro Mind", "UI Kit", "Rust", "Котлин → Kotlin"),
            importVoiceEntries("vetro mind, UI Kit\nRust, RUST\nКотлин => Kotlin", listOf("Vetro Mind")))
        assertFails { voiceEntries("word\nWORD") }
        assertFails { voiceEntries("слово => ") }
        assertFails { voiceEntries("a => b => c") }
        assertEquals(emptyList(), voiceEntries(" \n "))
    }

    @Test fun jsonExports() {
        val typeWhisper = """[{"Original":"вы три","Replacement":"V3","EntryType":1},
            {"Original":"ignored","IsEnabled":false},{"Original":"pattern","IsRegex":true},
            {"Original":"exact","CaseSensitive":true},{"Original":"Vetro Mind","EntryType":0}]"""
        assertEquals(listOf("вы три → V3","Vetro Mind"),importVoiceEntries(typeWhisper, emptyList()))
        assertEquals(listOf("KMP"), importVoiceEntries("""{"custom_words":["KMP"],"other":"private"}""", emptyList()))
        assertFails { importVoiceEntries("""{"other":"private"}""", emptyList()) }
    }

    @Test fun yamlHotwordsOnly() {
        val yaml = "whisper:\n  hotwords:\n    - 'Qwen'\n    - Claude Code\n  other: private"
        assertEquals(listOf("Qwen","Claude Code"),importVoiceEntries(yaml, emptyList()))
        assertEquals(listOf("API","CUDA"),importVoiceEntries("hotwords: [API, CUDA]", emptyList()))
        assertFails { importVoiceEntries("key: private", emptyList()) }
    }
}
