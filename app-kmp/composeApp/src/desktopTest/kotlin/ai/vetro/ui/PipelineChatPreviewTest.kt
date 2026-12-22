package ai.vetro.ui

import ai.vetro.docBlock
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatSession
import ai.vetro.model.PIPELINE_ROUTE
import ai.vetro.model.PipelineRecord
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatHistoryPage
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.*
import androidx.compose.ui.ImageComposeScene
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

/** The chat of a pipeline, long messages and the pipelines' place in the history. */
class PipelineChatPreviewTest {
    private val pipelines = listOf(
        PipelineRecord("p1", "Перевод и правка", graphJson = "{}"),
        PipelineRecord("p2", "Разбор отчёта", graphJson = "{}"),
    )
    private val chats = listOf(
        ChatSession(id = "c1", title = "Перевод и правка", modelId = PIPELINE_ROUTE + "p1"),
        ChatSession(id = "c2", title = "План поездки"),
    )
    private val long = (1..40).joinToString("\n") { "Строка $it длинного сообщения, которое не должно занимать весь экран." }
    private val messages = listOf(
        ChatMessageRecord("m1", "c1", "user", docBlock("Вставленный текст.txt", long.repeat(4)) + "\nСократи"),
        ChatMessageRecord("m2", "c1", "assistant", "Готово. Ниже короткая версия:\n\n- первое\n- второе\n- третье\n\nЕщё абзац, чтобы ответ был высоким."),
        ChatMessageRecord("m3", "c1", "user", long),
    )

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun previewPipelineChat() {
        for ((id, width, height) in listOf(Triple("pipeline-phone", 390, 820), Triple("pipeline-pc", 1100, 1100),
            Triple("pipeline-empty", 390, 820), Triple("pipeline-history", 390, 820))) {
            val scene = ImageComposeScene(width = width, height = height) {
                CompositionLocalProvider(LocalStrings provides RuStrings) {
                    VetroTheme(darkTheme = true) {
                        if (id == "pipeline-history") ChatHistoryPage(chats, "c1", emptyList(), {}, {}, {}, {}, {}, {},
                            openCloud = {}, openPipelines = {}, openMcp = {}, pipelines = pipelines, activePipeline = "p1")
                        else VetroAtmosphericCanvas {
                            val client = remember { ai.vetro.net.VetroHostClient() }
                            DisposableEffect(client) { onDispose { client.close() } }
                            ChatScreen(
                                client = client, voiceEnabled = false, enableVoice = {}, notify = {}, speed = null,
                                effort = 0, onEffort = {}, onEditChat = { _, _, _ -> }, toolsEnabled = true,
                                onPlanTool = null, onSaveTool = {}, chats = chats, selectedChatId = "c1",
                                messages = if (id == "pipeline-empty") emptyList() else messages,
                                streamingReply = "", isStreaming = false, onStopGeneration = null,
                                runningModels = emptyList(), selectedModelId = null, onSelectModel = {},
                                onCreateChat = {}, onSelectChat = {}, onDeleteChat = {},
                                onSendMessage = { _, _, _, _ -> }, onInsertRendererDemo = {},
                                backdrop = rememberVetroBackdrop(), compactMode = id != "pipeline-pc",
                                pipelines = pipelines, activePipeline = "p1",
                            )
                        }
                    }
                }
            }
            try {
                var time = 0L
                repeat(40) { time += 33_000_000L; scene.render(time).close() }
                scene.render(time + 1L).use { image ->
                    image.encodeToData()!!.use { data ->
                        assertTrue(data.bytes.isNotEmpty())
                        File("build/reports/vetro-$id.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
                    }
                }
            } finally {
                scene.close()
            }
        }
    }
}
