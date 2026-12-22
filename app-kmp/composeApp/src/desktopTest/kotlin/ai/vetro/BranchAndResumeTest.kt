package ai.vetro

import ai.vetro.net.VetroHostClient
import com.sun.net.httpserver.HttpServer
import java.io.File
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.io.path.createTempDirectory
import kotlin.test.*
import kotlinx.coroutines.*

class BranchAndResumeTest {
    @Test
    fun nestedBranchesSurviveRestartAndStaleSelectionIsRejected() = runBlocking {
        val dir = createTempDirectory("vetro-branches").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val host = DesktopHost({ File(checkNotNull(System.getProperty("vetro.test.host"))) }, port, dir)
        val client = VetroHostClient("http://127.0.0.1:$port")
        try {
            withTimeout(45_000) {
                host.start()
                val chat = client.createChat("Branches", "A").id
                val prompt = client.appendMessage(chat, "user", "Original", "A")
                val answer = client.appendMessage(chat, "assistant", "First answer", "A")
                val followUp = client.appendMessage(chat, "user", "Continue", "A")
                val last = client.appendMessage(chat, "assistant", "More", "A")
                val retry = client.commitRevision(chat, answer.id, last.id, null, "Second answer", "B")
                assertEquals(listOf("Original", "Second answer"), retry.map { it.content })
                assertEquals(2, retry.last().branchIndex)
                assertEquals("B", retry.last().modelId)
                val original = client.switchBranch(chat, retry.last().id, -1, retry.last().id)
                assertEquals(listOf(prompt.id, answer.id, followUp.id, last.id), original.map { it.id })
                assertEquals(2, original[1].branchCount)
                val edit = client.commitRevision(chat, prompt.id, last.id, "Edited", "New reply", "C")
                assertEquals(2, edit.first().branchCount)
                assertNotEquals(prompt.id, edit.first().id)
                assertFails { client.switchBranch(chat, edit.first().id, -1, last.id) }
                host.stopOwned()
                host.start()
                assertEquals(edit, client.listMessages(chat))
                val restored = client.switchBranch(chat, edit.first().id, -1, edit.last().id)
                assertEquals(original.first().copy(branchCount = 2), restored.first())
                assertEquals(original.drop(1), restored.drop(1))
                val other = client.switchBranch(chat, answer.id, 1, last.id)
                assertEquals(retry.last(), other.last())
                val added = client.appendMessage(chat, "user", "Only B", "B")
                assertEquals(last.id, client.switchBranch(chat, retry.last().id, -1, added.id).last().id)
                assertEquals(added.id, client.switchBranch(chat, answer.id, 1, last.id).last().id)
                val fork = client.commitRevision(chat, added.id, added.id, "Nested", "Nested answer", "B")
                suspend fun history() = client.listChats().single { it.id == chat }
                val tree = history()
                assertEquals(3, tree.branches.size)
                assertEquals(retry.last().id, tree.branches.single { it.title == "Nested" }.parent)
                assertEquals(last.id, client.openHistoryBranch(tree, null).last().id)
                assertFails { client.openHistoryBranch(tree, retry.last().id) }
                assertEquals(fork, client.openHistoryBranch(history(), fork[fork.lastIndex - 1].id))
                assertEquals(added.id, client.openHistoryBranch(history(), retry.last().id).last().id)
                assertEquals(edit.last().id, client.openHistoryBranch(history(), edit.first().id).last().id)
                val delta = client.historyDelta("", 0L)
                val saved = delta.chats.single { it.id == chat }
                assertEquals(edit.last().id, saved.path(null).last().id)
                assertEquals(last.id, saved.path(answer.id).last().id)
                assertTrue(client.historyDelta(delta.epoch, delta.cursor).chats.isEmpty())
                client.deleteChat(chat)
                assertEquals(listOf(chat), client.historyDelta(delta.epoch, delta.cursor).removed)
            }
        } finally {
            client.close()
            host.stopOwned()
            dir.deleteRecursively()
        }
    }

    @Test
    fun reconnectUsesLastAppliedEventAndIgnoresDuplicate() = runBlocking {
        val requests = CopyOnWriteArrayList<String>()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/api/v1/agent/runs/run/events") { exchange ->
            requests.add(exchange.requestURI.query.orEmpty())
            val events = if (requests.size == 1) listOf(
                """{"t":"snap","seq":2,"state":{"id":"run","chat_id":"chat","status":"writing"},"text":"Ве"}""",
                """{"t":"text","seq":3,"d":"т"}""",
            ) else listOf(
                """{"t":"text","seq":3,"d":"т"}""",
                """{"t":"text","seq":4,"d":"ро"}""",
                """{"t":"state","seq":5,"state":{"id":"run","chat_id":"chat","status":"done"}}""",
            )
            val bytes = events.joinToString("") { "data: $it\n\n" }.toByteArray()
            exchange.responseHeaders.set("Content-Type", "text/event-stream")
            exchange.sendResponseHeaders(200, bytes.size.toLong())
            exchange.responseBody.use { it.write(bytes) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:${server.address.port}")
        val run = RunSession(client, this)
        try {
            val result = CompletableDeferred<String>()
            run.follow("run", "chat") { result.complete(run.text) }
            assertEquals("Ветро", withTimeout(10_000) { result.await() })
            assertEquals(listOf("", "after=3"), requests.toList())
        } finally {
            run.detach()
            client.close()
            server.stop(0)
        }
    }
}
