package ai.vetro

import kotlinx.serialization.Serializable

internal const val LOCAL_HOST = "http://127.0.0.1:11435"

@Serializable
internal data class DeviceConnection(
    val role: String = "unset",
    val address: String = LOCAL_HOST,
    val autoStart: Boolean = false,
    /** Selected UI language: "" (ask on first launch), "en", or "ru". */
    val language: String = "",
    /** Local theme preference cached before host connects. */
    val darkTheme: Boolean = true,
    /** Whether the user completed the Theme selection onboarding step. */
    val themeChosen: Boolean = false,
) {
    val local get() = role == "inference_host"
    val endpoint get() = if (local) LOCAL_HOST else address
    val hasLanguage get() = language == "en" || language == "ru"

    fun validForDevice(desktop: Boolean): Boolean = when (role) {
        "inference_host" -> desktop
        "remote_client" -> validHostAddress(address)
        else -> role == "unset"
    }
}

// Only persist a server origin. Never store tokens, credentials or query strings.
internal fun validHostAddress(address: String): Boolean {
    val match = Regex("""https?://(?:[a-zA-Z0-9.-]+|\[[0-9a-fA-F:]+])(?::([0-9]{1,5}))?""")
        .matchEntire(address) ?: return false
    return match.groupValues[1].let { it.isEmpty() || it.toInt() in 1..65535 }
}

internal expect fun readDeviceConnection(): DeviceConnection
internal expect fun writeDeviceConnection(connection: DeviceConnection)

internal interface LocalHost {
    suspend fun start()
    val crashed: Boolean
}
