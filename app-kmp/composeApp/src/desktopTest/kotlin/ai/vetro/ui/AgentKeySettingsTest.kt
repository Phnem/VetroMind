package ai.vetro.ui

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
import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import java.io.File
import java.net.InetSocketAddress
import kotlin.test.*

class AgentKeySettingsTest {
    private val key = "vak_" + "0123456789abcdef".repeat(4)
    private val tools = """[
        {"name":"start_task","description":"Give the harness a task.",
         "inputSchema":{"type":"object","properties":{"text":{"type":"string"},"model":{"type":"string"}},"required":["text"]}},
        {"name":"list_tasks","description":"Tasks running now.","inputSchema":{"type":"object","properties":{},"required":[]}},
        {"name":"new_tool","description":"Added later by the daemon.","inputSchema":{"type":"object","properties":{}}}
    ]"""

    @Test fun whatIsCopiedForAnAgentNeverCarriesTheKey() {
        val mcp = "http://127.0.0.1:1/agent/mcp"
        for (text in listOf(agentMcpConfig(mcp), agentMcpCommand(mcp), agentInstructions("http://127.0.0.1:1", mcp))) {
            assertTrue(mcp in text, text)
            assertTrue("VETRO_API_KEY" in text, text)
            assertFalse("vak_" in text, text)
        }
        assertTrue("Bearer \${VETRO_API_KEY}" in agentMcpConfig(mcp))
        Json.parseToJsonElement(agentMcpConfig(mcp))
        assertEquals("vak_••••••••cdef", maskedKey(key))
    }

    @Test fun theToolListIsInTheLanguageOfTheScreen() {
        val parsed = Json.parseToJsonElement(tools).jsonArray
        assertEquals(
            listOf(
                AgentTool("start_task", "Дать харнессу задачу", "text*, model"),
                AgentTool("list_tasks", "Идущие задачи", ""),
                AgentTool("new_tool", "Added later by the daemon.", ""),
            ),
            agentTools(parsed, en = false),
        )
        assertEquals("Give the harness a task.", agentTools(parsed, en = true).first().about)
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun thePageDrawsTheKeyAndTheMcpServer(): Unit = runBlocking {
        var asked = 0
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/api/v1/agent-key") { exchange ->
            asked++
            val body = ("""{"endpoint":"http://127.0.0.1:11435","mcp":"http://127.0.0.1:11435/agent/mcp",""" +
                """"enabled":true,"network":false,"lan":[],"key":"$key","tools":$tools}""").encodeToByteArray()
            exchange.responseHeaders.add("Content-Type", "application/json")
            exchange.sendResponseHeaders(200, body.size.toLong())
            exchange.responseBody.use { it.write(body) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:${server.address.port}")
        val scene = ImageComposeScene(width = 390, height = 1500) {
            CompositionLocalProvider(LocalStrings provides RuStrings) {
                VetroTheme(darkTheme = true) {
                    VetroAtmosphericCanvas {
                        Box(Modifier.padding(16.dp)) { AgentKeySettings(client, local = true, onToast = {}) }
                    }
                }
            }
        }
        try {
            repeat(30) { frame ->
                scene.render(frame * 100_000_000L).close()
                delay(50)
            }
            assertEquals(1, asked)
            scene.render(4_000_000_000L).use { image ->
                image.encodeToData()!!.use { data ->
                    File("build/reports/vetro-agent-key.png").apply {
                        parentFile.mkdirs()
                        writeBytes(data.bytes)
                    }
                }
            }
        } finally {
            scene.close()
            client.close()
            server.stop(0)
        }
    }
}
