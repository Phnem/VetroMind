package ai.vetro

import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Actions the user has already seen happen, on their way to the PC: one at a time, in the order they were made.
 *
 * While the network is down an action waits and is sent again, so [post] only takes actions that are safe to repeat.
 * A refusal from the host, or a network that stays down, undoes the action through `failed`.
 */
internal class Outbox(
    scope: CoroutineScope,
    private val pause: suspend (Long) -> Unit = { delay(it) },
) {
    private class Action(val send: suspend () -> Unit, val failed: (Exception) -> Unit)

    private val queue = Channel<Action>(Channel.UNLIMITED)
    private val worker: Job = scope.launch { for (action in queue) deliver(action) }

    fun post(failed: (Exception) -> Unit, send: suspend () -> Unit) {
        queue.trySend(Action(send, failed))
    }

    fun close() {
        queue.close()
        worker.cancel()
    }

    private suspend fun deliver(action: Action) {
        var attempt = 0
        while (true) {
            try {
                action.send()
                return
            } catch (e: CancellationException) {
                throw e
            } catch (e: IOException) {
                val wait = WAITS.getOrNull(attempt++) ?: return action.failed(e)
                pause(wait)
            } catch (e: Exception) {
                return action.failed(e)
            }
        }
    }

    private companion object {
        val WAITS = listOf(1_000L, 2_000L, 5_000L, 10_000L, 20_000L)
    }
}
