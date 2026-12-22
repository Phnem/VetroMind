package ai.vetro

import ai.vetro.model.HostHealth
import ai.vetro.update.ReleaseVersion
import ai.vetro.update.SilentInstall
import java.io.File
import java.net.ConnectException
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URI
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

internal fun hostExecutable(): File {
    val name = if (currentPlatform() == PlatformKind.Windows) "vetro-hostd.exe" else "vetro-hostd"
    val explicit = System.getenv("VETRO_HOSTD")?.takeIf { it.isNotBlank() }
    if (explicit != null) return File(explicit).also { require(it.isAbsolute) { "Нужен полный путь VETRO_HOSTD" } }
    val resources = System.getProperty("compose.application.resources.dir")
    if (resources != null) File(resources, name).takeIf { it.isFile }?.let { return it }
    error("Файл $name не найден. Установите пакет для своей ОС или задайте VETRO_HOSTD.")
}

internal class DesktopHost(
    private val executable: () -> File = ::hostExecutable,
    private val port: Int = 11435,
    private val dataDir: File? = null,
    /** After a silent update the host of the version before may still be running; it gives way. */
    private val replaceOlder: () -> Boolean = { SilentInstall.current.underLauncher },
) : LocalHost {
    private val lock = Mutex()
    private val json = Json { ignoreUnknownKeys = true }
    @Volatile private var child: Process? = null

    val ownsHost get() = child?.isAlive == true
    override val crashed get() = child?.isAlive == false

    private fun probe(): HostHealth? {
        val connection = URI("http://127.0.0.1:$port/api/v1/health").toURL()
            .openConnection(Proxy.NO_PROXY) as HttpURLConnection
        return try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 700
            connection.readTimeout = 1500
            check(connection.responseCode == 200)
            val text = connection.inputStream.use { it.readNBytes(4096).decodeToString() }
            json.decodeFromString<HostHealth>(text).also {
                check(it.service == "vetro-hostd" && it.status == "ok")
            }
        } catch (_: ConnectException) {
            null
        } catch (e: Exception) {
            error("Порт $port занят или хост не отвечает. Проверьте запущенные службы.")
        } finally {
            connection.disconnect()
        }
    }

    private suspend fun retire() {
        val connection = URI("http://127.0.0.1:$port/api/v1/host/stop").toURL()
            .openConnection(Proxy.NO_PROXY) as HttpURLConnection
        val accepted = runCatching {
            connection.requestMethod = "POST"
            connection.connectTimeout = 700
            connection.readTimeout = 3000
            connection.responseCode == 204
        }.getOrDefault(false)
        connection.disconnect()
        if (!accepted) return
        repeat(60) {
            delay(250)
            if (runCatching { probe() == null }.getOrDefault(false)) return
        }
    }

    override suspend fun start() = withContext(Dispatchers.IO) {
        lock.withLock {
            val running = probe()
            if (running != null && !ownsHost && replaceOlder() && ReleaseVersion.isNewer(AppMeta.VERSION, running.version)) {
                retire()
            }
            if (probe() != null) {
                if (crashed) child = null
                return@withLock
            }
            val process = child?.takeIf { it.isAlive } ?: run {
                val bin = executable()
                check(bin.isFile && bin.canExecute()) { "Нет исполняемого файла $bin" }
                val args = mutableListOf(bin.absolutePath, "--desktop-control", "--port", port.toString())
                dataDir?.let { args.addAll(listOf("--data-dir", it.absolutePath)) }
                ProcessBuilder(args).redirectOutput(ProcessBuilder.Redirect.DISCARD)
                    .redirectError(ProcessBuilder.Redirect.DISCARD).start().also { child = it }
            }
            repeat(80) {
                delay(250)
                val health = probe()
                if (health != null && health.pid == process.pid()) return@withLock
                if (!process.isAlive) {
                    child = null
                    if (health != null) return@withLock // another UI won the bind race
                    error("Хост завершился при запуске (код " + process.exitValue() + "). Проверьте порт и папку данных.")
                }
            }
            error("Хост не ответил за 20 секунд. Повторите подключение.")
        }
    }

    suspend fun stopOwned() = withContext(Dispatchers.IO) {
        lock.withLock {
            val process = child ?: return@withLock
            if (process.isAlive) {
                process.outputStream.bufferedWriter().use { it.write("shutdown\n") }
                check(process.waitFor(12, TimeUnit.SECONDS)) { "Хост ещё завершает работу." }
            }
            child = null
        }
    }
}
