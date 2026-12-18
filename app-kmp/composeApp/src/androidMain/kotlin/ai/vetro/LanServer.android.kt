package ai.vetro

import java.io.File
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.security.MessageDigest
import java.util.UUID
import kotlin.concurrent.thread

internal actual fun newMediaId(): String = UUID.randomUUID().toString()

/** Private IPv4 addresses of interfaces that are up (Wi-Fi, hotspot, USB tethering). */
private fun lanAddresses(): List<String> = runCatching {
    NetworkInterface.getNetworkInterfaces().toList()
        .filter { it.isUp && !it.isLoopback && !it.isVirtual }
        .flatMap { it.inetAddresses.toList() }
        .filterIsInstance<Inet4Address>()
        .filter { it.isSiteLocalAddress }
        .mapNotNull { it.hostAddress }
}.getOrDefault(emptyList())

/**
 * One-file HTTP/1.1 server. It answers `GET /m/<id>` with the cached file for a host that presents
 * the one-time token, and shuts itself down after the transfer or three minutes.
 */
internal actual fun startLanServer(file: PickedFile, id: String, token: String): LanServer? {
    val addresses = lanAddresses()
    if (addresses.isEmpty()) return null
    val server = runCatching { ServerSocket(0) }.getOrNull() ?: return null
    val path = "/m/$id"
    val deadline = System.currentTimeMillis() + 180_000

    fun serve(socket: Socket): Boolean = socket.use {
        it.soTimeout = 10_000
        val reader = it.getInputStream().bufferedReader(Charsets.ISO_8859_1)
        val request = reader.readLine()?.split(' ') ?: return false
        var presented = ""
        while (true) {
            val line = reader.readLine() ?: break
            if (line.isEmpty()) break
            if (line.startsWith("x-vetro-token:", ignoreCase = true)) presented = line.substringAfter(':').trim()
        }
        val out = it.getOutputStream()
        val good = request.size >= 2 && request[0] == "GET" && request[1] == path &&
            MessageDigest.isEqual(presented.toByteArray(), token.toByteArray())
        if (!good) {
            out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
            return false
        }
        out.write(("HTTP/1.1 200 OK\r\nContent-Type: ${file.mime}\r\nContent-Length: ${file.size}\r\nConnection: close\r\n\r\n").toByteArray())
        it.soTimeout = 60_000
        file.file.inputStream().use { input -> input.copyTo(out, 64 * 1024) }
        out.flush()
        true
    }

    val worker = thread(isDaemon = true, name = "vetro-lan-media") {
        try {
            while (!server.isClosed && System.currentTimeMillis() < deadline) {
                server.soTimeout = 1_000
                val socket = try { server.accept() } catch (_: java.net.SocketTimeoutException) { continue }
                if (runCatching { serve(socket) }.getOrDefault(false)) break
            }
        } catch (_: Exception) {
        } finally {
            runCatching { server.close() }
        }
    }
    return object : LanServer {
        override val urls = addresses.map { "http://$it:${server.localPort}$path" }
        override fun stop() {
            runCatching { server.close() }
            worker.interrupt()
        }
    }
}
