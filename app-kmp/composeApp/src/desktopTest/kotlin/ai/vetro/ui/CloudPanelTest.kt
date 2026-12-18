package ai.vetro.ui

import ai.vetro.model.CloudSessionRecord
import ai.vetro.model.CloudSessionStats
import ai.vetro.model.CloudSessionsResponse
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.screens.CloudPanel
import ai.vetro.ui.components.ember
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.*

class CloudPanelTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun rendersBothThemesWithoutProviderRequests() {
        val client = VetroHostClient("http://127.0.0.1:1")
        val target = "example/Llama-8B-GGUF" to "Llama-8B-Q4_K_M.gguf"
        val fixture = CloudSessionRecord(
            externalId = "123456", id = "test", provider = "runpod",
            modelId = target.first + "/" + target.second,
            gpuName = "RTX 4090", hourlyRateUsd = 0.45, timeLimitMinutes = 60,
            status = "running", expiresAtMs = System.currentTimeMillis() + 3_600_000L,
        )
        try {
            for ((width, dark) in listOf(360 to false, 740 to true)) {
                val scene = ImageComposeScene(width = width, height = if (dark) 824 else 1040) {
                    VetroTheme(darkTheme = dark) {
                        Column(Modifier.fillMaxSize().ember().padding(12.dp),
                            verticalArrangement = Arrangement.spacedBy(16.dp)) {
                            for (session in listOf(null, fixture)) {
                                CloudPanel(client, target, CloudSessionsResponse(listOfNotNull(session),
                                    stats = mapOf("test" to CloudSessionStats(12, 45.7, 0.032))),
                                    true, false, true, {}, {}, {}, {}, true)
                            }
                        }
                    }
                }
                try {
                    scene.render().use { image ->
                        image.encodeToData()!!.use { data ->
                            assertTrue(data.bytes.isNotEmpty())
                            File("build/reports/cloud-panel-$width.png").apply {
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
