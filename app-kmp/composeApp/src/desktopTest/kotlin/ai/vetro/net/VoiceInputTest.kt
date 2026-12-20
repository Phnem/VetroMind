package ai.vetro.net

import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import kotlin.test.*

class VoiceInputTest {
    @Test fun languageAndDraftContract() = runBlocking {
        val requests = CopyOnWriteArrayList<String>()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/api/v1/voice/") { call ->
            requests.add(call.requestMethod + " " + call.requestURI.toString().substringAfter("/voice/"))
            val body = call.requestBody.readBytes().decodeToString()
            val data = when {
                call.requestURI.path.endsWith("/transcribe") && "audio_wav_b64" in body ->
                    """{"raw_text":"um Tuesday","clean_text":"Tuesday."}"""
                else -> """{"status":"missing","lang":"ru","total_bytes":1715000000,"downloaded_bytes":0,"installed":false,"speed_bps":0}"""
            }.encodeToByteArray()
            call.responseHeaders.set("Content-Type", "application/json")
            call.sendResponseHeaders(200, data.size.toLong())
            call.responseBody.use { it.write(data) }
        }
        server.start()
        val client = VetroHostClient("http://127.0.0.1:" + server.address.port)
        try {
            val pack = client.voicePack("ru")
            assertFalse(pack.installed)
            assertEquals(1715000000L, pack.total)
            assertEquals(listOf("GET status?lang=ru"), requests.toList())
            client.startVoice("ru", true)
            client.cancelVoice("ru")
            client.startVoice("en", false)
            assertEquals("Tuesday.", client.transcribe(ai.vetro.wav(ByteArray(3200)), "en"))
            assertEquals(listOf("POST download?lang=ru", "POST cancel?lang=ru",
                "POST prepare?lang=en", "POST transcribe?lang=en"), requests.drop(1))
        } finally {
            client.close()
            server.stop(0)
        }
    }
}
