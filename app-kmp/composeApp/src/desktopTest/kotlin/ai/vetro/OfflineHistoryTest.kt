package ai.vetro

import ai.vetro.model.*
import kotlin.test.*

class OfflineHistoryTest {
    private val chat = SavedChat("id", "Notes", "Project", 1L, false, listOf(
        SavedTurn("u", null, "user", "Question", true),
        SavedTurn("a", "u", "assistant", "Current", true),
        SavedTurn("b", "u", "assistant", "Другой ответ", false),
        SavedTurn("c", "b", "user", "Follow up", true),
    ))
    @Test fun searchOpensTheMatchingBranchWithoutChangingSelection() {
        val history = SavedHistory(5, listOf(chat))
        val hit = history.find(" ДРУГОЙ ").single()
        assertEquals(listOf("u","b","c"), hit.chat.path(hit.turn?.id).map { it.id })
        assertEquals(listOf("u","a"), hit.chat.path(null).map { it.id })
        assertEquals(chat, history.find("project").single().chat)
        assertTrue(history.find("absent").isEmpty())
    }
    private fun said(id: String, text: String) = ChatMessageRecord(id, "chat", "assistant", text)

    @Test fun theLastScreenComesBackAsItWas() {
        val screen = LastScreen("chat", null, null, "api:p:m", listOf(said("a", "⟦media:x|photo.png|1⟧ Готово")),
            listOf(ChatSession(id = "chat", title = "Заметки")), emptyList(), emptyList(), emptyList(), emptyList(), AppSettings())
        assertEquals(screen, decodeScreen(screen.encode()))
        assertNull(decodeScreen("{\"chat\":"))
    }

    @Test fun onlyWhatCameWhileAwayArrives() {
        val shown = listOf(said("a", "one"), said("b", "two"))
        val fresh = listOf(said("a", "one"), said("b", "two, checked"), said("c", "three"), said("d", "four"))
        assertEquals(listOf("c", "d"), arrivals(shown, fresh).toList())
        // A chat shown empty has nothing to tell the new apart from.
        assertTrue(arrivals(emptyList(), fresh).isEmpty())
    }

    @Test fun damagedParentsCannotLoop() {
        val cycle = chat.copy(turns = listOf(SavedTurn("c","c","user","loop",true)))
        assertEquals(1, cycle.path("c").size)
    }
}
