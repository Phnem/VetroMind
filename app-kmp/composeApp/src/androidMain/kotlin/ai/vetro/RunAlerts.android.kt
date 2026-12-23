package ai.vetro

import ai.vetro.model.AgentRun
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.VetroSecondaryButton
import android.Manifest
import android.app.*
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.*
import java.util.UUID

private const val MONITOR = "run-monitor"
private const val RESULTS = "run-events"
private const val FOREGROUND_ID = 6103
private val watching = mutableStateListOf<String>()
private val Context.manager get() = getSystemService(NotificationManager::class.java)!!
private val Context.targets get() = getSharedPreferences("run-targets", Context.MODE_PRIVATE)

@Composable
internal actual fun RunAlertButton(run: AgentRun, endpoint: String, en: Boolean, notify: (String) -> Unit) {
    if (run.finished) return
    val context = LocalContext.current.applicationContext
    val active = run.id in watching
    fun watch() {
        if (!context.manager.areNotificationsEnabled()) {
            notify(if (en) "Enable notifications in Android settings" else "Включите уведомления в настройках Android")
            return
        }
        val intent = Intent(context, RunAlertService::class.java).putExtra("endpoint", endpoint)
            .putExtra("run", run.id).putExtra("en", en)
            .putExtra("steps", run.steps.filter { it.status == "ok" }.map { it.id }.toIntArray())
            .putExtra("media", run.gens.filter { it.status == "done" }.map { it.id }.toTypedArray())
        runCatching { context.startForegroundService(intent) }.onFailure {
            notify(if (en) "Unable to start alerts" else "Не удалось включить уведомления")
        }
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (it) watch() else notify(if (en) "Notifications disabled" else "Уведомления отключены")
    }
    VetroSecondaryButton(
        if (active) (if (en) "Stop alerts" else "Отключить уведомления")
        else (if (en) "Notify when done" else "Уведомить о завершении"),
        onClick = {
            when {
                active -> context.startService(Intent(context, RunAlertService::class.java).putExtra("stop", run.id))
                Build.VERSION.SDK_INT >= 33 && context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED ->
                    permission.launch(Manifest.permission.POST_NOTIFICATIONS)
                else -> watch()
            }
        }, icon = Icons.Outlined.Notifications)
}

internal actual fun stopRunAlerts() {
    val context = AndroidPlatformHolder.appContext?.get() ?: return
    context.stopService(Intent(context, RunAlertService::class.java))
    context.targets.edit().clear().apply()
    for (n in context.manager.activeNotifications) {
        if (n.notification.channelId == RESULTS) context.manager.cancel(n.tag, n.id)
    }
}

// Only consume a nonce previously issued by this app. MainActivity is exported.
internal fun Context.receiveRunAlert(intent: Intent?) {
    val key = intent?.getStringExtra("vetro.run.alert") ?: return
    val target = targets.getString(key, null)?.split('|') ?: return
    targets.edit().remove(key).apply()
    if (target.size == 3) notificationTarget.value = AlertTarget(target[0], target[1].ifBlank { null }, target[2] == "true")
}

class RunAlertService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val jobs = mutableMapOf<String, Job>()

    override fun onBind(intent: Intent?) = null
    override fun onCreate() {
        super.onCreate()
        manager.createNotificationChannel(NotificationChannel(MONITOR, "Vetro Mind", NotificationManager.IMPORTANCE_LOW))
        manager.createNotificationChannel(NotificationChannel(RESULTS, "Vetro Mind · AI", NotificationManager.IMPORTANCE_DEFAULT))
    }

    private fun notification(channel: String, label: String, event: RunProgress? = null): Notification {
        val open = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val key = UUID.randomUUID().toString()
        if (event != null) {
            targets.edit().putString(key, listOf(event.chat, event.branch.orEmpty(), event.saved.toString()).joinToString("|")).apply()
            open.putExtra("vetro.run.alert", key)
        }
        return Notification.Builder(this, channel).setContentTitle("Vetro Mind").setContentText(label)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setSmallIcon(ai.vetro.app.R.drawable.ic_stat_vetro)
            .setAutoCancel(event != null).setOngoing(channel == MONITOR)
            .setContentIntent(PendingIntent.getActivity(this, key.hashCode(), open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .build()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val stop = intent?.getStringExtra("stop")
        if (stop != null) {
            jobs[stop]?.cancel()
            if (jobs.isEmpty()) stopSelf()
            return START_NOT_STICKY
        }
        val run = intent?.getStringExtra("run") ?: return START_NOT_STICKY
        val endpoint = intent.getStringExtra("endpoint") ?: return START_NOT_STICKY
        val en = intent.getBooleanExtra("en", false)
        startForeground(FOREGROUND_ID, notification(MONITOR, if (en) "Waiting for your PC" else "Ожидаем результат с ПК"))
        if (run in jobs) return START_NOT_STICKY
        watching.add(run)
        val steps = intent.getIntArrayExtra("steps")?.toMutableSet() ?: mutableSetOf()
        val media = intent.getStringArrayExtra("media")?.toMutableSet() ?: mutableSetOf()
        val task = scope.launch(start = CoroutineStart.LAZY) {
            try {
                val client = VetroHostClient(endpoint, readDeviceConnection().token)
                try {
                    var misses = 0
                    while (isActive && manager.areNotificationsEnabled()) {
                        val progress = try { client.progress(run) }
                        catch (e: CancellationException) { throw e }
                        catch (_: Exception) {
                            if (++misses > 90) break
                            delay(10_000)
                            continue
                        } ?: break
                        misses = 0
                        val completed = progress.media.filter { media.add(it.id) }
                        val heavy = steps.addAll(progress.steps)
                        val label = when {
                            progress.status == "error" -> if (en) "Task failed" else "Задача завершилась с ошибкой"
                            progress.status == "cancelled" -> null
                            completed.any { it.kind == "video" } -> if (en) "Video ready" else "Видео готово"
                            completed.isNotEmpty() -> if (en) "Image ready" else "Изображение готово"
                            progress.terminal -> if (en) "Task complete" else "Задача выполнена"
                            heavy -> if (en) "Agent step complete" else "Агент завершил долгий шаг"
                            else -> null
                        }
                        if (label != null && isActive) {
                            manager.notify(run, 1, notification(RESULTS, label, progress))
                        }
                        if (progress.terminal) break
                        delay(5_000)
                    }
                } finally { client.close() }
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { /* The OS can revoke notifications during a run. */ }
            finally {
                watching.remove(run)
                jobs.remove(run)
                if (jobs.isEmpty()) stopSelf()
            }
        }
        jobs[run] = task
        task.start()
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) { stopSelf() }
    override fun onDestroy() {
        scope.cancel()
        watching.clear()
        super.onDestroy()
    }
}
