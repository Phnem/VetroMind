package ai.vetro.qr

import ai.vetro.TUNNEL_ONLY_ADDRESS
import ai.vetro.validHostAddress
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.net.URLDecoder
import java.security.SecureRandom
import java.util.Base64

data class ParsedPairingQr(
    val hostId: String,
    val fingerprint: String,
    val lanUrl: String,
    val oneTimeToken: String,
    val hostName: String = "",
    /** v2 QR: the `tunnel` object (lan, iroh, cf) as JSON, ready for the native tunnel. Empty for the old format. */
    val tunnelJson: String = "",
)

/** `vetromind://pair?v=2&d=<base64url JSON>`: one code for every route to the host. */
private fun parsePairingV2(encoded: String): ParsedPairingQr? = runCatching {
    val body = Json.parseToJsonElement(String(java.util.Base64.getUrlDecoder().decode(encoded))).jsonObject
    if (body["v"]?.jsonPrimitive?.contentOrNull != "2") return null
    val token = body["token"]?.jsonPrimitive?.contentOrNull.orEmpty()
    val tunnel = body["tunnel"] as? JsonObject ?: return null
    val lan = (tunnel["lan"] as? JsonArray)?.firstOrNull()?.jsonPrimitive?.contentOrNull
        ?.let { "http://$it" }?.takeIf(::validHostAddress)
    val hasIroh = tunnel["iroh"] is JsonObject
    val hasCloud = tunnel["cf"] is JsonObject
    if (token.isBlank() || (lan == null && !hasIroh && !hasCloud)) return null
    ParsedPairingQr(
        hostId = body["host_id"]?.jsonPrimitive?.contentOrNull.orEmpty(),
        fingerprint = body["fp"]?.jsonPrimitive?.contentOrNull.orEmpty(),
        lanUrl = lan ?: TUNNEL_ONLY_ADDRESS,
        oneTimeToken = token,
        hostName = body["host_name"]?.jsonPrimitive?.contentOrNull.orEmpty(),
        tunnelJson = tunnel.toString(),
    )
}.getOrNull()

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

        params["d"]?.let { return parsePairingV2(it) }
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
