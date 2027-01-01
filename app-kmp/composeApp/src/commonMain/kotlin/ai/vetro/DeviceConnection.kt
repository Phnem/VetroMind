package ai.vetro

import ai.vetro.ui.design.VetroDesign
import kotlinx.serialization.Serializable

internal const val LOCAL_HOST = "http://127.0.0.1:11435"

/**
 * The address of a device that went into the app without a computer. Nothing can listen there: an app may not take a
 * port this low on a phone, and the request never leaves the device. So the app is simply without a link.
 */
internal const val NO_HOST = "http://127.0.0.1:1"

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
    /** Routes to the host as JSON for the native tunnel. Holds the bot token and key: app-private. */
    val tunnel: String = "",
    /** New messages may use files and commands on the host. */
    val agentMode: Boolean = false,
    /** The new look, switched in Settings. This device's own choice, like the theme and the language. */
    val newDesign: Boolean = false,
) {
    val design get() = if (newDesign) VetroDesign.Next else VetroDesign.Classic
    val local get() = role == "inference_host"
    val alone get() = role == "remote_client" && address == NO_HOST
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

/** Starts the native tunnel (LAN or Telegram, per connection) and returns its loopback port, or -1. */
internal expect fun startVetroTunnel(configJson: String): Int

/** A public key to send when pairing, or null without the native tunnel. */
internal expect fun newTunnelKey(): String?

/** JSON with the routes under the new key and the access token, or null if the host's answer does not open. */
internal expect fun finishTunnelPairing(config: String, hostPublic: String, sealedToken: String): String?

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
    if (origin == NO_HOST) return if (lang == "en") "No computer is connected. Connect one in Settings."
        else "Компьютер не подключён. Подключить его можно в настройках."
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
