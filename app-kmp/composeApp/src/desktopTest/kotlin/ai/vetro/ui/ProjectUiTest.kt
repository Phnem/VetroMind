package ai.vetro.ui

import ai.vetro.*
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatProject
import ai.vetro.model.ChatSession
import ai.vetro.model.HistoryBranch
import ai.vetro.ui.screens.historyRows
import ai.vetro.ui.screens.filteredChats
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
    private val forks = listOf(
        HistoryBranch("u1", null, "Мобильная компоновка"),
        HistoryBranch("alt", null, "Вариант с поиском"),
        HistoryBranch("sub", "u1", "Компактный режим"),
    )

    @Test fun branchOrderIsIndependentOfChatSorting() {
        val root = ChatSession(id = "root", title = "Root", branches = forks, pinned = true)
        val next = ChatSession(id = "next", title = "Next")
        val list = historyRows(filteredChats(listOf(next, root), "", false))
        assertEquals(listOf("root","u1","sub","alt","next"), list.map { it.branch?.id ?: it.chat.id })
        assertEquals(listOf(true, false), list[2].rails)
        assertEquals(listOf(root), filteredChats(listOf(root, next), "компактный", true))
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun historyAndWorkspaceControls() {
        val projects = listOf(
            ChatProject("mind", "Vetro Mind", "D:/Projects/Vetro Mind", "main"),
            ChatProject("collection", "Vetro Collection", "D:/Projects/Vetro Collection"),
            ChatProject("look", "Vetro Look", "D:/Projects/Vetro Look"),
        )
        val chats = listOf(
            ChatSession(id = "c1", title = "Новый экран истории", projectId = "mind", branches = forks),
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
                var showBranches by mutableStateOf(false)
                var pending by mutableStateOf(ai.vetro.model.PromptQueue())
                val selectedBranches = mutableListOf<Pair<String, Int>>()
                val alternatives = listOf(
                    messages[0].copy(branchIndex = 2, branchCount = 3),
                    messages[1].copy(branchIndex = 1, branchCount = 2, modelId = "Qwen3"),
                )
                var dark by mutableStateOf(compact)
                val visited = mutableListOf<String?>()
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
                                                selectedBranch = "u1", selectBranch = { _, id -> visited.add(id) },
                                                projects = projects, activeProject = "mind", newInProject = { newIn = it })
                                        } else ChatScreen(
                                            client = client, voiceEnabled = false, enableVoice = {}, notify = {},
                                            speed = 38.4, effort = 0, onEffort = {}, onEditChat = { _, _, _ -> },
                                            toolsEnabled = false, onPlanTool = null, onSaveTool = {}, chats = chats,
                                            promptQueue = pending,
                                            onQueueAction = { id ->
                                                pending = if (id == null) pending.copy(paused = false)
                                                else pending.copy(items = pending.items.filterNot { it.id == id })
                                            },
                                            selectedChatId = "c1", messages = if (showBranches) alternatives else messages, streamingReply = "",
                                            isStreaming = false, onStopGeneration = null, runningModels = emptyList(),
                                            selectedModelId = "qwen3", onSelectModel = {}, onCreateChat = {},
                                            onSelectChat = {}, onDeleteChat = {}, onSendMessage = { _, _, _, _ -> },
                                            onInsertRendererDemo = {}, compactMode = compact, localHost = !compact,
                                            projects = projects, projectId = "mind", onProjects = { picked++ },
                                            onHistoryBranch = { _, id -> visited.add(id) },
                                            onBranch = { id, step -> selectedBranches.add(id to step) },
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
                        pending = ai.vetro.model.PromptQueue(true, listOf(
                            ai.vetro.model.QueuedPrompt("one", "Проверь обновление на старой базе", "qwen3"),
                            ai.vetro.model.QueuedPrompt("two", "Сравни время запуска с прошлой версией", "qwen3"),
                        ))
                        shot("queue")
                        tap(348, 646)
                        assertEquals(listOf("one"), pending.items.map { it.id })
                        frames(20)
                        tap(314, 610)
                        assertEquals(false, pending.paused)
                        pending = ai.vetro.model.PromptQueue()
                        showBranches = true
                        shot("branches")
                        tap(245, 143)
                        tap(75, 257) // disabled at 1/2
                        tap(124, 257)
                        tap(140, 32)
                        tap(35, 34)
                        shot("history")
                        tap(138, 245)
                        tap(148, 333)
                        tap(148, 379)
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
                        showBranches = true
                        shot("branches-wide")
                        tap(185, 252)
                        tap(195, 345)
                        tap(183, 387)
                        tap(1095, 155)
                        tap(550, 246)
                        tap(600, 246)
                    }
                    assertEquals(listOf("u1" to -1, "a1" to 1), selectedBranches)
                    assertEquals(listOf(null, "sub", "alt"), visited.toList())
                    assertEquals(1, picked)
                } finally { scene.close() }
            }
        } finally { client.close() }
    }
}
