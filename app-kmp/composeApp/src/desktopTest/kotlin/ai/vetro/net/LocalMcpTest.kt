package ai.vetro.net

import ai.vetro.ui.screens.claudeMcpCommand
import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import kotlinx.coroutines.runBlocking
import kotlin.test.*

class LocalMcpTest {
    @Test fun onlyIssueResponseContainsSecret() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val origin = "http://127.0.0.1:" + server.address.port
        server.createContext("/api/v1/local-mcp") { request ->
            val extra = if (request.requestMethod == "POST") ""","key":"secret-test-value"""" else ""
            val enabled = request.requestMethod != "DELETE"
            val body = """{"endpoint":"$origin/mcp","enabled":$enabled$extra}""".toByteArray()
            request.responseHeaders.set("Content-Type", "application/json")
            request.sendResponseHeaders(200, body.size.toLong())
            request.responseBody.use { it.write(body) }
        }
        server.start()
        val client = VetroHostClient(origin)
        try {
            val issued = client.issueMcpKey()
            val key = assertNotNull(issued.key)
            assertFalse(key in issued.toString())
            val command = claudeMcpCommand(issued.endpoint)
            assertFalse(key in command)
            assertTrue("VETRO_MCP_KEY" in command && "$origin/mcp" in command)
            assertNull(client.localMcp().key)
            assertFalse(client.revokeMcpKey().enabled)
        } finally {
            client.close()
            server.stop(0)
        }
    }
}
