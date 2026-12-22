package ai.vetro.update

import ai.vetro.AppMeta
import ai.vetro.PlatformKind
import ai.vetro.currentPlatform
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.zip.ZipInputStream

/** The same file vetro-launcher reads; it alone moves [current], the app only stages [pending]. */
@Serializable
internal data class InstallPointer(
    val current: String? = null,
    val previous: String? = null,
    val pending: String? = null,
    val failed: List<String> = emptyList(),
    val fallback: String? = null,
    val hidden: Boolean = false,
)

/**
 * Updates without an installer. New versions are unpacked into [root], in the user's own folder, beside the
 * one that runs; vetro-launcher there switches to them. What the MSI put into Program Files stays as it is and
 * keeps its shortcuts: on start it hands over to a newer version.
 */
internal class SilentInstall(
    private val root: File,
    /** The running "Vetro Mind.exe"; null outside a packaged app, where there is nothing to replace. */
    private val self: File?,
    private val launcherSource: File?,
    private val version: String = AppMeta.VERSION,
    private val startedByLauncher: Boolean = System.getenv("VETRO_LAUNCHER") != null,
    private val spawn: (List<String>) -> Unit = { command ->
        ProcessBuilder(command)
            .redirectOutput(ProcessBuilder.Redirect.DISCARD)
            .redirectError(ProcessBuilder.Redirect.DISCARD)
            .start()
    },
) {
    private val json = Json { ignoreUnknownKeys = true; prettyPrint = true; encodeDefaults = true }
    private val pointerFile = File(root, "current.json")
    private val versions = File(root, "versions")
    private val launcher = File(root, LAUNCHER)

    val supported: Boolean get() = self != null && launcherSource?.isFile == true

    /** The folder of the running version when it is one of ours. */
    private val ownVersionDir: File? = self?.parentFile?.takeIf { it.parentFile?.canonicalFile == versions.canonicalFile }

    val underLauncher: Boolean get() = startedByLauncher && ownVersionDir != null

    fun pointer(): InstallPointer = runCatching { json.decodeFromString<InstallPointer>(pointerFile.readText()) }
        .getOrDefault(InstallPointer())

    private fun save(pointer: InstallPointer) {
        root.mkdirs()
        val temp = File(root, "current.json.app")
        temp.writeText(json.encodeToString(InstallPointer.serializer(), pointer))
        Files.move(temp.toPath(), pointerFile.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
    }

    private fun directoryName(tag: String): String? = tag.removePrefix("v").removePrefix("V")
        .takeIf { name -> name.isNotEmpty() && !name.startsWith(".") && name.all { it.isLetterOrDigit() || it in ".-_" } }

    private fun program(name: String) = File(File(versions, name), APP)

    fun staged(tag: String): File? {
        val name = directoryName(tag) ?: return null
        val pointer = pointer()
        return program(name).takeIf { (pointer.pending == name || pointer.current == name) && it.isFile }
    }

    fun failedToStart(tag: String): Boolean = directoryName(tag) in pointer().failed

    /** Unpacks a verified package and marks it to be switched to. The running version is not touched. */
    fun stage(zip: File, tag: String): File {
        val name = directoryName(tag) ?: throw IOException("unusable version name: $tag")
        val target = File(versions, name)
        val temp = File(versions, "$name.tmp")
        temp.deleteRecursively()
        if (!program(name).isFile) {
            if (!temp.mkdirs()) throw IOException("cannot create $temp")
            unzip(zip, temp)
            if (!File(temp, APP).isFile) throw IOException("the package has no $APP")
        }
        installLauncher()
        val before = pointer()
        // The pointer first: the launcher removes versions it does not name.
        save(before.copy(
            pending = name,
            failed = before.failed - name,
            fallback = if (ownVersionDir == null) self?.absolutePath else before.fallback,
        ))
        if (temp.exists()) {
            target.deleteRecursively()
            if (!temp.renameTo(target)) throw IOException("cannot move the new version into place")
        }
        return program(name)
    }

    private fun installLauncher() {
        val source = launcherSource?.takeIf { it.isFile } ?: throw IOException("the launcher is not in this build")
        root.mkdirs()
        if (launcher.isFile && launcher.readBytes().contentEquals(source.readBytes())) return
        runCatching { Files.copy(source.toPath(), launcher.toPath(), StandardCopyOption.REPLACE_EXISTING) }
            // A running launcher cannot be replaced, and the one that runs already works.
            .onFailure { if (!launcher.isFile) throw it }
    }

    private fun unzip(zip: File, into: File) {
        val base = into.canonicalFile.toPath()
        ZipInputStream(zip.inputStream().buffered()).use { input ->
            while (true) {
                val entry = input.nextEntry ?: break
                val out = File(into, entry.name).canonicalFile
                if (!out.toPath().startsWith(base)) throw IOException("bad entry in the package: ${entry.name}")
                if (entry.isDirectory) {
                    out.mkdirs()
                } else {
                    out.parentFile.mkdirs()
                    out.outputStream().use { input.copyTo(it) }
                }
            }
        }
    }

    /**
     * At start: when a newer version than this program is in place, starts it and returns true. The caller
     * then leaves. Never from a version folder, where the launcher has already chosen.
     */
    fun handOff(args: List<String>): Boolean {
        if (!supported || ownVersionDir != null) return false
        val pointer = pointer()
        val target = pointer.pending ?: pointer.current ?: return false
        if (!ReleaseVersion.isNewer(target, version) || !program(target).isFile) return false
        return startLauncher(args)
    }

    private fun startLauncher(args: List<String>): Boolean =
        launcher.isFile && runCatching { spawn(listOf(launcher.absolutePath) + args) }.isSuccess

    /**
     * Arranges to come back on the staged version. Returns the code this process should exit with, or null
     * when there is nothing to switch to.
     */
    fun restart(hidden: Boolean): Int? {
        val pointer = pointer()
        val pending = pointer.pending ?: return null
        if (!program(pending).isFile) return null
        save(pointer.copy(hidden = hidden))
        if (underLauncher) return RESTART_CODE
        return if (startLauncher(emptyList())) 0 else null
    }

    /** Tells the launcher this version came up. */
    fun markHealthy() {
        ownVersionDir?.let { runCatching { File(it, "healthy").writeText("") } }
    }

    companion object {
        const val APP = "Vetro Mind.exe"
        const val LAUNCHER = "vetro-launcher.exe"
        const val RESTART_CODE = 75

        val current: SilentInstall by lazy {
            val windows = currentPlatform() == PlatformKind.Windows
            val local = System.getenv("LOCALAPPDATA")?.takeIf { windows }
            SilentInstall(
                root = File(local?.let { File(it, "VetroMind") } ?: File(System.getProperty("user.home"), ".vetro-mind"), "app"),
                self = System.getProperty("jpackage.app-path")?.takeIf { local != null }?.let(::File)?.takeIf { it.isFile },
                launcherSource = System.getProperty("compose.application.resources.dir")?.let { File(it, LAUNCHER) },
            )
        }
    }
}
