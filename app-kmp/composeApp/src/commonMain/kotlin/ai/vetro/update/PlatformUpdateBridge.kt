package ai.vetro.update

import java.io.File

sealed interface PackageVerdict {
    data object Ok : PackageVerdict
    data class Rejected(val reason: String) : PackageVerdict
}

expect fun updateCacheDir(): File

expect fun updateFileExtension(): String

expect fun isUnmeteredNetwork(): Boolean

expect fun verifyDownloadedPackage(file: File): PackageVerdict

expect fun canInstallUpdate(): Boolean

expect fun openInstallPermissionSettings(): Boolean

/**
 * Hands the verified installer package to the OS installer.
 * On Desktop Windows, invokes [onBeforeExit] (to stop local `vetro-hostd`), spawns a detached
 * `msiexec /i "<msi>" /qb!` + relaunch helper, and exits the process cleanly.
 * On Android, clears stale PackageInstaller sessions and opens the system package installer via FileProvider.
 */
expect fun launchSystemInstaller(file: File, onBeforeExit: () -> Unit): Boolean
