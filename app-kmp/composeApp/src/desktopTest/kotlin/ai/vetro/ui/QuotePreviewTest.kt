package ai.vetro.ui

import ai.vetro.PendingQuote
import ai.vetro.buildPendingQuote
import ai.vetro.composeOutgoingMessage
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatSession
import ai.vetro.model.RunningModelInfo
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.SelectionActionPill
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.Test

class QuotePreviewTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun rendersQuoteFlowAndMiniSelectionMenuPcAndPhone() {
        val client = VetroHostClient()
        try {
            val report = """
                ## 1. Аудит пула MCP
                Долгоживущие stdio-сессии снижают задержку повторных вызовов с 720 мс до 33 мс.

                ## 2. Безопасность
                Опасные вызовы MCP и браузера проходят через карточку подтверждения пользователя.
            """.trimIndent()
            val prevQuote = buildPendingQuote("a1", report, "снижают задержку повторных вызовов с 720 мс до 33 мс")
            val activeQuote = buildPendingQuote("a1", report, "проходят через карточку подтверждения пользователя")

            val chats = listOf(ChatSession(id = "c1", title = "Аудит MCP", modelId = "qwen3"))
            val messages = listOf(
                ChatMessageRecord("a1", "c1", "assistant", report, "qwen3", 1_700_000_000_000L),
                ChatMessageRecord(
                    "u2",
                    "c1",
                    "user",
                    composeOutgoingMessage("А через сколько минут простаивающая сессия закроется?", emptyList(), prevQuote),
                    "qwen3",
                    1_700_000_005_000L,
                ),
                ChatMessageRecord("a2", "c1", "assistant", "Через 5 минут без обращений пул автоматически закрывает дочерний процесс и освобождает память.", "qwen3", 1_700_000_009_000L),
            )
            val running = listOf(RunningModelInfo("qwen3", "Qwen3-32B", "llama.cpp", 11436, "http://127.0.0.1:11436", "running", 99, 32768))

            data class Shot(val file: String, val w: Int, val h: Int, val density: Float, val compact: Boolean, val dark: Boolean)
            val shots = listOf(
                Shot("vetro-quote-pc-dark.png", 1180, 760, 1.5f, compact = false, dark = true),
                Shot("vetro-quote-phone-dark.png", 780, 1688, 2.0f, compact = true, dark = true),
                Shot("vetro-quote-phone-light.png", 780, 1688, 2.0f, compact = true, dark = false),
            )

            for (s in shots) {
                val scene = ImageComposeScene(width = s.w, height = s.h, density = Density(s.density)) {
                    CompositionLocalProvider(LocalStrings provides RuStrings) {
                        VetroTheme(darkTheme = s.dark) {
                            VetroAtmosphericCanvas {
                                Box(Modifier.fillMaxSize()) {
                                    ChatScreen(
                                        client = client,
                                        voiceEnabled = false,
                                        enableVoice = {},
                                        notify = {},
                                        speed = 38.4,
                                        effort = 0,
                                        onEffort = {},
                                        onEditChat = { _, _, _ -> },
                                        toolsEnabled = false,
                                        onPlanTool = null,
                                        onSaveTool = {},
                                        chats = chats,
                                        selectedChatId = "c1",
                                        messages = messages,
                                        streamingReply = "",
                                        isStreaming = false,
                                        onStopGeneration = null,
                                        runningModels = running,
                                        selectedModelId = "qwen3",
                                        onSelectModel = {},
                                        onCreateChat = {},
                                        onSelectChat = {},
                                        onDeleteChat = {},
                                        onSendMessage = { _, _, _, _ -> },
                                        onInsertRendererDemo = {},
                                        compactMode = s.compact,
                                        unsent = "Можно ли запомнить выбор до конца задачи?",
                                        initialQuote = activeQuote,
                                    )
                                    // Show our custom mini context menu floating over the report area so its exact visual design is verified too.
                                    SelectionActionPill(
                                        en = false,
                                        onCopy = {},
                                        onQuote = {},
                                        modifier = Modifier
                                            .align(Alignment.TopCenter)
                                            .padding(top = if (s.compact) 152.dp else 112.dp),
                                    )
                                }
                            }
                        }
                    }
                }
                try {
                    repeat(6) { scene.render(it * 16_666_667L).close() }
                    scene.render(120_000_000L).use { image ->
                        image.encodeToData()!!.use { data ->
                            File("build/reports/${s.file}").apply {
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
