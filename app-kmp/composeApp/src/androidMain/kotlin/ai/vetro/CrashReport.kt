package ai.vetro

import android.app.Activity
import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.os.Build
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.io.File

/**
 * Keeps what brought the app down, so that the next start can show it instead of failing again in silence.
 * The screen is made of plain views: whatever broke may be the interface toolkit itself.
 */
internal object CrashReport {
    private const val LIMIT = 16_000

    private class Recorder(val context: Context, val next: Thread.UncaughtExceptionHandler?) : Thread.UncaughtExceptionHandler {
        override fun uncaughtException(thread: Thread, error: Throwable) {
            runCatching { file(context).writeText(Log.getStackTraceString(error).take(LIMIT)) }
            next?.uncaughtException(thread, error)
        }
    }

    private fun file(context: Context) = File(context.filesDir, "last_crash.txt")

    fun install(context: Context) {
        val current = Thread.getDefaultUncaughtExceptionHandler()
        if (current !is Recorder) Thread.setDefaultUncaughtExceptionHandler(Recorder(context.applicationContext, current))
    }

    /** What to show about the last fall, or null when the app may start as usual. Each fall is told once. */
    fun pending(context: Context): String? {
        val trace = runCatching { file(context).takeIf { it.isFile }?.readText() }.getOrNull()
        runCatching { file(context).delete() }
        val native = runCatching { nativeExit(context) }.getOrNull()
        val body = trace ?: native ?: return null
        val version = runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull()
        return "Vetro Mind $version · ${Build.MANUFACTURER} ${Build.MODEL} · Android ${Build.VERSION.RELEASE}\n\n$body"
    }

    /** A crash below Java never reaches the handler; the system remembers it. */
    private fun nativeExit(context: Context): String? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        val last = context.getSystemService(ActivityManager::class.java)
            .getHistoricalProcessExitReasons(context.packageName, 0, 1).firstOrNull() ?: return null
        if (last.reason != ApplicationExitInfo.REASON_CRASH_NATIVE) return null
        val seen = context.getSharedPreferences("crash", Context.MODE_PRIVATE)
        if (seen.getLong("native", 0) == last.timestamp) return null
        seen.edit().putLong("native", last.timestamp).apply()
        // The system's record is binary; its readable words name the signal, the message and the frames.
        val words = last.traceInputStream?.use { it.readBytes() }?.toString(Charsets.ISO_8859_1).orEmpty()
            .split(Regex("[^\\x20-\\x7E]+")).filter { it.length > 3 }.joinToString("\n")
        return "Native crash: ${last.description.orEmpty()} (status ${last.status})\n$words".take(LIMIT)
    }

    fun show(activity: Activity, report: String, resume: () -> Unit) {
        val pad = (16 * activity.resources.displayMetrics.density).toInt()
        val column = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Color.BLACK)
            setPadding(pad, pad * 3, pad, pad * 3)
        }
        fun line(text: String, size: Float) = TextView(activity).apply {
            this.text = text
            textSize = size
            setTextColor(Color.WHITE)
        }
        column.addView(line("В прошлый раз приложение упало", 20f))
        column.addView(Button(activity).apply {
            text = "Скопировать ошибку"
            setOnClickListener {
                activity.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Vetro Mind", report))
                text = "Скопировано"
            }
        })
        column.addView(Button(activity).apply {
            text = "Открыть приложение"
            setOnClickListener { resume() }
        })
        column.addView(ScrollView(activity).apply {
            addView(line(report, 11f).apply { typeface = Typeface.MONOSPACE; setTextIsSelectable(true) })
        })
        activity.setContentView(column)
    }
}
