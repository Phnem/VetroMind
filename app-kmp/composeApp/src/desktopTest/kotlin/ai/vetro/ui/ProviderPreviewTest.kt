package ai.vetro.ui

import ai.vetro.model.ApiAccount
import ai.vetro.model.ApiModel
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.*
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import java.io.File
import kotlin.test.*

class ProviderPreviewTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun mobileSources() = runBlocking {
        val client = VetroHostClient()
        try {
            val library = ProviderLibrary(client, this)
            val models = (1..6).map { ApiModel("org/model-$it:free", "Model $it", 65536) }
            val a = ApiAccount("fa123", "openrouter", true, models, listOf(models[3].id))
            library.change { listOf(a, a.copy(id = "b9856", active = false)) }
            yield()
            assertEquals(2, library.sources.size)
            for (id in listOf("keys", "sources", "catalog")) {
                val scene = ImageComposeScene(width = 360, height = 780) {
                    CompositionLocalProvider(LocalStrings provides RuStrings) {
                        VetroTheme(darkTheme = true) {
                            VetroAtmosphericCanvas {
                                when (id) {
                                    "keys" -> Box(Modifier.padding(16.dp)) { ProviderSettings(library) }
                                    "sources" -> ProviderLibraryScreen(library, {}) { error("Unexpected HF") }
                                    else -> ProviderCatalog(library, a) {}
                                }
                            }
                        }
                    }
                }
                try {
                    scene.render().use { image ->
                        image.encodeToData()!!.use { data ->
                            File("build/reports/vetro-api-$id.png").apply {
                                parentFile.mkdirs()
                                writeBytes(data.bytes)
                            }
                        }
                    }
                } finally {
                    scene.close()
                }
            }
        } finally {
            client.close()
        }
    }
}
