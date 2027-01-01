package ai.vetro.ui

import ai.vetro.NavSection
import ai.vetro.SectionPager
import ai.vetro.underHistory
import ai.vetro.model.ChatSession
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatHistoryPage
import ai.vetro.ui.screens.filteredChats
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.*
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.*

class HistoryGestureTest {
    private val chats = listOf("Голосовой ввод", "План поездки", "Как настроить модель", "Список задач", "Новый дизайн настроек", "Управление контекстом")
        .mapIndexed { i, title -> ChatSession(id = i.toString(), title = title, pinned = i == 2) }

    @Test fun searchAndPins() {
        assertEquals("2", filteredChats(chats, "", false).first().id)
        assertEquals(listOf(chats[2]), filteredChats(chats, "  МОДЕЛЬ ", true))
        assertTrue(filteredChats(chats, "ввод", true).isEmpty())
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun swipeFromChatAndBack() {
        var section by mutableStateOf(NavSection.Chat)
        var history by mutableStateOf(false)
        val scene = ImageComposeScene(width = 360, height = 780) {
            CompositionLocalProvider(LocalStrings provides RuStrings) {
                VetroTheme(darkTheme = true) {
                    SectionPager(section, { section = it }, history, { history = it }, history = {
                        ChatHistoryPage(chats, "0", emptyList(), { history = false }, {}, {}, {}, {}, {}, history)
                    }) { Box(Modifier.fillMaxSize()) }
                }
            }
        }
        var time = 0L
        fun frames(count: Int) = repeat(count) { time += 16_666_667L; scene.render(time).close() }
        fun event(type: PointerEventType, x: Float) {
            scene.sendPointerEvent(type, Offset(x, 370f), timeMillis = time / 1_000_000, type = PointerType.Touch)
            frames(1)
        }
        fun shot(name: String) = scene.render(time + 1L).use { image ->
            image.encodeToData()!!.use { data ->
                File("build/reports/$name.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
            }
        }
        fun swipe(from: Float, to: Float) {
            event(PointerEventType.Press, from)
            for (i in 1..16) event(PointerEventType.Move, from + (to - from) * i / 16)
            event(PointerEventType.Release, to)
            frames(68)
        }
        // History is to the left of Chat: a left-to-right swipe opens it, the other way closes it.
        fun swipeRight() = swipe(44f, 310f)
        fun swipeLeft() = swipe(310f, 44f)
        try {
            frames(6)
            // Half way: history is coming in from the left.
            event(PointerEventType.Press, 44f)
            for (i in 1..8) event(PointerEventType.Move, 44f + 150f * i / 8)
            shot("chat-history-swipe")
            for (i in 1..8) event(PointerEventType.Move, 194f + 116f * i / 8)
            event(PointerEventType.Release, 310f)
            frames(68)
            shot("chat-history")
            assertEquals(NavSection.Chat, section)
            assertTrue(history)
            swipeLeft()
            assertFalse(history)
            assertEquals(NavSection.Chat, section)
            swipeLeft()
            assertEquals(NavSection.System, section)
            assertFalse(history)
            swipeRight()
            assertEquals(NavSection.Chat, section)
            assertFalse(history)
            swipeRight()
            assertEquals(NavSection.Chat, section)
            assertTrue(history)
            // A slow pull, with the finger at rest before it lifts: a quarter of the screen is enough, a touch is not.
            fun pull(from: Float, to: Float) {
                event(PointerEventType.Press, from)
                for (i in 1..30) event(PointerEventType.Move, from + (to - from) * i / 30)
                repeat(12) { event(PointerEventType.Move, to) }
                event(PointerEventType.Release, to)
                frames(68)
            }
            pull(230f, 140f)
            assertFalse(history)
            pull(230f, 190f)
            assertEquals(NavSection.Chat, section)
            pull(230f, 140f)
            assertEquals(NavSection.System, section)
            pull(140f, 230f)
            assertEquals(NavSection.Chat, section)
            assertFalse(history)
        } finally { scene.close() }
    }

    /** The dock stays put under the history menu, and a section opened from the menu is not swiped away. */
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test fun dockStaysUnderHistoryAndOverlaySitsOnTop() {
        var section by mutableStateOf(NavSection.Chat)
        var history by mutableStateOf(false)
        val scene = ImageComposeScene(width = 390, height = 780) {
            CompositionLocalProvider(LocalStrings provides RuStrings) {
                VetroTheme(darkTheme = true) {
                    val backdrop = ai.vetro.ui.glass.rememberVetroBackdrop()
                    val pager = ai.vetro.rememberSectionPagerState(section, history)
                    Box(Modifier.fillMaxSize()) {
                        SectionPager(section, { section = it }, history, { history = it }, history = {
                            ChatHistoryPage(chats, "0", emptyList(), { history = false }, {}, {}, {}, {}, {}, history,
                                openCloud = {}, openPipelines = { section = NavSection.Pipelines }, openMcp = {})
                        }, pager = pager) {
                            ai.vetro.ui.theme.VetroAtmosphericCanvas(Modifier.fillMaxSize()) {
                                androidx.compose.material3.Text(it.name, Modifier.padding(start = 24.dp, top = 60.dp))
                            }
                        }
                        ai.vetro.MobileNavigation(section, { history = false; section = it }, {}, backdrop,
                            Modifier.fillMaxSize().underHistory {
                                if (section in ai.vetro.PhoneOverlays) 0f else ai.vetro.historyCover(pager)
                            })
                    }
                }
            }
        }
        var time = 0L
        fun frames(count: Int) = repeat(count) { time += 16_666_667L; scene.render(time).close() }
        fun shot(name: String) = scene.render(time + 1L).use { image ->
            image.encodeToData()!!.use { data ->
                File("build/reports/$name.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
            }
        }
        fun event(type: PointerEventType, x: Float) {
            scene.sendPointerEvent(type, Offset(x, 370f), timeMillis = time / 1_000_000, type = PointerType.Touch)
            frames(1)
        }
        try {
            frames(8)
            shot("vetro-dock-chat")
            event(PointerEventType.Press, 44f)
            for (i in 1..8) event(PointerEventType.Move, 44f + 160f * i / 8)
            shot("vetro-dock-under-history")
            for (i in 1..8) event(PointerEventType.Move, 204f + 160f * i / 8)
            event(PointerEventType.Release, 364f)
            frames(70)
            assertTrue(history)
            shot("vetro-history-shortcuts")
            section = NavSection.Pipelines
            frames(70)
            shot("vetro-overlay-section")
            event(PointerEventType.Press, 320f)
            for (i in 1..8) event(PointerEventType.Move, 320f - 260f * i / 8)
            event(PointerEventType.Release, 60f)
            frames(70)
            assertEquals(NavSection.Pipelines, section)
            assertTrue(history)
        } finally { scene.close() }
    }
}
