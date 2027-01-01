package ai.vetro

import kotlinx.serialization.json.Json

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import java.lang.ref.WeakReference

internal object AndroidPlatformHolder {
    var appContext: WeakReference<Context>? = null
    var currentActivity: WeakReference<Activity>? = null
}

actual fun currentPlatform(): PlatformKind = PlatformKind.Android

actual fun pickLocalModelFile(): String? = null

actual fun saveTextFile(suggestedName: String, content: String): Boolean =
    runCatching { writeDownload(suggestedName, "text/plain") { it.write(content.toByteArray()) } }.isSuccess

actual fun copyToClipboard(text: String) {
    val ctx = AndroidPlatformHolder.appContext?.get() ?: return
    val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText("Vetro Mind", text))
}

private fun connectionPreferences() = checkNotNull(AndroidPlatformHolder.appContext?.get())
    .getSharedPreferences("connection", Context.MODE_PRIVATE)

internal actual fun readDeviceConnection() = runCatching {
    Json.decodeFromString<DeviceConnection>(connectionPreferences().getString("profile", null) ?: "{}")
}.getOrDefault(DeviceConnection())

internal actual fun writeDeviceConnection(connection: DeviceConnection) {
    connectionPreferences().edit().putString("profile", Json.encodeToString(connection)).apply()
}

internal actual fun startVetroTunnel(configJson: String): Int {
    val context = AndroidPlatformHolder.appContext?.get()?.applicationContext ?: return -1
    return if (ai.vetro.net.VetroTunnelNative.available) {
        runCatching { ai.vetro.net.VetroTunnelNative.start(configJson) }.getOrDefault(-1)
    } else -1
}

internal actual fun speechFolder(): java.io.File? =
    if (ai.vetro.net.VetroTunnelNative.available) {
        AndroidPlatformHolder.appContext?.get()?.filesDir?.resolve("speech")
    } else null
internal actual fun speechStart(dir: String, lang: String) = ai.vetro.net.VetroAsrNative.start(dir, lang)
internal actual fun speechPush(pcm: ByteArray): String = ai.vetro.net.VetroAsrNative.push(pcm)
internal actual fun speechFinish(): String? = ai.vetro.net.VetroAsrNative.finish()

internal actual fun newTunnelKey(): String? =
    if (ai.vetro.net.VetroTunnelNative.available) {
        runCatching { ai.vetro.net.VetroTunnelNative.newKey() }.getOrNull()
    } else null

internal actual fun finishTunnelPairing(config: String, hostPublic: String, sealedToken: String): String? =
    runCatching { ai.vetro.net.VetroTunnelNative.finishPairing(config, hostPublic, sealedToken) }
        .getOrNull()?.takeIf { it.isNotBlank() }

internal actual fun pickProjectFolder(): String? = null
