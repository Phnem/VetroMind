package ai.vetro

import ai.vetro.model.AgentRun
import ai.vetro.model.AgentUsage
import ai.vetro.net.VetroHostClient
import androidx.compose.runtime.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The window into work that happens on the host. The run lives there: closing the app, losing Wi-Fi or opening the
 * chat on another device only changes who is watching.
 */
@Stable
internal class RunSession(private val client: VetroHostClient, private val scope: CoroutineScope) {
    var live by mutableStateOf<AgentRun?>(null)
        private set
    var text by mutableStateOf("")
        private set
    var think by mutableStateOf("")
        private set
    /** The last real numbers of each chat, kept after its run ended. */
    val usage = mutableStateMapOf<String, AgentUsage>()
    private var job: Job? = null
    val following get() = live?.id

    private fun clear() { live = null; text = ""; think = "" }

    fun detach() { job?.cancel(); job = null; clear() }

    /** [finished] loads the saved answer before the live one disappears, so nothing blinks. */
    fun follow(runId: String, chatId: String, finished: suspend (chatId: String) -> Unit) {
        if (live?.id == runId) return
        job?.cancel()
        clear()
        live = AgentRun(id = runId, chatId = chatId)
        job = scope.launch {
            val words = StringBuilder()
            val thoughts = StringBuilder()
            var dirty = false
            fun publish() { if (dirty) { dirty = false; text = words.toString(); think = thoughts.toString() } }
            // Dozens of tokens a second are drawn at most sixteen times a second.
            val painter = launch { while (true) { delay(60); publish() } }
            try {
                var ended = false
                var cursor: Long? = null
                var misses = 0
                while (!ended) {
                    val known = try {
                        client.followRun(runId, cursor) { event ->
                            val previous = cursor
                            val seq = event.seq
                            if (event.t != "snap" && previous != null && seq != null) {
                                if (seq <= previous) return@followRun
                                if (seq != previous + 1) {
                                    cursor = null
                                    error("Stream gap")
                                }
                            }
                            misses = 0
                            when (event.t) {
                                "snap", "state" -> event.state?.let { state ->
                                    live = state
                                    if (state.usage.context > 0) usage[chatId] = state.usage
                                    ended = state.finished
                                }
                                "usage" -> event.usage?.let { u -> live = live?.copy(usage = u); usage[chatId] = u }
                                "text" -> { words.append(event.d); dirty = true }
                                "think" -> { thoughts.append(event.d); dirty = true }
                                "clear" -> { if (!event.keepText) words.clear(); thoughts.clear(); dirty = true }
                            }
                            if (event.t == "snap") { words.clear().append(event.text); thoughts.clear().append(event.think); dirty = true }
                            cursor = seq
                        }
                    } catch (e: CancellationException) { throw e } catch (_: Exception) { true }
                    if (!known) ended = true
                    if (!ended) { misses++; delay(if (misses < 3) 700 else 2_500) }
                }
                publish()
                var loaded = false
                while (!loaded) { loaded = runCatching { finished(chatId) }.onFailure { if (it is CancellationException) throw it }.isSuccess; if (!loaded) delay(2_000) }
                clear()
            } finally { painter.cancel() }
        }
    }
}
