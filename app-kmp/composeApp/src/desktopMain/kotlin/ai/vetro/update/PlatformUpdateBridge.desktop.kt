package ai.vetro.update

import ai.vetro.PlatformKind
import ai.vetro.currentPlatform
import java.awt.Desktop
import java.io.File
import java.io.FileInputStream
import kotlin.system.exitProcess

actual fun updateCacheDir(): File {
    val base = System.getenv("LOCALAPPDATA")?.let { File(it, "VetroMind") }
        ?: File(System.getProperty("user.home"), ".vetro-mind")
    return File(base, "updates")
}

actual fun updateFileExtension(): String = when (currentPlatform()) {
    PlatformKind.Windows -> "msi"
    PlatformKind.Linux -> "deb"
    PlatformKind.MacOs -> "dmg"
    PlatformKind.Android -> "apk"
}

actual fun isUnmeteredNetwork(): Boolean = true

actual fun verifyDownloadedPackage(file: File): PackageVerdict {
    if (!file.isFile || file.length() < 64 * 1024) {
        return PackageVerdict.Rejected("installer file is missing or truncated")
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
