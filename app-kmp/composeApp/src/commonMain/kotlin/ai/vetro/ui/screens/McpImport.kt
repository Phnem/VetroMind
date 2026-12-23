package ai.vetro.ui.screens

import ai.vetro.model.McpServerRecord
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import java.net.URI

/** A server address the host can open: http or https, with no password written into it. */
internal fun mcpUrl(value: String): URI? = runCatching { URI(value.trim()) }.getOrNull()
    ?.takeIf { it.scheme in listOf("http", "https") && it.host != null && it.userInfo == null && it.fragment == null }

/** A name for a server added by its address alone: the host's own name, without `www`, `api` or `mcp`. */
internal fun mcpNameFor(url: URI): String {
    val host = url.host
    if (host.all { it.isDigit() || it == '.' } || ':' in host) return host
    val parts = host.split('.').filterNot { it in setOf("www", "mcp", "api") }
    return if (parts.size > 1) parts[parts.size - 2] else parts.firstOrNull() ?: host
}

/** Whether what was typed into the single field is a configuration block rather than an address. */
internal fun looksLikeMcpJson(text: String) = text.trimStart().let { it.startsWith("{") || it.startsWith("\"") }

/** `KEY=value` lines; null when a line has no name. */
internal fun envLines(text: String): Map<String, String>? = text.lines().filter { it.isNotBlank() }.associate { line ->
    val at = line.indexOf('=')
    if (at <= 0) return null
    line.substring(0, at).trim() to line.substring(at + 1).trim()
}

private val JsonElement?.text: String? get() = (this as? JsonPrimitive)?.contentOrNull

/**
 * The servers of a block copied from a server's documentation: `mcpServers` as Claude Desktop and Cursor write it,
 * `servers` as VS Code does, that map on its own, or one server. Throws [IllegalArgumentException] with a message
 * for the user.
 */
internal fun parseMcpConfig(text: String, en: Boolean): List<McpServerRecord> {
    fun fail(english: String, russian: String): Nothing = throw IllegalArgumentException(if (en) english else russian)
    var body = text.trim().trimEnd(',')
    // Documentation often shows the inner part alone: "mcpServers": { ... }
    if (body.startsWith("\"")) body = "{$body}"
    val root = runCatching { Json.parseToJsonElement(body) }.getOrNull() as? JsonObject
        ?: fail("Not a JSON object: check the braces and commas.", "Это не JSON-объект: проверьте скобки и запятые.")
    val wrapped = (root["mcpServers"] ?: root["servers"] ?: (root["mcp"] as? JsonObject)?.get("servers")) as? JsonObject
    val servers: Map<String, JsonElement> = when {
        wrapped != null -> wrapped
        "command" in root || "url" in root -> mapOf(root["name"].text.orEmpty() to root)
        else -> root
    }
    if (servers.isEmpty()) fail("No servers in this block.", "В этом блоке нет серверов.")
    return servers.map { (name, value) ->
        val entry = value as? JsonObject
            ?: fail("\"$name\" is not a server.", "«$name» — это не описание сервера.")
        fun strings(key: String): Map<String, String> = (entry[key] as? JsonObject)?.mapValues { (_, v) ->
            v.text ?: fail("\"$key\" of \"$name\" must hold strings.", "В «$key» сервера «$name» должны быть строки.")
        }.orEmpty()
        val enabled = (entry["disabled"] as? JsonPrimitive)?.booleanOrNull != true
        val url = (entry["url"] ?: entry["serverUrl"] ?: entry["httpUrl"]).text
        if (url != null) {
            val uri = mcpUrl(url) ?: fail("\"$name\": the URL is not valid.", "«$name»: неверный URL.")
            McpServerRecord(name = name.ifBlank { mcpNameFor(uri) }, transport = "http", url = url.trim(),
                headers = strings("headers"), enabled = enabled)
        } else {
            val command = entry["command"].text?.trim().orEmpty()
            if (command.isEmpty()) fail("\"$name\" has neither command nor url.", "У сервера «$name» нет ни command, ни url.")
            val args = (entry["args"] as? JsonArray)?.map {
                it.text ?: fail("\"args\" of \"$name\" must hold strings.", "В «args» сервера «$name» должны быть строки.")
            }.orEmpty()
            McpServerRecord(name = name.ifBlank { command.substringAfterLast('/').substringAfterLast('\\') },
                command = command, args = args, env = strings("env"), enabled = enabled)
        }
    }
}
