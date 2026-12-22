package ai.vetro.update

import ai.vetro.PlatformKind
import ai.vetro.currentPlatform
import okhttp3.Request
import java.awt.Desktop
import java.io.File
import java.io.FileInputStream
import kotlin.system.exitProcess

actual fun updateCacheDir(): File {
    val base = System.getenv("LOCALAPPDATA")?.let { File(it, "VetroMind") }
        ?: File(System.getProperty("user.home"), ".vetro-mind")
    return File(base, "updates")
}

actual fun isUnmeteredNetwork(): Boolean = true

actual fun stagesSilently(): Boolean = SilentInstall.current.supported

actual fun installsInBackground(): Boolean = false

actual fun stageUpdate(file: File, release: UpdateRelease): File = SilentInstall.current.stage(file, release.tag)

actual fun stagedUpdate(release: UpdateRelease): File? = SilentInstall.current.staged(release.tag)

actual fun updateFailedToStart(release: UpdateRelease): Boolean = SilentInstall.current.failedToStart(release.tag)

actual fun restartIntoUpdate(hidden: Boolean, onBeforeExit: () -> Unit): Boolean {
    // The host first: it runs from the folder that is about to be left.
    runCatching { onBeforeExit() }
    val code = runCatching { SilentInstall.current.restart(hidden) }.getOrNull() ?: return false
    Thread {
        Thread.sleep(350)
        exitProcess(code)
    }.start()
    return true
}

private fun signatureText(url: String): String? = runCatching {
    ChunkedDownloader.defaultHttp11Client().newCall(Request.Builder().url(url).build()).execute().use { response ->
        response.body?.takeIf { response.isSuccessful }?.source()?.let { source ->
            source.request(MAX_SIGNATURE_BYTES)
            source.buffer.readUtf8(minOf(source.buffer.size, MAX_SIGNATURE_BYTES))
        }
    }
}.getOrNull()

private const val MAX_SIGNATURE_BYTES = 4096L

actual fun verifyDownloadedPackage(file: File, release: UpdateRelease): PackageVerdict {
    if (!file.isFile || file.length() < 64 * 1024) {
        return PackageVerdict.Rejected("installer file is missing or truncated")
    }
    if (release.silent) {
        val signature = release.signatureUrl?.let(::signatureText)
            ?: return PackageVerdict.Rejected("the signature could not be read")
        return if (UpdateSignature.matches(file, release.tag, signature)) PackageVerdict.Ok
        else PackageVerdict.Rejected("the signature does not match")
    }
    if (currentPlatform() == PlatformKind.Windows) {
        // Verify MSI OLE Compound File magic header: D0 CF 11 E0 A1 B1 1A E1
        val expected = byteArrayOf(
            0xD0.toByte(), 0xCF.toByte(), 0x11, 0xE0.toByte(),
            0xA1.toByte(), 0xB1.toByte(), 0x1A, 0xE1.toByte(),
        )
        val header = ByteArray(8)
        val read = runCatching { FileInputStream(file).use { it.read(header) } }.getOrDefault(0)
        if (read != 8 || !header.contentEquals(expected)) {
            return PackageVerdict.Rejected("invalid MSI package header")
        }
    }
    return PackageVerdict.Ok
}

actual fun canInstallUpdate(): Boolean = true

actual fun openInstallPermissionSettings(): Boolean = true

actual fun launchSystemInstaller(file: File, onBeforeExit: () -> Unit): Boolean {
    return when (currentPlatform()) {
        PlatformKind.Windows -> runCatching {
            // A machine-wide MSI requests elevation itself. Let Windows Installer handle files in use.
            runCatching { onBeforeExit() }
            val installer = File(System.getenv("SystemRoot") ?: "C:\\Windows", "System32\\msiexec.exe")
            ProcessBuilder(installer.absolutePath, "/i", file.absolutePath).start()
            Thread {
                Thread.sleep(350)
                exitProcess(0)
            }.start()
            true
        }.getOrDefault(false)

        PlatformKind.MacOs -> runCatching {
            ProcessBuilder("open", file.absolutePath).start()
            true
        }.getOrDefault(false)

        PlatformKind.Linux -> runCatching {
            if (Desktop.isDesktopSupported()) {
                Desktop.getDesktop().open(file)
                true
            } else {
                ProcessBuilder("xdg-open", file.absolutePath).start()
                true
            }
        }.getOrDefault(false)

        PlatformKind.Android -> false
    }
}
