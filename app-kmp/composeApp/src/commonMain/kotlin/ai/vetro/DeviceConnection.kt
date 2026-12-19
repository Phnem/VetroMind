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
    /** Access token from QR pairing (remote clients only). Kept in app-private storage. */
    val token: String = "",
    /** Routes from the pairing QR (LAN, iroh, Cloudflare) as JSON for the native tunnel. Holds the relay key: app-private. */
    val tunnel: String = "",
    /** New messages may use files and commands on the host. */
    val agentMode: Boolean = false,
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

// The address is only a server origin: no credentials or query strings. The pairing token lives in its own field.
internal fun validHostAddress(address: String): Boolean {
    val match = Regex("""https?://(?:[a-zA-Z0-9.-]+|\[[0-9a-fA-F:]+])(?::([0-9]{1,5}))?""")
        .matchEntire(address) ?: return false
    return match.groupValues[1].let { it.isEmpty() || it.toInt() in 1..65535 }
}

/** Address of a QR that carries no LAN route; the real traffic goes through the local tunnel proxy. */
internal const val TUNNEL_ONLY_ADDRESS = "http://vetro.tunnel:1"

/** Starts the native tunnel (LAN, iroh or Cloudflare, per connection) and returns its loopback port, or -1. */
internal expect fun startVetroTunnel(configJson: String): Int

internal fun DeviceConnection.liveEndpoint(): String {
    if (local || tunnel.isBlank()) return endpoint
    val port = startVetroTunnel(tunnel)
    return if (port > 0) "http://127.0.0.1:$port" else endpoint
}

internal expect fun readDeviceConnection(): DeviceConnection
internal expect fun writeDeviceConnection(connection: DeviceConnection)

internal interface LocalHost {
    suspend fun start()
    val crashed: Boolean
}

/** An explicit URL keeps its port semantics. Bare host names use Vetro's native port. */
internal fun hostOrigin(raw: String): String? {
    val text = raw.trim().trimEnd('/')
    if (text.equals("usb", ignoreCase = true)) return LOCAL_HOST
    if (text.isEmpty() || text.any { it.isWhitespace() }) return null
    val origin = if ("://" in text) text else {
        val hasPort = if (text.startsWith("[")) "]:" in text else ':' in text
        "http://" + text + if (hasPort) "" else ":11435"
    }
    return origin.takeIf(::validHostAddress)
}

internal fun hostFailureHint(origin: String, lang: String, cause: Throwable): String {
    if (cause is IllegalStateException && cause.message?.contains("Vetro") == true)
        return cause.message.orEmpty()
    val usb = origin == LOCAL_HOST && !isInferenceHostSupported()
    if (cause is IllegalStateException && cause.message?.contains("QR") == true)
        return if (lang == "en") "This device is not paired with the host. Scan the QR code shown on the PC."
        else "Это устройство не сопряжено с хостом. Отсканируйте QR-код на ПК."
    return if (lang == "en") {
        if (usb) "No USB link. Start Vetro Mind on the computer and run connect_phone.ps1 with the phone plugged in."
        else "Cannot reach $origin. Start the host, enable LAN access, and check Wi-Fi and the PC firewall."
    } else {
        if (usb) "Нет связи по USB. Запустите Vetro Mind на ПК и выполните connect_phone.ps1 с подключённым телефоном."
        else "Нет ответа от $origin. Проверьте запуск хоста, доступ по LAN на ПК, общую сеть и брандмауэр."
    }
}
