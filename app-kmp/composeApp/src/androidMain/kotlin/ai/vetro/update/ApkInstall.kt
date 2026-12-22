package ai.vetro.update

import ai.vetro.AndroidPlatformHolder
import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.compose.runtime.mutableIntStateOf
import androidx.core.content.pm.PackageInfoCompat
import java.io.File
import java.lang.ref.WeakReference
import java.util.Locale
import kotlin.concurrent.thread

private const val SERVICE_ID = 7401
private const val CHANNEL = "updates"
private const val EXTRA_QUIET = "quiet"
private const val EXTRA_SILENT = "silent"
private const val EXTRA_APK = "apk"
private const val REFUSED = "silent_install_refused"
private const val TAG = "VetroUpdate"

// Long enough to glance at another app and come back. A short service may run for about three minutes.
private const val AWAY_MS = 60_000L

/** Android 12 lets an app replace itself without a dialog, once it is allowed to install packages at all. */
fun installsWithoutAsking(ctx: Context): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && ctx.packageManager.canRequestPackageInstalls() &&
        !silenceRefused(ctx)

// Some systems (HyperOS in China) fail any session that asks for no dialog instead of showing the dialog. That is
// remembered until the system itself is updated. The counter redraws a banner that is already on screen.
private val refusals = mutableIntStateOf(0)

private fun silenceRefused(ctx: Context): Boolean {
    refusals.intValue
    return ctx.getSharedPreferences("vetro_update", Context.MODE_PRIVATE).getString(REFUSED, null) ==
        Build.VERSION.INCREMENTAL
}

private fun rememberSilenceRefused(ctx: Context) {
    ctx.getSharedPreferences("vetro_update", Context.MODE_PRIVATE).edit()
        .putString(REFUSED, Build.VERSION.INCREMENTAL).apply()
    refusals.intValue++
}

/** Hands [apk] to PackageInstaller. [quiet] gives up instead of showing the system's confirmation. */
internal fun commitApk(ctx: Context, apk: File, quiet: Boolean): Boolean = runCatching {
    val installer = ctx.packageManager.packageInstaller
    // HyperOS / MIUI safeguard from Vetro Collection: abandon any stalled PackageInstaller sessions first.
    installer.mySessions.forEach { runCatching { installer.abandonSession(it.sessionId) } }
    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
    params.setAppPackageName(ctx.packageName)
    val silent = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !silenceRefused(ctx)
    if (silent) params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
    val id = installer.createSession(params)
    installer.openSession(id).use { session ->
        session.openWrite("base.apk", 0, apk.length()).use { out ->
            apk.inputStream().use { it.copyTo(out) }
            session.fsync(out)
        }
        val result = Intent(ctx, UpdateInstallReceiver::class.java)
            .putExtra(EXTRA_QUIET, quiet)
            .putExtra(EXTRA_SILENT, silent)
            .putExtra(EXTRA_APK, apk.absolutePath)
        // Mutable: the system fills in the status, and the intent names its own receiver.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        session.commit(PendingIntent.getBroadcast(ctx, id, result, flags).intentSender)
    }
    true
}.onFailure { Log.w(TAG, "install session failed", it) }.getOrDefault(false)

class UpdateInstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        Log.i(TAG, "install status $status ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty()}")
        val refused = status == PackageInstaller.STATUS_FAILURE_ABORTED &&
            intent.getBooleanExtra(EXTRA_SILENT, false) &&
            intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty().contains("Permission denied")
        if (refused) {
            rememberSilenceRefused(context)
            // Somebody pressed the button, so ask again the ordinary way. A quiet attempt just ends here.
            val apk = intent.getStringExtra(EXTRA_APK)?.let(::File)
            if (!intent.getBooleanExtra(EXTRA_QUIET, false) && apk != null) {
                val pending = goAsync()
                thread {
                    try {
                        commitApk(context.applicationContext, apk, quiet = false)
                    } finally {
                        pending.finish()
                    }
                }
            }
            return
        }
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

// Set by the activity as it comes and goes.
@Volatile
private var onScreen = false
private var waiting: QuietInstallService? = null

/**
 * Called as the app leaves the screen: a downloaded version goes in once it has been away for a minute. The wait
 * is held by a short foreground service, because HyperOS freezes a process seconds after it leaves and holds back
 * its jobs and alarms.
 */
fun scheduleQuietInstall(ctx: Context) {
    onScreen = false
    if (!installsWithoutAsking(ctx) || newerApk(ctx) == null) return
    // Refused if the system no longer counts the app as just left: the banner is still there next time.
    runCatching { ctx.startForegroundService(Intent(ctx, QuietInstallService::class.java)) }
        .onSuccess { Log.i(TAG, "quiet install due in ${AWAY_MS / 1000}s") }
        .onFailure { Log.w(TAG, "quiet install not scheduled", it) }
}

/** The service ends itself rather than being stopped: stopping one before it has reached the foreground crashes. */
fun cancelQuietInstall() {
    onScreen = true
    waiting?.end()
}

private fun quietInstall(ctx: Context) {
    val busy = inUse(ctx)
    val apk = if (busy || !installsWithoutAsking(ctx)) null else newerApk(ctx)
    val verdict = apk?.let { verifyApk(it) }
    Log.i(TAG, "quiet install: busy=$busy apk=${apk?.name} verdict=$verdict")
    if (apk != null && verdict == PackageVerdict.Ok) commitApk(ctx, apk, quiet = true)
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

/** On screen, lent to a picker, or waiting for a task in a foreground service: not the moment to be replaced. */
private fun inUse(ctx: Context): Boolean {
    val system = ctx.getSystemService(ActivityManager::class.java) ?: return true
    // A file picker or the camera opened from here sits on top of this app's own task and owes it an answer.
    val lent = system.appTasks.any { task ->
        runCatching { task.taskInfo.topActivity?.packageName }.getOrNull()?.let { it != ctx.packageName } == true
    }
    @Suppress("DEPRECATION") // Still lists the caller's own services, which is all this asks.
    val services = system.getRunningServices(Int.MAX_VALUE).orEmpty()
    val working = services.any {
        it.foreground && it.service.packageName == ctx.packageName &&
            it.service.className != QuietInstallService::class.java.name
    }
    return onScreen || lent || working
}

class QuietInstallService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private val install = Runnable {
        thread {
            quietInstall(applicationContext)
            main.post(::end)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        AndroidPlatformHolder.appContext = WeakReference(applicationContext)
        val notification = notification()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(SERVICE_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE)
        } else {
            startForeground(SERVICE_ID, notification)
        }
        waiting = this
        main.removeCallbacks(install)
        if (onScreen) end() else main.postDelayed(install, AWAY_MS)
        return START_NOT_STICKY
    }

    private fun notification(): Notification {
        val ru = Locale.getDefault().language == "ru"
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, if (ru) "Обновления" else "Updates", NotificationManager.IMPORTANCE_MIN),
        )
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentTitle("Vetro Mind")
            .setContentText(if (ru) "Обновление ставится в фоне" else "Updating in the background")
            .build()
    }

    fun end() {
        main.removeCallbacks(install)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    // Android 14 ends a short service that outstays its time, and complains if it does not leave by itself.
    override fun onTimeout(startId: Int) = end()

    override fun onDestroy() {
        main.removeCallbacks(install)
        if (waiting === this) waiting = null
    }
}
