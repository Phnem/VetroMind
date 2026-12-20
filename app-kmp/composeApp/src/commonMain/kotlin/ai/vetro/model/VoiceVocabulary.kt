package ai.vetro.model

import kotlinx.serialization.json.*

// All parsing is local. Only selected dictionary entries are sent to the host on Save.
internal fun voiceEntries(text: String): List<String> {
    val keys = mutableSetOf<String>()
    val rows = text.lineSequence().map(String::trim).filter(String::isNotBlank).toList()
    require(rows.size <= 1000)
    return rows.map { line ->
        val fields = line.split("=>", "→").map(String::trim)
        require(fields.size in 1..2 && fields.all { term ->
            term.length in 1..80 && term.any(Char::isLetterOrDigit) &&
                term.none { it.isISOControl() || it in "<>=,→" }
        })
        require(keys.add(fields.first().lowercase()))
        fields.joinToString(" → ")
    }
}

internal fun importVoiceEntries(pasted: String, existing: List<String>): List<String> {
    val text = pasted.trim().removePrefix("\uFEFF").trim()
    require(text.length in 1..524288)
    fun items(list: String) = list.split(',', '\n').map { it.trim().removeSurrounding("\"").removeSurrounding("'") }
    fun JsonObject.field(key: String) = (this[key] as? JsonPrimitive)?.contentOrNull
    fun jsonEntries(value: JsonElement): List<String> {
        if (value is JsonObject) {
            val words = value["custom_words"] ?: value["customWords"] ?: value["words"]
                ?: value["hotwords"] ?: (value["whisper"] as? JsonObject)?.get("hotwords")
            return jsonEntries(requireNotNull(words))
        }
        return value.jsonArray.mapNotNull { row ->
            when (row) {
                is JsonPrimitive -> row.takeIf { it.isString }?.content
                is JsonObject -> {
                    if (row.field("IsEnabled") == "false" || row.field("IsRegex") == "true" ||
                        row.field("CaseSensitive") == "true") return@mapNotNull null
                    val source = row.field("Original") ?: row.field("word") ?: return@mapNotNull null
                    val replacement = row.field("Replacement")?.takeIf { it.isNotBlank() }
                    if (replacement != null) "$source → $replacement" else source
                }
                else -> null
            }
        }
    }

    val hotwords = Regex("""(?m)^([ \t]*)hotwords:[ \t]*([^\r\n]*)""").find(text)
    val rows = when {
        text.startsWith("[") || text.startsWith("{") -> jsonEntries(Json.parseToJsonElement(text))
        hotwords != null -> {
            // Whisper Local YAML. Read only a plain list, never deserialize the whole configuration.
            val inline = hotwords.groupValues[2].substringBefore('#').trim()
            if (inline.isNotEmpty()) {
                require(inline.startsWith("[") && inline.endsWith("]"))
                items(inline.drop(1).dropLast(1))
            } else {
                text.substring(hotwords.range.last + 1).lineSequence().map { it.substringBefore('#').trim() }
                    .filter(String::isNotEmpty).takeWhile { it.startsWith("- ") }
                    .map { it.removePrefix("- ").trim().removeSurrounding("\"").removeSurrounding("'") }.toList()
            }
        }
        else -> {
            require(':' !in text && '=' !in text.replace("=>", ""))
            items(text)
        }
    }
    val seen = existing.mapTo(mutableSetOf()) { it.substringBefore('→').trim().lowercase() }
    val additions = rows.map(String::trim).filter { it.isNotEmpty() && '\n' !in it && '\r' !in it }
        .filter { seen.add(it.substringBefore('→').substringBefore("=>").trim().lowercase()) }
    require(additions.isNotEmpty())
    return voiceEntries((existing + additions).joinToString("\n"))
}
