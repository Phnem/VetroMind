package ai.vetro.net

import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlin.test.*

class ProviderHttpTest {
    @Test fun keyIsOnlySentOnRegistration() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val requests = CopyOnWriteArrayList<Pair<String, String>>()
        server.createContext("/api/v1/providers") { exchange ->
            val request = exchange.requestBody.readBytes().decodeToString()
            requests.add((exchange.requestMethod + " " + exchange.requestURI) to request)
            val invalid = request.contains("fixture-invalid")
            val response = when {
                invalid -> """{"error":"Invalid key"}"""
                exchange.requestMethod == "DELETE" -> "[]"
                else -> """[{"id":"key1","provider":"openrouter","active":true,"models":[{"id":"a:free","name":"A","context":4096}],"selected":[]}]"""
            }.toByteArray()
            exchange.responseHeaders.set("Content-Type", "application/json")
            exchange.sendResponseHeaders(if (invalid) 400 else 200, response.size.toLong())
            exchange.responseBody.use { it.write(response) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:" + server.address.port)
        try {
            withTimeout(10_000) {
                val failure = assertFailsWith<IllegalStateException> {
                    client.addProvider("openrouter", "fixture-invalid")
                }
                assertEquals("Invalid key", failure.message)
                val account = client.addProvider("openrouter", "fixture-valid").single()
                assertEquals(account, client.providers().single())
                client.changeProvider(account.id, selected = listOf("a:free"))
                client.changeProvider(account.id, activate = true)
                client.refreshProvider(account.id)
                assertTrue(client.removeProvider(account.id).isEmpty())
                assertEquals("POST /api/v1/providers", requests[1].first)
                assertEquals(Json.parseToJsonElement("""{"provider":"openrouter","key":"fixture-valid"}"""),
                    Json.parseToJsonElement(requests[1].second))
                assertTrue(requests.drop(2).none { it.toString().contains("fixture-") })
                assertEquals("PATCH /api/v1/providers/key1", requests[3].first)
                assertEquals("""["a:free"]""", Json.parseToJsonElement(requests[3].second).jsonObject["selected"].toString())
                assertEquals("true", Json.parseToJsonElement(requests[4].second).jsonObject["activate"].toString())
                assertEquals("POST /api/v1/providers/key1/refresh", requests[5].first)
                assertEquals("DELETE /api/v1/providers/key1", requests[6].first)
            }
        } finally {
            client.close()
            server.stop(0)
        }
    }
}
