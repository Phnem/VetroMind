package ai.vetro

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.produce
import kotlinx.coroutines.coroutineScope

internal expect suspend fun playSpeech(wav: ByteArray)

/** The device cannot be heard right now: media volume is at zero or there is no audio output. */
internal expect fun soundMuted(): Boolean

private val codeFence = Regex("(?s)```.*?(?:```|$)")
private val linkMarkup = Regex("""!?\[([^]]*)]\([^)]+\)""")
private val bareAddress = Regex("""https?://\S+""")
private val leadMarker = Regex("""^\s*(?:#{1,6}|>|[-*+•])\s+""")
private val emphasis = Regex("""\*{2}|__|~~|`""")
private val spaces = Regex("""\s+""")
private val sentenceEnd = Regex("""(?<=[.!?…])\s+(?=[\p{Lu}\d"«(])""")

/**
 * The reply as it is read aloud: no code, tables, addresses or markup. The first fragment is short
 * so that sound starts quickly; the rest are about a paragraph. Fragments never split a word when
 * a space is near and never split a surrogate pair.
 */
internal fun speechParts(source: String, first: Int = 170, limit: Int = 360): List<String> {
    val units = codeFence.replace(source, "\n")
        .replace(linkMarkup, "$1")
        .replace(bareAddress, "")
        .lines()
        .mapNotNull { raw ->
            val line = raw.trim()
            if (line.startsWith("|")) return@mapNotNull null
            val structural = leadMarker.containsMatchIn(line)
            val text = emphasis.replace(leadMarker.replace(line, ""), "").replace(spaces, " ").trim()
            when {
                text.isEmpty() -> null
                structural && text.last().isLetterOrDigit() -> "$text."
                else -> text
            }
        }
        .flatMap { sentenceEnd.split(it) }
        .flatMap { splitLong(it, limit) }
    val parts = mutableListOf<String>()
    val current = StringBuilder()
    for (unit in units) {
        val max = if (parts.isEmpty()) first else limit
        if (current.isNotEmpty() && current.length + 1 + unit.length > max) {
            parts += current.toString()
            current.clear()
        }
        if (current.isNotEmpty()) current.append(' ')
        current.append(unit)
    }
    if (current.isNotEmpty()) parts += current.toString()
    return parts
}

private fun splitLong(text: String, limit: Int): List<String> {
    var rest = text
    val out = mutableListOf<String>()
    while (rest.length > limit) {
        val cut = rest.lastIndexOf(' ', limit).takeIf { it > limit / 2 }
            ?: if (rest[limit - 1].isHighSurrogate()) limit - 1 else limit
        out += rest.take(cut)
        rest = rest.drop(cut).trimStart()
    }
    if (rest.isNotEmpty()) out += rest
    return out
}

/** The voice that can read this text: Cyrillic prose gets the Russian voice, Latin prose the English one. */
internal fun speechLang(text: String, fallback: String): String {
    var cyrillic = 0
    var latin = 0
    for (c in text) when (c) {
        in 'а'..'я', in 'А'..'Я', 'ё', 'Ё' -> cyrillic++
        in 'a'..'z', in 'A'..'Z' -> latin++
    }
    return when {
        cyrillic + latin < 6 -> fallback
        cyrillic > latin -> "ru"
        latin > cyrillic -> "en"
        else -> fallback
    }
}

/**
 * Reads the fragments one after another and prepares the next one while the current one plays,
 * so there is no silence between sentences. Cancelling stops both at once.
 */
@OptIn(ExperimentalCoroutinesApi::class)
internal suspend fun narrate(
    parts: List<String>,
    synthesize: suspend (String) -> ByteArray,
    play: suspend (ByteArray) -> Unit,
) = coroutineScope {
    val audio = produce(capacity = Channel.RENDEZVOUS) { for (part in parts) send(synthesize(part)) }
    for (wav in audio) play(wav)
}

internal class SpeechPause {
    private var heard = 0
    private var last = 0L
    fun ended(level: Float, nowMs: Long): Boolean {
        if (level > .28f) { heard++; last = nowMs }
        return heard >= 4 && nowMs - last >= 1450
    }
}
