package ai.vetro

import java.io.IOException
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout

class OutboxTest {
    @Test
    fun keepsTheOrderAndSendsAgainAfterTheNetworkFails() = runBlocking {
        val sent = mutableListOf<String>()
        val refused = mutableListOf<String>()
        val done = CompletableDeferred<Unit>()
        val outbox = Outbox(this, pause = {})
        var drops = 2
        outbox.post({ refused += "first" }) {
            if (drops-- > 0) throw IOException("offline")
            sent += "first"
        }
        outbox.post({ refused += "second" }) { throw IllegalStateException("host said no") }
        outbox.post({ refused += "third" }) { sent += "third"; done.complete(Unit) }
        withTimeout(5_000) { done.await() }
        outbox.close()

        assertEquals(listOf("first", "third"), sent)
        assertEquals(listOf("second"), refused)
    }

    @Test
    fun givesUpWhenTheNetworkStaysDown() = runBlocking {
        var attempts = 0
        val failed = CompletableDeferred<Exception>()
        val outbox = Outbox(this, pause = {})
        outbox.post({ failed.complete(it) }) { attempts++; throw IOException("offline") }
        withTimeout(5_000) { failed.await() }
        outbox.close()

        assertEquals(6, attempts)
    }
}
