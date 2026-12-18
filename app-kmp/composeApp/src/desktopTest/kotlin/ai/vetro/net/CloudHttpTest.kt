package ai.vetro.net

import ai.vetro.ui.screens.usd
import ai.vetro.model.chatModelId
import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import java.util.concurrent.ConcurrentLinkedQueue
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.*
import kotlin.test.*

class CloudHttpTest {
    @Test
    fun showsTrafficRatesAndSignedBalances() {
        assertEquals("$0.000125", usd(0.000125))
        assertEquals("-$0.05", usd(-0.05))
        assertEquals("$10.00", usd(9.9999999999))
    }

    @Test
    fun confirmationBindsQuoteAndExpiryAndReportsFailedRemoval() = runBlocking {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        val submissions = ConcurrentLinkedQueue<JsonObject>()
        server.createContext("/api/v1/cloud/") { request ->
            val body = request.requestBody.bufferedReader().use { it.readText() }
            if (request.requestMethod == "POST") submissions.add(Json.parseToJsonElement(body).jsonObject)
            val (status, json) = when (request.requestMethod) {
                "GET" -> when {
                    request.requestURI.path.endsWith("/sessions") -> 200 to
                        """{"stats":{"s":{"samples":5,"median_tps":52.3,"estimated_spend_usd":0.03}}}"""
                    request.requestURI.query.contains("provider=runpod") -> 200 to
                        """{"provider":"runpod","minutes":60,"model":"a/b/test.gguf","live_api_connected":true,
                            "offers":[{"title":"GPU","tier":"optimal","gpu_name":"mock","samples":5,
                            "median_tps":52.3,"usd_per_million":2.22,"disk_hour_usd":0.003,"confidence":"medium"}]}"""
                    else -> 200 to """{"provider":"vast_ai","minutes":60,"model":"a/b/test.gguf","live_api_connected":true,
                    "balance_usd":3.15,"offers":[{"title":"GPU","tier":"optimal","quote_id":"q","gpu_name":"mock"}]}"""
                }
                "POST" -> when {
                    request.requestURI.path.endsWith("/tpu/probe") -> 200 to
                        """{"id":"t","expires":1853000000000,"hardware":"v6e-1","model":"org/test","node":"a","tps":80.0,"hourly":1.0,"cost":3.47,"gpu":4.0}"""
                    request.requestURI.path.endsWith("/tpu/connect") -> 200 to
                        """{"provider":"tpu","model_id":"org/test","id":"s2","time_limit_minutes":60,"gpu_name":"v6e-1","hourly_rate_usd":1.0,"status":"running"}"""
                    else -> 200 to """{"provider":"vast_ai","model_id":"a/b/test.gguf","id":"s","time_limit_minutes":60,
                    "gpu_name":"mock","hourly_rate_usd":0.43,"status":"running","expires_at_ms":1853000000000}"""
                }
                else -> 409 to """{"error":"Удаление не подтверждено"}"""
            }
            val data = json.toByteArray()
            request.responseHeaders.set("Content-Type", "application/json")
            request.sendResponseHeaders(status, data.size.toLong())
            request.responseBody.use { it.write(data) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:" + server.address.port)
        try {
            withTimeout(10_000) {
                val rp = client.cloudOffers("a/b", "test.gguf", 60, "runpod")
                assertEquals("runpod", rp.provider)
                assertEquals(2.22, rp.offers.single().usdPerMillion)
                assertEquals(0.003, rp.offers.single().diskHourUsd)
                assertEquals(52.3, client.cloudSessions().stats.getValue("s").medianTps)
                val offers = client.cloudOffers("a/b", "test.gguf", 60)
                assertEquals(3.15, offers.balanceUsd)
                val session = client.startCloudSession(checkNotNull(offers.offers.single().quoteId))
                client.extendCloudSession(session)
                assertEquals(2, submissions.size)
                assertTrue(submissions.all { it["confirmed_by_user"] == JsonPrimitive(true) })
                assertEquals(JsonPrimitive("q"), submissions.first()["quote_id"])
                assertEquals(JsonPrimitive(1853000000000L), submissions.last()["current_expiry"])
                val benchmark = client.probeTpu("profile", 1.0, 4.0)
                assertEquals(3.47, benchmark.cost)
                assertEquals(JsonPrimitive(4.0), submissions.last()["gpu_per_million"])
                val connected = client.connectTpu(checkNotNull(benchmark.id))
                assertEquals("tpu:s2", connected.chatModelId)
                assertEquals(JsonPrimitive("t"), submissions.last()["quote_id"])
                val error = assertFailsWith<IllegalStateException> { client.stopCloudSession("s") }
                assertEquals("Удаление не подтверждено", error.message)
            }
            Unit
        } finally {
            client.close()
            server.stop(0)
        }
    }
}
