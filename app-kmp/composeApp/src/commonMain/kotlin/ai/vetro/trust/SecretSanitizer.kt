package ai.vetro.trust

import kotlin.math.ln

/**
 * Clearable character buffer for editor-held secrets.
 *
 * JVM/ART limitation: immutable `String` instances created by platform UI text controls cannot
 * be deterministically zeroized until GC collects them. Keeping secret payloads inside this
 * mutable `CharArray` wrapper minimizes temporary `String` copies and zeroes the active buffer
 * on success, cancel, timeout, project switch, or editor disposal.
 */
class ClearableSecretBuffer(initial: CharArray) {
    private var chars: CharArray = initial.copyOf()
    var cleared: Boolean = false
        private set

    val length: Int get() = if (cleared) 0 else chars.size

    fun copyChars(): CharArray {
        check(!cleared) { "Secret buffer already cleared" }
        return chars.copyOf()
    }

    fun clear() {
        if (!cleared) {
            chars.fill('\u0000')
            chars = CharArray(0)
            cleared = true
        }
    }
}

data class RevisionExclusion(
    val revision: Long,
    val start: Int,
    val end: Int,
)

data class SecretSpan(
    val start: Int,
    val end: Int,
    val varName: String,
    val kind: String,
    val confidence: String,
    val mosaicLength: Int,
)

/**
 * Type-level proof that text passed through the secret sanitizer before reaching
 * models, KV cache, prewarm, drafts, search index, history, TTS, or logs.
 */
@JvmInline
value class SanitizedText internal constructor(val value: String)

object SecretSanitizer {
    private val secretKeywords = listOf(
        "api", "token", "key", "secret", "pass", "auth", "bearer", "credential", "private"
    )

    fun shannonEntropy(text: String): Double {
        if (text.isEmpty()) return 0.0
        val counts = IntArray(256)
        val bytes = text.encodeToByteArray()
        for (b in bytes) counts[b.toInt() and 0xFF]++
        val len = bytes.size.toDouble()
        var h = 0.0
        for (c in counts) {
            if (c > 0) {
                val p = c.toDouble() / len
                h -= p * (ln(p) / ln(2.0))
            }
        }
        return h
    }

    private fun isUuid(s: String): Boolean {
        if (s.length != 36) return false
        for (i in s.indices) {
            val c = s[i]
            val dash = i == 8 || i == 13 || i == 18 || i == 23
            if (dash) {
                if (c != '-') return false
            } else if (!(c in '0'..'9' || c in 'a'..'f' || c in 'A'..'F')) {
                return false
            }
        }
        return true
    }

    private fun isPureHex(s: String): Boolean =
        s.isNotEmpty() && s.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }

    private fun isTokenChar(c: Char): Boolean =
        c.code < 128 && (c.isLetterOrDigit() || c == '_' || c == '-' || c == '.' || c == '+' || c == '/' || c == '=')

    private fun hasSecretKeyword(window: String): Boolean {
        val low = window.lowercase()
        return secretKeywords.any { it in low }
    }

    private fun inferVar(context: String, fallback: String): String {
        val low = context.lowercase()
        return when {
            "cloudflare" in low -> "CLOUDFLARE_API_TOKEN"
            "openai" in low -> "OPENAI_API_KEY"
            "anthropic" in low || "claude" in low -> "ANTHROPIC_API_KEY"
            "github" in low -> "GITHUB_TOKEN"
            "openrouter" in low -> "OPENROUTER_API_KEY"
            "stripe" in low -> "STRIPE_API_KEY"
            else -> fallback
        }
    }

    /** Where the first known key starts on a boundary inside [tok] (`…/sk-…`, `host.ghp_…`), and its kind. */
    private fun findPrefixed(tok: String): Pair<Int, Pair<String, String>>? {
        for (from in tok.indices) {
            if (from > 0 && tok[from - 1] !in "/.+=") continue
            var to = from
            while (to < tok.length && (tok[to].isLetterOrDigit() || tok[to] == '_' || tok[to] == '-')) to++
            val hit = matchPrefix(tok.substring(from, to)) ?: matchPrefix(tok.substring(from)) ?: continue
            return from to hit
        }
        return null
    }

    private fun matchPrefix(tok: String): Pair<String, String>? = when {
        tok.startsWith("sk-ant-") && tok.length >= 20 -> "anthropic_key" to "ANTHROPIC_API_KEY"
        tok.startsWith("sk-or-") && tok.length >= 20 -> "openrouter_key" to "OPENROUTER_API_KEY"
        (tok.startsWith("sk-proj-") || tok.startsWith("sk-svcacct-") || tok.startsWith("sk-")) &&
            tok.length >= 20 && tok.substring(3).all { it.isLetterOrDigit() || it == '_' || it == '-' } ->
            "openai_key" to "OPENAI_API_KEY"
        (tok.startsWith("ghp_") || tok.startsWith("gho_") || tok.startsWith("ghu_") ||
            tok.startsWith("ghs_") || tok.startsWith("github_pat_")) && tok.length >= 20 ->
            "github_token" to "GITHUB_TOKEN"
        tok.startsWith("AKIA") && tok.length == 20 && tok.substring(4).all { it in 'A'..'Z' || it in '0'..'9' } ->
            "aws_access_key" to "AWS_ACCESS_KEY_ID"
        tok.startsWith("AIza") && tok.length >= 30 -> "google_api_key" to "GOOGLE_API_KEY"
        (tok.startsWith("xoxb-") || tok.startsWith("xoxp-") || tok.startsWith("xoxa-") ||
            tok.startsWith("xoxr-") || tok.startsWith("xoxs-")) && tok.length >= 20 ->
            "slack_token" to "SLACK_BOT_TOKEN"
        else -> null
    }

    private fun isJwt(tok: String): Boolean {
        val parts = tok.split('.')
        if (parts.size != 3) return false
        return parts[0].startsWith("eyJ") && parts[0].length >= 10 &&
            parts[1].startsWith("eyJ") && parts[1].length >= 10 &&
            parts[2].length >= 10 &&
            parts.all { seg -> seg.all { it.isLetterOrDigit() || it == '_' || it == '-' } }
    }

    private fun sanitizeVarName(raw: String, fallback: String): String {
        val cleaned = raw.filter { it.code < 128 && (it.isLetterOrDigit() || it == '_') }.uppercase().take(48)
        return if (cleaned.isEmpty() || cleaned[0].isDigit()) fallback else cleaned
    }

    fun scan(input: String, revision: Long = 0, exclusions: List<RevisionExclusion> = emptyList()): List<SecretSpan> {
        if (input.isEmpty()) return emptyList()
        val found = mutableListOf<SecretSpan>()

        // 1. PEM private keys (full or partial paste)
        var pemFrom = 0
        while (true) {
            val start = input.indexOf("-----BEGIN ", pemFrom)
            if (start < 0) break
            val lineEnd = input.indexOf('\n', start).takeIf { it >= 0 } ?: input.length
            val header = input.substring(start, lineEnd)
            if ("PRIVATE KEY-----" in header) {
                val close = input.indexOf("-----END ", start)
                val end = if (close >= 0) {
                    val tail = input.indexOf("PRIVATE KEY-----", close)
                    if (tail >= 0) tail + "PRIVATE KEY-----".length else input.length
                } else input.length
                found += SecretSpan(start, end, "PRIVATE_KEY_PEM", "pem_private_key", "high", end - start)
                pemFrom = end
            } else {
                pemFrom = start + 11
            }
        }

        // 2. URL credentials: scheme://user:password@host
        var urlFrom = 0
        while (true) {
            val scheme = input.indexOf("://", urlFrom)
            if (scheme < 0) break
            val after = scheme + 3
            var limit = after
            while (limit < input.length && !input[limit].isWhitespace() && input[limit] !in "\"'<>)" ) limit++
            val authority = input.substring(after, limit).substringBefore('/')
            val at = authority.lastIndexOf('@')
            if (at > 0) {
                val userinfo = authority.substring(0, at)
                val colon = userinfo.indexOf(':')
                if (colon >= 0) {
                    val pass = userinfo.substring(colon + 1)
                    if (pass.isNotEmpty() && !(pass.startsWith("{{SECRET:") && pass.endsWith("}}"))) {
                        val s = after + colon + 1
                        val e = after + at
                        found += SecretSpan(s, e, "URL_PASSWORD", "url_password", "high", e - s)
                    }
                }
            }
            urlFrom = after
        }

        // 3. KEY=value / "KEY": "value" lines
        var lineStart = 0
        while (lineStart < input.length) {
            val nl = input.indexOf('\n', lineStart).takeIf { it >= 0 } ?: input.length
            val line = input.substring(lineStart, nl).trimEnd('\r')
            val sep = line.indexOfFirst { it == '=' || it == ':' }
            if (sep > 0) {
                val lhs = line.substring(0, sep).trim().removePrefix("export ").trim().trim('"', '\'', '`')
                if (lhs.isNotEmpty() && lhs.length <= 64 && hasSecretKeyword(lhs) &&
                    lhs.all { it.code < 128 && (it.isLetterOrDigit() || it == '_' || it == '-') }
                ) {
                    var vs = sep + 1
                    while (vs < line.length && line[vs].isWhitespace()) vs++
                    if (vs < line.length) {
                        val q = line[vs].takeIf { it == '"' || it == '\'' || it == '`' }
                        if (q != null) vs++
                        val ve = if (q != null) {
                            line.indexOf(q, vs).takeIf { it >= 0 } ?: line.length
                        } else {
                            var k = vs
                            while (k < line.length && !line[k].isWhitespace() && line[k] !in ",;)}#") k++
                            k
                        }
                        if (ve > vs) {
                            val v = line.substring(vs, ve)
                            if (v.length >= 8 && !(v.startsWith("{{SECRET:") && v.endsWith("}}")) &&
                                !isUuid(v) && !v.equals("true", true) && !v.equals("false", true) &&
                                !v.startsWith("http://") && !v.startsWith("https://")
                            ) {
                                val prefixed = matchPrefix(v) != null
                                if (prefixed || (v.length >= 12 && shannonEntropy(v) >= 3.0)) {
                                    found += SecretSpan(
                                        lineStart + vs,
                                        lineStart + ve,
                                        sanitizeVarName(lhs, "SECRET_VALUE"),
                                        "kv_assignment",
                                        if (prefixed) "high" else "medium",
                                        ve - vs,
                                    )
                                }
                            }
                        }
                    }
                }
            }
            lineStart = nl + 1
        }

        // 4. Token signatures + Shannon entropy
        var i = 0
        while (i < input.length) {
            if (!isTokenChar(input[i])) { i++; continue }
            val start = i
            while (i < input.length && isTokenChar(input[i])) i++
            val end = i
            val tok = input.substring(start, end)
            if (tok.length < 16) continue
            if (start >= 9 && input.substring(start - 9, start) == "{{SECRET:") continue
            val ctxBefore = input.substring((start - 64).coerceAtLeast(0), start)
            val prefixed = findPrefixed(tok)
            if (prefixed != null) {
                val (from, matched) = prefixed
                // Everything after a key goes with it, and so does a long run before it next to a secret keyword.
                val to = tok.trimEnd('.', '/', '+', '=').length
                val begin = if (from >= 20 && hasSecretKeyword(ctxBefore)) 0 else from
                found += SecretSpan(start + begin, start + to, inferVar(ctxBefore, matched.second), matched.first, "high", to - begin)
                continue
            }
            val trimmed = tok.trimEnd('.', '/', '+', '=')
            if (isJwt(trimmed)) {
                found += SecretSpan(start, start + trimmed.length, "JWT_TOKEN", "jwt", "high", trimmed.length)
                continue
            }
            if (tok.length >= 20 && !isUuid(tok) && hasSecretKeyword(ctxBefore)) {
                val threshold = if (tok.length >= 32) 3.8 else 3.6
                val pureHexOk = !isPureHex(tok) || (tok.length != 40 && tok.length != 64)
                if (shannonEntropy(tok) >= threshold && pureHexOk) {
                    found += SecretSpan(start, end, inferVar(ctxBefore, "API_SECRET"), "high_entropy", "medium", end - start)
                }
            }
        }

        val filtered = found
            .filterNot { f -> exclusions.any { it.revision == revision && it.start == f.start && it.end == f.end } }
            .sortedWith(compareBy<SecretSpan> { it.start }.thenByDescending { it.end })

        val merged = mutableListOf<SecretSpan>()
        for (f in filtered) {
            val prev = merged.lastOrNull()
            if (prev == null || f.start >= prev.end) {
                merged += f
            }
        }
        return merged
    }

    fun redact(
        input: String,
        revision: Long = 0,
        exclusions: List<RevisionExclusion> = emptyList(),
    ): Pair<SanitizedText, List<SecretSpan>> {
        val spans = scan(input, revision, exclusions)
        if (spans.isEmpty()) return SanitizedText(input) to emptyList()
        val sb = StringBuilder(input.length)
        var cursor = 0
        for (s in spans) {
            sb.append(input, cursor, s.start)
            sb.append("{{SECRET:").append(s.varName).append("}}")
            cursor = s.end
        }
        sb.append(input, cursor, input.length)
        return SanitizedText(sb.toString()) to spans
    }
}

/**
 * Editor-side secret state holding clearable buffers, per-revision one-time exclusions,
 * `FLAG_SECURE` requirement, and prewarm halting while unresolved secrets exist.
 */
class SecretEditorState {
    var revision: Long = 0L
        private set
    private val buffers = mutableListOf<Pair<SecretSpan, ClearableSecretBuffer>>()
    private val exclusions = mutableListOf<RevisionExclusion>()
    private var rawDraft: String = ""

    val spans: List<SecretSpan> get() = buffers.map { it.first }
    val hasUnresolvedSecrets: Boolean get() = buffers.isNotEmpty()
    val flagSecureRequired: Boolean get() = buffers.isNotEmpty()
    val prewarmAllowed: Boolean get() = buffers.isEmpty()

    fun onTextChanged(nextText: String) {
        revision += 1
        clearBuffers()
        // Drop exclusions from previous revisions immediately on edit.
        exclusions.removeAll { it.revision != revision }
        rawDraft = nextText
        val detected = SecretSanitizer.scan(nextText, revision, exclusions)
        for (span in detected) {
            val buf = ClearableSecretBuffer(nextText.substring(span.start, span.end).toCharArray())
            buffers += span to buf
        }
    }

    fun renameSecret(index: Int, newVarName: String) {
        val (span, buf) = buffers.getOrNull(index) ?: return
        val clean = newVarName.trim().uppercase().filter { it.isLetterOrDigit() || it == '_' }
        if (clean.isNotEmpty() && !clean[0].isDigit()) {
            buffers[index] = span.copy(varName = clean) to buf
        }
    }

    /**
     * Marks a single detected span as "Not a key" for the current revision only.
     * Never stores the raw string value; cleared automatically on any subsequent edit.
     */
    fun markNotASecret(index: Int) {
        val (span, buf) = buffers.getOrNull(index) ?: return
        buf.clear()
        buffers.removeAt(index)
        exclusions += RevisionExclusion(revision, span.start, span.end)
    }

    fun sanitizedText(): SanitizedText {
        val spans = buffers.map { it.first }
        if (spans.isEmpty()) return SanitizedText(rawDraft)
        val sb = StringBuilder(rawDraft.length)
        var cursor = 0
        for (s in spans) {
            sb.append(rawDraft, cursor, s.start)
            sb.append("{{SECRET:").append(s.varName).append("}}")
            cursor = s.end
        }
        sb.append(rawDraft, cursor, rawDraft.length)
        return SanitizedText(sb.toString())
    }

    fun clearAll() {
        clearBuffers()
        exclusions.clear()
        rawDraft = ""
        revision += 1
    }

    private fun clearBuffers() {
        buffers.forEach { it.second.clear() }
        buffers.clear()
    }
}
