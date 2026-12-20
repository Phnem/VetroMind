package ai.vetro.ui

import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.VoiceRecordingPanel
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.*

class VoicePreviewTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun vocabularySheetContent() {
        val fixture = ai.vetro.net.VetroHostClient.VoiceDictionary(listOf("vetro"), listOf("ветро майнд → Vetro Mind"),
            mapOf("vetro" to listOf("Kotlin","Rust","Vetro Mind"), "data-ai" to listOf("TensorFlow","PyTorch","GGUF")))
        val scene = ImageComposeScene(width = 360, height = 810) {
            CompositionLocalProvider(LocalStrings provides RuStrings) {
                VetroTheme(darkTheme = true) {
                    androidx.compose.material3.Surface(color = androidx.compose.ui.graphics.Color(0xff18181a)) {
                        androidx.compose.foundation.layout.Column(Modifier.padding(18.dp),
                            verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(14.dp)) {
                            ai.vetro.ui.screens.DictionaryEditor(fixture) { _, _ -> }
                        }
                    }
                }
            }
        }
        try {
            scene.render().use { image ->
                image.encodeToData()!!.use { data ->
                    File("build/reports/voice-dictionary.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
                }
            }
        } finally { scene.close() }
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun renderRecordingLevels() {
        fun render(name: String, amplitude: Float): ByteArray {
            val scene = ImageComposeScene(width = 720, height = 344, density = Density(2f)) {
                CompositionLocalProvider(LocalStrings provides RuStrings) {
                    VetroTheme(darkTheme = true) {
                        Box(Modifier.padding(12.dp).clip(RoundedCornerShape(30.dp))) {
                            VoiceRecordingPanel({ amplitude }, false, {}, {})
                        }
                    }
                }
            }
            try {
                repeat(48) { scene.render(it * 16_666_667L).close() }
                val bytes = scene.render(800_000_000L).use { it.encodeToData()!!.use { data -> data.bytes } }
                File("build/reports/voice-$name.png").apply { parentFile.mkdirs(); writeBytes(bytes) }
                return bytes
            } finally { scene.close() }
        }
        val silent = render("silent", 0f)
        assertFalse(silent.contentEquals(render("active", .82f)))
    }
}
