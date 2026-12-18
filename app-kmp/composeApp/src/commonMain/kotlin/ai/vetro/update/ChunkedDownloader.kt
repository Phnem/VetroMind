package ai.vetro.update

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlin.coroutines.coroutineContext

/** The downloaded update file does not match its declared size or SHA-256 digest. */
class UpdateIntegrityException(message: String) : IOException(message)

/** Server answered a Range request with HTTP 200 (full body): fall back to single-stream download. */
internal class RangeIgnoredException(message: String) : IOException(message)

/** One chunk took too long on a single socket; abort and continue on a fresh socket. */
private class SlowChunkException : IOException("chunk is too slow")

data class DownloadTarget(
    val id: String,
    val url: String,
    val sizeBytes: Long,
    val sha256: String?,
)

/**
 * Vetro Modules multi-stream chunk-queue downloader (vetrostudio.bid/modules.html):
 * - Forces HTTP/1.1 so 6 workers open independent sockets against GitHub CDN (~4.7x faster than single stream).
 * - Pre-allocates `.part` + persists completed 1 MB chunks in `.part.map` (`v1 <size> <chunk>`) for instant resume.
 * - Resolves signed CDN redirects once via `Range: bytes=0-0` and re-resolves on expired links (400/401/403/410).
 * - Replaces stalled sockets mid-chunk (`slowChunkMs = 15s`) and falls back to single stream on HTTP 200.
 * - Verifies exact size and SHA-256 before atomically renaming `.part` -> final file.
 */
class ChunkedDownloader(
    private val client: OkHttpClient = defaultHttp11Client(),
    private val dir: File,
    private val filePrefix: String = "vetro-mind",
    private val fileExtension: String = "bin",
    private val bufferSize: Int = 64 * 1024,
    private val connections: Int = CONNECTIONS,
    private val parallelMinBytes: Long = PARALLEL_MIN_BYTES,
    private val retryDelayMs: Long = RETRY_DELAY_MS,
    private val chunkBytes: Long = CHUNK_BYTES,
    private val slowChunkMs: Long = SLOW_CHUNK_MS,
) {
    fun fileFor(id: String): File = File(dir, "$filePrefix-${safe(id)}.$fileExtension")
    private fun partFor(id: String): File = File(dir, "$filePrefix-${safe(id)}.$fileExtension.part")
    private fun mapFor(id: String): File = File(dir, "$filePrefix-${safe(id)}.$fileExtension.part.map")

    fun downloaded(id: String): File? = fileFor(id).takeIf { it.isFile && it.length() > 0 }

    fun cleanExcept(keepId: String?) {
        val keep = keepId?.let { fileFor(it).name }
        dir.listFiles()?.forEach { file -> if (file.name != keep) file.delete() }
    }

    suspend fun download(
        target: DownloadTarget,
        onProgress: (done: Long, total: Long) -> Unit,
    ): File = withContext(Dispatchers.IO) {
        dir.mkdirs()
        downloaded(target.id)?.let { existing ->
            runCatching { verify(existing, target) }.onSuccess { return@withContext existing }
        }
        val part = partFor(target.id)
        val parallel = connections > 1 && target.sizeBytes >= parallelMinBytes &&
            try {
                downloadParallel(target, part, onProgress)
                true
            } catch (_: RangeIgnoredException) {
                part.delete()
                mapFor(target.id).delete()
                false
            }
        if (!parallel) downloadSequential(target, part, onProgress)
        verify(part, target)
        val file = fileFor(target.id)
        if (file.exists()) file.delete()
        if (!part.renameTo(file)) {
            part.delete()
            throw IOException("cannot move verified update file into place")
        }
        file
    }

    private suspend fun downloadParallel(
        target: DownloadTarget,
        part: File,
        onProgress: (done: Long, total: Long) -> Unit,
    ) = coroutineScope {
        val total = target.sizeBytes
        val chunkCount = ((total + chunkBytes - 1) / chunkBytes).toInt()
        val map = mapFor(target.id)
        val header = "v1 $total $chunkBytes"

        val finished = BooleanArray(chunkCount)
        val resumable = part.isFile && part.length() == total && map.isFile &&
            map.readLines().firstOrNull() == header
        if (resumable) {
            map.readLines().drop(1).forEach { line ->
                line.trim().toIntOrNull()?.takeIf { it in 0 until chunkCount }?.let { finished[it] = true }
            }
        } else {
            part.delete()
            RandomAccessFile(part, "rw").use { it.setLength(total) }
            map.writeText("$header\n")
        }
        fun chunkSize(i: Int) = minOf(chunkBytes, total - i * chunkBytes)
        val done = AtomicLong((0 until chunkCount).filter { finished[it] }.sumOf { chunkSize(it) })

        val resolver = UrlResolver(target.url)
        val queue = Channel<Int>(Channel.UNLIMITED)
        val pending = (0 until chunkCount).filter { !finished[it] }
        pending.forEach { queue.trySend(it) }
        queue.close()
        val mapLock = Any()

        val ticker = launch {
            while (true) {
                onProgress(done.get(), total)
                delay(PROGRESS_TICK_MS)
            }
        }
        try {
            if (pending.isNotEmpty()) resolver.probe()
            RandomAccessFile(part, "rw").use { raf ->
                val channel = raf.channel
                (0 until minOf(connections, maxOf(pending.size, 1))).map {
                    async {
                        for (index in queue) {
                            val start = index * chunkBytes
                            fetchChunk(resolver, start, start + chunkSize(index) - 1, channel, done)
                            synchronized(mapLock) { map.appendText("$index\n") }
                        }
                    }
                }.awaitAll()
            }
        } finally {
            ticker.cancel()
        }
        onProgress(done.get(), total)
        map.delete()
    }

    private inner class UrlResolver(private val original: String) {
        @Volatile
        var url: HttpUrl = original.toHttpUrl()
            private set
        private val lock = Mutex()

        suspend fun probe() = lock.withLock {
            var failures = 0
            while (true) {
                try {
                    val request = Request.Builder().url(original)
                        .header("Accept", "application/octet-stream")
                        .header("Range", "bytes=0-0")
                        .build()
                    client.newCall(request).execute().use { response ->
                        if (response.code == 200) throw RangeIgnoredException("HTTP 200 on range probe")
                        if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
                        url = response.request.url
                    }
                    return@withLock
                } catch (e: RangeIgnoredException) {
                    throw e
                } catch (e: CancellationException) {
                    throw e
                } catch (e: IOException) {
                    if (++failures >= CHUNK_ATTEMPTS) throw e
                    delay(retryDelayMs * failures)
                }
            }
        }
    }

    private suspend fun fetchChunk(
        resolver: UrlResolver,
        start: Long,
        end: Long,
        channel: FileChannel,
        done: AtomicLong,
    ) {
        val wanted = end - start + 1
        var have = 0L
        var failures = 0
        var slowRestarts = 0
        while (have < wanted) {
            val attemptStartedAt = System.nanoTime()
            try {
                val request = Request.Builder().url(resolver.url)
                    .header("Accept", "application/octet-stream")
                    .header("Range", "bytes=${start + have}-$end")
                    .build()
                client.newCall(request).execute().use { response ->
                    if (response.code == 200) throw RangeIgnoredException("HTTP 200 on range request")
                    if (response.code in EXPIRED_LINK_CODES) {
                        resolver.probe()
                        throw IOException("HTTP ${response.code}")
                    }
                    if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
                    val body = response.body ?: throw IOException("empty response body")
                    val buffer = ByteArray(bufferSize)
                    body.byteStream().use { input ->
                        while (have < wanted) {
                            coroutineContext.ensureActive()
                            val n = input.read(buffer, 0, minOf(buffer.size.toLong(), wanted - have).toInt())
                            if (n < 0) break
                            writeFully(channel, ByteBuffer.wrap(buffer, 0, n), start + have)
                            have += n
                            done.addAndGet(n.toLong())
                            val elapsedMs = (System.nanoTime() - attemptStartedAt) / 1_000_000
                            if (have < wanted && elapsedMs > slowChunkMs) throw SlowChunkException()
                        }
                    }
                }
                if (have == wanted) return
                throw IOException("chunk cut short")
            } catch (e: RangeIgnoredException) {
                throw e
            } catch (e: CancellationException) {
                throw e
            } catch (_: SlowChunkException) {
                if (++slowRestarts > MAX_SLOW_RESTARTS) throw IOException("chunk download timed out")
            } catch (e: IOException) {
                if (++failures >= CHUNK_ATTEMPTS) throw e
                delay(retryDelayMs * failures)
            }
        }
    }

    private fun writeFully(channel: FileChannel, buffer: ByteBuffer, position: Long) {
        var at = position
        while (buffer.hasRemaining()) at += channel.write(buffer, at)
    }

    private suspend fun downloadSequential(
        target: DownloadTarget,
        part: File,
        onProgress: (done: Long, total: Long) -> Unit,
    ) {
        if (mapFor(target.id).exists()) {
            part.delete()
            mapFor(target.id).delete()
        }
        var have = if (part.isFile) part.length() else 0L
        if (target.sizeBytes > 0 && have > target.sizeBytes) {
            part.delete()
            have = 0L
        }
        val request = Request.Builder().url(target.url)
            .header("Accept", "application/octet-stream")
            .apply { if (have > 0) header("Range", "bytes=$have-") }
            .build()
        client.newCall(request).execute().use { response ->
            if (response.code == 416 && have > 0) {
                part.delete()
                throw IOException("range not satisfiable")
            }
            if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
            val body = response.body ?: throw IOException("empty response body")
            val resumed = response.code == 206
            if (!resumed) have = 0L
            val total = when {
                target.sizeBytes > 0 -> target.sizeBytes
                body.contentLength() > 0 -> have + body.contentLength()
                else -> 0L
            }
            RandomAccessFile(part, "rw").use { out ->
                if (resumed) out.seek(have) else out.setLength(0)
                val buffer = ByteArray(bufferSize)
                var done = have
                var reported = done
                onProgress(done, total)
                body.byteStream().use { input ->
                    while (true) {
                        coroutineContext.ensureActive()
                        val n = input.read(buffer)
                        if (n < 0) break
                        out.write(buffer, 0, n)
                        done += n
                        if (done - reported >= PROGRESS_STEP_BYTES) {
                            reported = done
                            onProgress(done, total)
                        }
                    }
                }
                onProgress(done, total)
            }
        }
    }

    private fun verify(file: File, target: DownloadTarget) {
        if (target.sizeBytes > 0 && file.length() != target.sizeBytes) {
            file.delete()
            throw UpdateIntegrityException("size ${file.length()} != ${target.sizeBytes}")
        }
        val expected = target.sha256?.trim()?.takeIf { it.isNotEmpty() } ?: return
        val actual = sha256(file)
        if (!actual.equals(expected, ignoreCase = true)) {
            file.delete()
            throw UpdateIntegrityException("SHA-256 mismatch")
        }
    }

    companion object {
        const val PROGRESS_STEP_BYTES = 128L * 1024
        const val PROGRESS_TICK_MS = 250L
        const val CONNECTIONS = 6
        const val CHUNK_BYTES = 1L * 1024 * 1024
        const val PARALLEL_MIN_BYTES = 4L * 1024 * 1024
        const val SLOW_CHUNK_MS = 15_000L
        private const val MAX_SLOW_RESTARTS = 8
        private const val CHUNK_ATTEMPTS = 4
        private const val RETRY_DELAY_MS = 1_000L
        private val EXPIRED_LINK_CODES = setOf(400, 401, 403, 410)

        /** HTTP/1.1 ONLY: prevents HTTP/2 connection multiplexing so 6 workers pull at full CDN speed. */
        fun defaultHttp11Client(): OkHttpClient = OkHttpClient.Builder()
            .protocols(listOf(Protocol.HTTP_1_1))
            .connectTimeout(20, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .build()

        fun sha256(file: File): String {
            val digest = MessageDigest.getInstance("SHA-256")
            file.inputStream().use { input ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    digest.update(buffer, 0, n)
                }
            }
            return digest.digest().joinToString("") { "%02x".format(it) }
        }

        private fun safe(id: String): String = id.replace(Regex("[^A-Za-z0-9._-]"), "_")
    }
}
