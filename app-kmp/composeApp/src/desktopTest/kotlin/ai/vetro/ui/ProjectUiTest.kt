package ai.vetro.ui

import ai.vetro.*
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatProject
import ai.vetro.model.ChatSession
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatHistoryPage
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

class ProjectUiTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun historyAndWorkspaceControls() {
        val projects = listOf(
            ChatProject("mind", "Vetro Mind", "D:/Projects/Vetro Mind", "main"),
            ChatProject("collection", "Vetro Collection", "D:/Projects/Vetro Collection"),
            ChatProject("look", "Vetro Look", "D:/Projects/Vetro Look"),
        )
        val chats = listOf(
            ChatSession(id = "c1", title = "Новый экран истории", projectId = "mind"),
            ChatSession(id = "c2", title = "Настройки моделей", projectId = "mind", pinned = true),
            ChatSession(id = "c3", title = "Библиотека книг", projectId = "collection"),
            ChatSession(id = "c4", title = "Выбор модели для ноутбука"),
        )
        val messages = listOf(
            ChatMessageRecord("u1", "c1", "user", "Как устроена история проекта?", null, 1L),
            ChatMessageRecord("a1", "c1", "assistant", "В папке **Vetro Mind** два чата. Оба работают с одними файлами, у каждого своя история.", null, 2L)
        )
        val client = VetroHostClient()
        val dir = File("build/reports").apply { mkdirs() }
        try {
            for (compact in listOf(true, false)) {
                var history by mutableStateOf(false)
                var dark by mutableStateOf(compact)
                var picked = 0
                var newIn = ""
                val scene = ImageComposeScene(width = if (compact) 390 else 1280, height = 820) {
                    CompositionLocalProvider(LocalStrings provides RuStrings) {
                        VetroTheme(darkTheme = dark) {
                            WorkspaceBackground(!compact) {
                                Box(Modifier.fillMaxSize().padding(start = if (compact) 0.dp else 78.dp)) {
                                    SectionSurface(!compact, true) {
                                        if (history && compact) {
                                            ChatHistoryPage(chats, "c1", emptyList(), {}, {}, {}, {}, {}, {},
                                                projects = projects, activeProject = "mind", newInProject = { newIn = it })
                                        } else ChatScreen(
                                            client = client, voiceEnabled = false, enableVoice = {}, notify = {},
                                            speed = 38.4, effort = 0, onEffort = {}, onEditChat = { _, _, _ -> },
                                            toolsEnabled = false, onPlanTool = null, onSaveTool = {}, chats = chats,
                                            selectedChatId = "c1", messages = messages, streamingReply = "",
                                            isStreaming = false, onStopGeneration = null, runningModels = emptyList(),
                                            selectedModelId = "qwen3", onSelectModel = {}, onCreateChat = {},
                                            onSelectChat = {}, onDeleteChat = {}, onSendMessage = { _, _, _, _ -> },
                                            onInsertRendererDemo = {}, compactMode = compact, localHost = !compact,
                                            projects = projects, projectId = "mind", onProjects = { picked++ },
                                            onOpenHistory = { history = true }, onNewInProject = { newIn = it }
                                        )
                                    }
                                }
                                if (!compact) DesktopBubbles(Modifier.align(Alignment.CenterStart).padding(14.dp),
                                    NavSection.Chat, {}, {}, {}, null)
                            }
                        }
                    }
                }
                var time = 0L
                fun frames(n: Int) = repeat(n) { time += 16_666_667L; scene.render(time).close() }
                fun shot(name: String) {
                    frames(36)
                    scene.render(time + 1).use { image ->
                        image.encodeToData()!!.use { data -> File(dir, "project-$name.png").writeBytes(data.bytes) }
                    }
                }
                fun tap(x: Int, y: Int) {
                    for (event in listOf(PointerEventType.Press, PointerEventType.Release)) {
                        scene.sendPointerEvent(event, Offset(x.toFloat(), y.toFloat()),
                            timeMillis = time / 1000000, type = PointerType.Touch)
                        frames(2)
                    }
                }
                try {
                    if (compact) {
                        shot("phone")
                        tap(140, 32)
                        tap(35, 34)
                        shot("history")
                        tap(351, 146)
                        frames(5)
                        assertEquals("mind", newIn)
                    } else {
                        shot("desktop")
                        tap(348, 770)
                        tap(117, 44)
                        shot("sidebar")
                        dark = true
                        shot("dark")
                    }
                    assertEquals(1, picked)
                } finally { scene.close() }
            }
        } finally { client.close() }
    }
}
