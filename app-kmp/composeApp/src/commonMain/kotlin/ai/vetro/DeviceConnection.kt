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
    return if (lang == "en") {
        if (usb) "No USB link. Start Vetro Mind on the computer and run connect_phone.ps1 with the phone plugged in."
        else "Cannot reach $origin. Start the host, enable LAN access, and check Wi-Fi and the PC firewall."
    } else {
        if (usb) "Нет связи по USB. Запустите Vetro Mind на ПК и выполните connect_phone.ps1 с подключённым телефоном."
        else "Нет ответа от $origin. Проверьте запуск хоста, доступ по LAN на ПК, общую сеть и брандмауэр."
    }
}
