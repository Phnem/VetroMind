package ai.vetro

import ai.vetro.trust.SecretSanitizer
import android.app.Activity
import android.app.ActivityManager
import android.app.Application
import android.app.ApplicationExitInfo
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.os.Build
import android.os.PersistableBundle
import android.util.Log
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.io.File

/** Watches from the start of the process, so that a fall in a service or a job is kept too. */
class VetroApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        CrashReport.install(this)
    }
}

/**
 * Keeps what brought the app down, so that the next start can show it instead of failing again in silence.
 * The screen is made of plain views: whatever broke may be the interface toolkit itself.
 */
internal object CrashReport {
    private const val LIMIT = 16_000
    private const val EXCERPT = "JSON input:"
    private val FRAME = Regex("""\s+(at [\w.$<>\-]+\([^()]*\)|\.\.\. \d+ more)""")
    private val HEADER = Regex("""\s*(Caused by|Suppressed): .*""")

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
        val body = trace?.let(::clean) ?: native ?: return null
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
        // Android 12 and later keep a record of the crash itself.
        val record = last.traceInputStream?.use { it.readBytes() }
        val told = record?.let { runCatching { tombstone(it) }.getOrNull() }.orEmpty()
        return "Native crash: ${last.description.orEmpty()} (status ${last.status})\n$told".take(LIMIT)
    }

    /**
     * The signal, the abort message and the frames of the thread that crashed. The record also holds memory dumps
     * and log lines: those stay out, since the report is meant to be sent to someone.
     */
    private fun tombstone(data: ByteArray): String {
        val root = fields(data)
        val signal = root.nested(10).firstOrNull().orEmpty()
        val thread = root.nested(16).firstOrNull { it.number(1) == root.number(6) }?.nested(2)?.firstOrNull()
        return buildString {
            appendLine("${signal.text(2)} ${signal.text(4)}")
            if (root.text(14).isNotEmpty()) appendLine("Abort: ${clean(root.text(14))}")
            for (frame in thread?.nested(4).orEmpty()) {
                appendLine("  at ${frame.text(6).substringAfterLast('/')} ${frame.text(4)}+${frame.number(5)}")
            }
        }
    }

    /** One field of a protobuf message: a number, or the bytes of a text or of a nested message. */
    private class Field(val id: Int, val value: Long, val bytes: ByteArray?)

    private fun fields(data: ByteArray): List<Field> {
        var at = 0
        fun varint(): Long {
            var value = 0L
            var shift = 0
            while (true) {
                val byte = data[at++].toInt()
                value = value or ((byte and 0x7f).toLong() shl shift)
                if (byte >= 0) return value
                shift += 7
            }
        }
        val found = ArrayList<Field>()
        while (at < data.size) {
            val tag = varint()
            val id = (tag shr 3).toInt()
            when ((tag and 7).toInt()) {
                0 -> found += Field(id, varint(), null)
                1 -> at += 8
                2 -> {
                    val length = varint().toInt()
                    found += Field(id, 0, data.copyOfRange(at, at + length))
                    at += length
                }
                5 -> at += 4
                else -> break
            }
        }
        return found
    }

    private fun List<Field>.text(id: Int) = firstOrNull { it.id == id }?.bytes?.decodeToString().orEmpty()
    private fun List<Field>.number(id: Int) = firstOrNull { it.id == id }?.value ?: 0L
    private fun List<Field>.nested(id: Int) = filter { it.id == id }.mapNotNull { it.bytes?.let(::fields) }

    /**
     * Frames name code only. Everything else may quote what the app was handling: it is redacted block by block, so
     * that a secret spread over lines is seen whole, and the excerpt a parse error carries is left out to the end.
     */
    private fun clean(text: String): String {
        val out = StringBuilder()
        val message = StringBuilder()
        var excerpt = false
        fun flush() {
            if (message.isNotEmpty()) out.appendLine(SecretSanitizer.redact(message.toString().trimEnd()).first.value)
            message.clear()
        }
        for (line in text.lineSequence()) {
            if (FRAME.matches(line)) {
                excerpt = false
                flush()
                out.appendLine(line)
                continue
            }
            if (HEADER.matches(line)) excerpt = false
            if (excerpt) continue
            message.appendLine(line.substringBefore(EXCERPT))
            excerpt = EXCERPT in line
        }
        flush()
        return out.toString().trimEnd()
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
                val clip = ClipData.newPlainText("Vetro Mind", report)
                // Keeps the text out of the clipboard preview and the keyboard's history.
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
                }
                activity.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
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
