package ai.vetro.qr

import ai.vetro.validHostAddress
import java.net.URLDecoder
import java.security.SecureRandom
import java.util.Base64

data class ParsedPairingQr(
    val hostId: String,
    val fingerprint: String,
    val lanUrl: String,
    val oneTimeToken: String,
)

/**
 * Parses a Vetro Mind pairing QR URI:
 * `vetromind://pair?v=1&host=<id>&fp=<fp>&lan=<url>&token=<token>`
 * (also accepts legacy `vetroai://pair?...` and raw `http(s)://host:port` URLs).
 */
fun parsePairingInput(raw: String): ParsedPairingQr? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null

    if (trimmed.startsWith("vetromind://", ignoreCase = true) ||
        trimmed.startsWith("vetroai://", ignoreCase = true)
    ) {
        val qIdx = trimmed.indexOf('?')
        if (qIdx < 0) return null
        val params = trimmed.substring(qIdx + 1)
            .split('&')
            .mapNotNull { part ->
                val eq = part.indexOf('=')
                if (eq <= 0) null
                else part.substring(0, eq) to runCatching {
                    URLDecoder.decode(part.substring(eq + 1), "UTF-8")
                }.getOrDefault(part.substring(eq + 1))
            }
            .toMap()

        val lan = params["lan"]?.trim()?.trimEnd('/') ?: return null
        val token = params["token"]?.trim().orEmpty()
        if (!validHostAddress(lan)) return null
        return ParsedPairingQr(
            hostId = params["host"].orEmpty(),
            fingerprint = params["fp"].orEmpty(),
            lanUrl = lan,
            oneTimeToken = token,
        )
    }

    // Fallback: direct http(s):// host URL encoded as a plain QR
    val cleanUrl = trimmed.trimEnd('/')
    if (validHostAddress(cleanUrl)) {
        return ParsedPairingQr(
            hostId = "",
            fingerprint = "",
            lanUrl = cleanUrl,
            oneTimeToken = "",
        )
    }
    return null
}

fun generateClientPublicKeyB64(): String {
    val bytes = ByteArray(32)
    SecureRandom().nextBytes(bytes)
    return Base64.getEncoder().encodeToString(bytes)
}
