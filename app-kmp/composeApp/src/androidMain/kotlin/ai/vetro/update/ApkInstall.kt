package ai.vetro.update

import ai.vetro.AndroidPlatformHolder
import android.app.ActivityManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.os.Build
import androidx.core.content.pm.PackageInfoCompat
import java.io.File
import java.lang.ref.WeakReference
import kotlin.concurrent.thread

private const val JOB_ID = 7401
private const val EXTRA_QUIET = "quiet"

// Long enough for a file picker or the camera to hand control back before the app is replaced under it.
private const val AWAY_MS = 3 * 60_000L

/** Android 12 lets an app replace itself without a dialog, once it is allowed to install packages at all. */
fun installsWithoutAsking(ctx: Context): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && ctx.packageManager.canRequestPackageInstalls()

/** Hands [apk] to PackageInstaller. [quiet] gives up instead of showing the system's confirmation. */
internal fun commitApk(ctx: Context, apk: File, quiet: Boolean): Boolean = runCatching {
    val installer = ctx.packageManager.packageInstaller
    // HyperOS / MIUI safeguard from Vetro Collection: abandon any stalled PackageInstaller sessions first.
    installer.mySessions.forEach { runCatching { installer.abandonSession(it.sessionId) } }
    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
    params.setAppPackageName(ctx.packageName)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
    }
    val id = installer.createSession(params)
    installer.openSession(id).use { session ->
        session.openWrite("base.apk", 0, apk.length()).use { out ->
            apk.inputStream().use { it.copyTo(out) }
            session.fsync(out)
        }
        val result = Intent(ctx, UpdateInstallReceiver::class.java).putExtra(EXTRA_QUIET, quiet)
        // Mutable: the system fills in the status, and the intent names its own receiver.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        session.commit(PendingIntent.getBroadcast(ctx, id, result, flags).intentSender)
    }
    true
}.getOrDefault(false)

class UpdateInstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        if (status != PackageInstaller.STATUS_PENDING_USER_ACTION) return
        if (intent.getBooleanExtra(EXTRA_QUIET, false)) {
            // The system wants a tap after all. Nobody is looking; the app offers it when it is next open.
            val session = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
            runCatching { context.packageManager.packageInstaller.abandonSession(session) }
            return
        }
        @Suppress("DEPRECATION")
        val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
        runCatching { context.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }
}

/** Called as the app leaves the screen: a downloaded version goes in once it has been away for a while. */
fun scheduleQuietInstall(ctx: Context) {
    if (!installsWithoutAsking(ctx) || newerApk(ctx) == null) return
    val job = JobInfo.Builder(JOB_ID, ComponentName(ctx, SilentInstallJob::class.java))
        .setMinimumLatency(AWAY_MS)
        .setOverrideDeadline(AWAY_MS * 3)
        .build()
    ctx.getSystemService(JobScheduler::class.java)?.schedule(job)
}

fun cancelQuietInstall(ctx: Context) {
    ctx.getSystemService(JobScheduler::class.java)?.cancel(JOB_ID)
}

private fun newerApk(ctx: Context): File? {
    val pm = ctx.packageManager
    val installed = runCatching { PackageInfoCompat.getLongVersionCode(pm.getPackageInfo(ctx.packageName, 0)) }
        .getOrNull() ?: return null
    return File(ctx.cacheDir, "updates").listFiles { file -> file.name.endsWith(".apk") }.orEmpty()
        .mapNotNull { apk ->
            val info = pm.getPackageArchiveInfo(apk.absolutePath, 0) ?: return@mapNotNull null
            val code = PackageInfoCompat.getLongVersionCode(info)
            if (code > installed) apk to code else null
        }
        .maxByOrNull { it.second }?.first
}

/** On screen, or working for the user in a foreground service: not the moment to be replaced. */
private fun inUse(): Boolean {
    val state = ActivityManager.RunningAppProcessInfo()
    ActivityManager.getMyMemoryState(state)
    return state.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE
}

class SilentInstallJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        val ctx = applicationContext
        AndroidPlatformHolder.appContext = WeakReference(ctx)
        thread {
            val apk = if (inUse() || !installsWithoutAsking(ctx)) null else newerApk(ctx)
            if (apk != null && verifyApk(apk) == PackageVerdict.Ok) commitApk(ctx, apk, quiet = true)
            jobFinished(params, false)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean = false
}
