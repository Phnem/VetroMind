package ai.vetro.ui.screens

import ai.vetro.DeliveryRoute
import ai.vetro.MediaRef
import ai.vetro.PendingAttachment
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class WaitingMessageTest {
    private fun message(file: PendingAttachment) = WaitingMessage("c1", null, "look at this", null, listOf(file))

    @Test
    fun `it leaves only when the file has arrived`() = runBlocking {
        val file = PendingAttachment("a.pdf", 10)
        val arrives = CompletableDeferred<Unit>()
        file.job = launch {
            arrives.await()
            file.ref = MediaRef("id1", "a.pdf", 10, DeliveryRoute.Direct)
        }
        val message = message(file)
        val wait = async(start = CoroutineStart.UNDISPATCHED) { message.uploaded() }

        assertFalse(wait.isCompleted)
        arrives.complete(Unit)
        assertTrue(wait.await())
        assertContains(message.outgoing(), "id1")
        assertContains(message.outgoing(), "look at this")
    }

    @Test
    fun `a failed file holds it back and the draft gets everything again`() = runBlocking {
        val file = PendingAttachment("a.pdf", 10)
        file.job = launch { file.error = "no network" }
        val message = message(file)

        assertFalse(message.uploaded())
        val draft = ChatDraft().apply { text.value = "typed since" }
        message.giveBack(draft)
        assertEquals("look at this\ntyped since", draft.text.value)
        assertEquals(listOf(file), draft.files.toList())
    }
}
