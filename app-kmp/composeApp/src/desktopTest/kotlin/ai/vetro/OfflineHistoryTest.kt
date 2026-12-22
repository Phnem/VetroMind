package ai.vetro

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
    @Test fun damagedParentsCannotLoop() {
        val cycle = chat.copy(turns = listOf(SavedTurn("c","c","user","loop",true)))
        assertEquals(1, cycle.path("c").size)
    }
}
