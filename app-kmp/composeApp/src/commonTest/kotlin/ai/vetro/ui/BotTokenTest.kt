package ai.vetro.ui

import ai.vetro.ui.components.botTokenIn
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class BotTokenTest {
    private val token = "1234567890:" + "Ab_-9".repeat(7)

    @Test fun takesTheTokenAlone() = assertEquals(token, botTokenIn(" $token\n"))

    @Test fun findsItInTheAnswerOfBotFather() =
        assertEquals(token, botTokenIn("Use this token to access the HTTP API:\n$token\nKeep your token secure."))

    @Test fun leavesOtherTextAlone() {
        assertNull(botTokenIn(null))
        assertNull(botTokenIn("12:30, код 1234567890:short"))
        assertNull(botTokenIn(token + "x"))
        assertNull(botTokenIn("$token 9876543210:" + "Zy_-1".repeat(7)))
    }
}
