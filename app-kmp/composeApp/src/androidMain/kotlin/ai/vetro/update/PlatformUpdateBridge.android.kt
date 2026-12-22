package ai.vetro.update

import ai.vetro.AndroidPlatformHolder
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.pm.PackageInfoCompat
import java.io.File
import java.security.MessageDigest

actual fun updateCacheDir(): File {
    val ctx = AndroidPlatformHolder.appContext?.get()
    return File(ctx?.cacheDir ?: File(System.getProperty("java.io.tmpdir")), "updates")
}

actual fun isUnmeteredNetwork(): Boolean {
    val ctx = AndroidPlatformHolder.appContext?.get() ?: return false
    val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return false
    val active = cm.activeNetwork ?: return false
    val caps = cm.getNetworkCapabilities(active) ?: return false
    return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
}

// Android keeps the program itself: a new version goes in through PackageInstaller, not beside this one.
actual fun stagesSilently(): Boolean = false

actual fun stageUpdate(file: File, release: UpdateRelease): File = file

actual fun stagedUpdate(release: UpdateRelease): File? = null

actual fun updateFailedToStart(release: UpdateRelease): Boolean = false

actual fun restartIntoUpdate(hidden: Boolean, onBeforeExit: () -> Unit): Boolean = false

actual fun installsInBackground(): Boolean =
    AndroidPlatformHolder.appContext?.get()?.let(::installsWithoutAsking) == true

actual fun verifyDownloadedPackage(file: File, release: UpdateRelease): PackageVerdict = verifyApk(file)

internal fun verifyApk(file: File): PackageVerdict {
    val ctx = AndroidPlatformHolder.appContext?.get()
        ?: return PackageVerdict.Rejected("missing android context")
    val pm = ctx.packageManager
    val archive = runCatching { archiveInfo(pm, file) }.getOrNull()
        ?: return PackageVerdict.Rejected("not a valid APK")
    if (archive.packageName != ctx.packageName) {
        return PackageVerdict.Rejected("package mismatch: ${archive.packageName}")
    }
    val installed = runCatching { installedWithSigners(pm, ctx.packageName) }.getOrNull()
        ?: return PackageVerdict.Rejected("cannot inspect installed app")
    if (PackageInfoCompat.getLongVersionCode(archive) < PackageInfoCompat.getLongVersionCode(installed)) {
        return PackageVerdict.Rejected("older versionCode")
    }
    val offeredSigners = extractSigners(archive)
    val currentSigners = extractSigners(installed)
    return if (offeredSigners.isNotEmpty() && offeredSigners == currentSigners) {
        PackageVerdict.Ok
    } else {
        PackageVerdict.Rejected("different signing certificate")
    }
}

actual fun canInstallUpdate(): Boolean {
    val ctx = AndroidPlatformHolder.appContext?.get() ?: return false
    return ctx.packageManager.canRequestPackageInstalls()
}

actual fun openInstallPermissionSettings(): Boolean {
    val ctx = AndroidPlatformHolder.appContext?.get() ?: return false
    return runCatching {
        val intent = Intent(
            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            Uri.parse("package:${ctx.packageName}"),
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        ctx.startActivity(intent)
        true
    }.getOrDefault(false)
}

actual fun launchSystemInstaller(file: File, onBeforeExit: () -> Unit): Boolean {
    val ctx = AndroidPlatformHolder.appContext?.get() ?: return false
    return commitApk(ctx, file, quiet = false)
}

@Suppress("DEPRECATION")
private fun archiveInfo(pm: PackageManager, file: File): PackageInfo? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        pm.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
    } else {
        pm.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNATURES)
    }

@Suppress("DEPRECATION")
private fun installedWithSigners(pm: PackageManager, pkg: String): PackageInfo =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        pm.getPackageInfo(pkg, PackageManager.GET_SIGNING_CERTIFICATES)
    } else {
        pm.getPackageInfo(pkg, PackageManager.GET_SIGNATURES)
    }

@Suppress("DEPRECATION")
private fun extractSigners(info: PackageInfo): List<String> {
    val raw = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        info.signingInfo?.apkContentsSigners
    } else {
        info.signatures
    }
    val digest = MessageDigest.getInstance("SHA-256")
    return raw.orEmpty().map { sig ->
        digest.reset()
        digest.digest(sig.toByteArray()).joinToString("") { "%02x".format(it) }
    }.sorted()
}
