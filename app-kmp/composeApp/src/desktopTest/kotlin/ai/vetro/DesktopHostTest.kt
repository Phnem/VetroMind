package ai.vetro

import ai.vetro.net.VetroHostClient
import com.sun.net.httpserver.HttpServer
import java.io.File
import java.net.InetSocketAddress
import java.net.ServerSocket
import kotlin.io.path.createTempDirectory
import kotlin.test.*
import kotlinx.coroutines.*

class DesktopHostTest {
    @Test
    fun launchesOnceAttachesAndStopsOnlyOwnedProcess() = runBlocking {
        val dir = createTempDirectory("vetro-desktop-test").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = File(checkNotNull(System.getProperty("vetro.test.host")))
        var attempts = 0
        val host = DesktopHost({ attempts++; binary }, port, dir)
        val observer = DesktopHost({ error("must attach") }, port, dir)
        val client = VetroHostClient("http://127.0.0.1:$port")
        try {
            withTimeout(45000) {
                awaitAll(async { host.start() }, async { host.start() })
                val pid = assertNotNull(client.health().pid)
                assertTrue(host.ownsHost)
                assertEquals(1, attempts)
                observer.start()
                assertFalse(observer.ownsHost)
                observer.stopOwned()
                assertEquals(pid, client.health().pid)
                host.stopOwned()
                assertFalse(host.ownsHost)
                assertFalse(host.crashed)
                assertFalse(ProcessHandle.of(pid).map { it.isAlive }.orElse(false))
                host.start()
                assertEquals(2, attempts)
                assertTrue(client.jobs().jobs.isEmpty())
            }
        } finally {
            client.close()
            host.stopOwned()
            dir.deleteRecursively()
        }
        Unit
    }

    @Test
    fun closingDesktopControlPipeLeavesDaemonRunning() = runBlocking {
        val dir = createTempDirectory("vetro-detach-test").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = checkNotNull(System.getProperty("vetro.test.host"))
        val process = ProcessBuilder(binary, "--port", port.toString(), "--desktop-control", "--data-dir", dir.absolutePath)
            .redirectOutput(ProcessBuilder.Redirect.DISCARD).redirectError(ProcessBuilder.Redirect.DISCARD).start()
        val client = VetroHostClient("http://127.0.0.1:$port")
        try {
            withTimeout(30_000) {
                while (process.isAlive && runCatching { client.health() }.isFailure) delay(250)
                assertTrue(process.isAlive)
                process.outputStream.close()
                delay(600)
                assertEquals(process.pid(), client.health().pid)
            }
        } finally {
            client.close()
            process.destroyForcibly().waitFor()
            dir.deleteRecursively()
        }
        Unit
    }

    @Test
    fun refusesUnrelatedService() = runBlocking {
        val other = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        other.createContext("/") { exchange ->
            val bytes = """{"status":"ok"}""".toByteArray()
            exchange.sendResponseHeaders(200, bytes.size.toLong())
            exchange.responseBody.use { it.write(bytes) }
        }
        other.start()
        try {
            val host = DesktopHost({ error("unexpected launch") }, other.address.port)
            val failure = assertFailsWith<IllegalStateException> { host.start() }
            assertContains(failure.message.orEmpty(), "Порт")
            assertFalse(host.ownsHost)
        } finally {
            other.stop(0)
        }
    }

    @Test
    fun connectionPolicy() {
        assertFalse(DeviceConnection("inference_host").validForDevice(false))
        assertTrue(DeviceConnection("inference_host", "http://example.org").endpoint == LOCAL_HOST)
        assertTrue(DeviceConnection("remote_client", "http://192.168.0.2:11435").validForDevice(false))
        assertFalse(validHostAddress("http://user:secret@localhost"))
        assertFalse(validHostAddress("http://localhost:120000"))
        assertFalse(validHostAddress("https://localhost?key=secret"))
    }
}
