package ai.vetro.net

import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlin.test.*

class QueueHttpTest {
    @Test
    fun readsQueueAndRetainsStreamPrefixWhenCancelled() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/") { exchange ->
            exchange.requestBody.readBytes()
            val stream = exchange.requestURI.path == "/v1/chat/completions"
            val content = when {
                stream -> """
                    data: {"choices":[{"delta":{"content":"начало"}}]}

                    data: {"error":{"code":"cancelled"}}

                    data: [DONE]

                """.trimIndent()
                exchange.requestMethod == "DELETE" -> "{}"
                else -> """{"serial":false,"memory_pressure":false,"jobs":[]}"""
            }.toByteArray()
            exchange.responseHeaders.set("Content-Type", if (stream) "text/event-stream" else "application/json")
            exchange.sendResponseHeaders(200, content.size.toLong())
            exchange.responseBody.use { it.write(content) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:" + server.address.port)
        try {
            withTimeout(10_000) {
                assertTrue(client.jobs().jobs.isEmpty())
                client.cancelJob("job")
                val text = StringBuilder()
                val req = VetroHostClient.OpenAiChatReq("test", emptyList())
                assertFailsWith<GenerationCancelled> {
                    client.streamChatCompletion(req).collect { text.append(it) }
                }
                assertEquals("начало", text.toString())
            }
        } finally {
            client.close()
            server.stop(0)
        }
    }
}
