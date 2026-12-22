package ai.vetro.update

import java.io.File

sealed interface PackageVerdict {
    data object Ok : PackageVerdict
    data class Rejected(val reason: String) : PackageVerdict
}

expect fun updateCacheDir(): File

expect fun isUnmeteredNetwork(): Boolean

/** Whether this install can put a new version in place by itself, with no installer window. */
expect fun stagesSilently(): Boolean

/** Whether a downloaded version will go in by itself while the app is off the screen. */
expect fun installsInBackground(): Boolean

expect fun verifyDownloadedPackage(file: File, release: UpdateRelease): PackageVerdict

/** For a silent release: unpacks it beside the running version and returns the new program. */
expect fun stageUpdate(file: File, release: UpdateRelease): File

/** The new program, when [release] is already in place and waits for a restart. */
expect fun stagedUpdate(release: UpdateRelease): File?

/** It was tried and did not come up, so it is not tried again on its own. */
expect fun updateFailedToStart(release: UpdateRelease): Boolean

/** Leaves and comes back on the staged version; [hidden] keeps the window in the tray. */
expect fun restartIntoUpdate(hidden: Boolean, onBeforeExit: () -> Unit): Boolean

expect fun canInstallUpdate(): Boolean

expect fun openInstallPermissionSettings(): Boolean

/**
 * Hands the verified installer package to the OS installer.
 * On Desktop Windows, invokes [onBeforeExit] (to stop local `vetro-hostd`), spawns a detached
 * `msiexec /i "<msi>" /qb!` + relaunch helper, and exits the process cleanly.
 * On Android, clears stale PackageInstaller sessions and opens the system package installer via FileProvider.
 */
expect fun launchSystemInstaller(file: File, onBeforeExit: () -> Unit): Boolean
