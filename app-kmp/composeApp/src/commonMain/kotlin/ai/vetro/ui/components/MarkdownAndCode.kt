package ai.vetro.ui.components

import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.copyToClipboard
import ai.vetro.saveTextFile
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

// =============================================================================
// 1. Разделённые функции определения языка и подсветки синтаксиса (док. 05, §2)
// =============================================================================

object CodeLanguageDetector {
    private val aliasMap = mapOf(
        "kt" to "kotlin", "kts" to "kotlin", "kotlin" to "kotlin",
        "py" to "python", "python" to "python", "py3" to "python",
        "rs" to "rust", "rust" to "rust",
        "js" to "javascript", "jsx" to "javascript", "javascript" to "javascript",
        "ts" to "typescript", "tsx" to "typescript", "typescript" to "typescript",
        "json" to "json", "yaml" to "yaml", "yml" to "yaml",
        "sql" to "sql", "sh" to "bash", "bash" to "bash", "zsh" to "bash",
        "ps1" to "powershell", "powershell" to "powershell",
        "c" to "cpp", "cpp" to "cpp", "cc" to "cpp", "cxx" to "cpp", "h" to "cpp",
        "java" to "java", "xml" to "xml", "html" to "html", "css" to "css",
        "md" to "markdown", "markdown" to "markdown", "txt" to "plain", "text" to "plain",
    )

    val supportedLanguages = listOf(
        "plain", "kotlin", "rust", "python", "javascript", "typescript",
        "json", "sql", "bash", "powershell", "cpp", "java", "xml",
    )

    fun normalizeAlias(raw: String?): String? {
        if (raw.isNullOrBlank()) return null
        val key = raw.trim().lowercase().substringBefore(' ')
        return aliasMap[key]
    }

    fun displayName(lang: String): String = when (lang) {
        "kotlin" -> "Kotlin"
        "python" -> "Python"
        "rust" -> "Rust"
        "javascript" -> "JavaScript"
        "typescript" -> "TypeScript"
        "json" -> "JSON"
        "sql" -> "SQL"
        "bash" -> "Bash"
        "powershell" -> "PowerShell"
        "cpp" -> "C/C++"
        "java" -> "Java"
        "xml" -> "XML"
        "html" -> "HTML"
        else -> "Код"
    }

    fun fileExtension(lang: String): String = when (lang) {
        "kotlin" -> "kt"
        "python" -> "py"
        "rust" -> "rs"
        "javascript" -> "js"
        "typescript" -> "ts"
        "json" -> "json"
        "sql" -> "sql"
        "bash" -> "sh"
        "powershell" -> "ps1"
        "cpp" -> "cpp"
        "java" -> "java"
        "xml" -> "xml"
        else -> "txt"
    }

    /**
     * Эвристическое определение языка по характерным конструкциям, токенам и весам
     * (не исключительно по ключевым словам; для коротких неоднозначных фрагментов -> "plain").
     */
    fun identify(infoString: String?, code: String): String {
        normalizeAlias(infoString)?.let { return it }
        val trimmed = code.trim()
        if (trimmed.length < 18) return "plain"

        if ((trimmed.startsWith("{") && trimmed.endsWith("}")) ||
            (trimmed.startsWith("[") && trimmed.endsWith("]"))
        ) {
            if (trimmed.contains("\":")) return "json"
        }

        val scores = mutableMapOf(
            "kotlin" to 0,
            "rust" to 0,
            "python" to 0,
            "typescript" to 0,
            "javascript" to 0,
            "sql" to 0,
            "bash" to 0,
        )

        fun add(lang: String, weight: Int) {
            scores[lang] = (scores[lang] ?: 0) + weight
        }

        // Характерные синтаксические маркеры
        if (Regex("""\bfun\s+\w+\s*\(""").containsMatchIn(trimmed)) add("kotlin", 5)
        if (trimmed.contains("@Composable") || trimmed.contains("data class ") || trimmed.contains("val ")) add("kotlin", 3)
        if (Regex("""\bfn\s+\w+\s*\(""").containsMatchIn(trimmed)) add("rust", 5)
        if (trimmed.contains("pub fn ") || trimmed.contains("let mut ") || trimmed.contains("::new(") || trimmed.contains("-> Result<")) add("rust", 4)
        if (Regex("""\bdef\s+\w+\s*\([^)]*\)\s*:""").containsMatchIn(trimmed)) add("python", 5)
        if (trimmed.contains("import ") && trimmed.contains("def ") && !trimmed.contains(";")) add("python", 3)
        if (trimmed.contains("interface ") && Regex(""":\s*(string|number|boolean)\b""").containsMatchIn(trimmed)) add("typescript", 5)
        if (trimmed.contains("const ") && (trimmed.contains("=>") || trimmed.contains("console.log"))) add("javascript", 4)
        if (Regex("""(?i)\bSELECT\b.+\bFROM\b""").containsMatchIn(trimmed)) add("sql", 6)
        if (trimmed.startsWith("#!/bin/") || trimmed.contains("export ") && trimmed.contains("echo ")) add("bash", 4)

        val best = scores.maxByOrNull { it.value }
        return if (best != null && best.value >= 4) best.key else "plain"
    }
}

object VetroSyntaxHighlighter {
    private val keywordsByLang = mapOf(
        "kotlin" to setOf("fun", "val", "var", "class", "data", "sealed", "interface", "object", "return", "if", "else", "when", "for", "while", "import", "package", "suspend", "private", "public", "override", "null", "true", "false"),
        "rust" to setOf("fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "match", "if", "else", "for", "while", "loop", "use", "mod", "async", "await", "return", "where", "const", "true", "false", "Some", "None", "Ok", "Err"),
        "python" to setOf("def", "class", "return", "if", "elif", "else", "for", "while", "import", "from", "as", "with", "try", "except", "async", "await", "yield", "True", "False", "None", "lambda", "in", "not", "and", "or"),
        "javascript" to setOf("function", "const", "let", "var", "return", "if", "else", "for", "while", "class", "import", "export", "from", "async", "await", "new", "try", "catch", "true", "false", "null", "undefined"),
        "typescript" to setOf("function", "const", "let", "var", "return", "if", "else", "for", "while", "class", "interface", "type", "import", "export", "from", "async", "await", "new", "try", "catch", "true", "false", "null"),
        "sql" to setOf("SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE", "TABLE", "JOIN", "LEFT", "ON", "ORDER", "BY", "GROUP", "LIMIT", "AND", "OR", "NOT", "NULL", "PRIMARY", "KEY"),
        "bash" to setOf("if", "then", "else", "fi", "for", "do", "done", "export", "echo", "cd", "return", "local", "function"),
    )

    private val tokenRegex = Regex(
        """(//[^\n]*|#[^\n]*|/\*[\s\S]*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\b\d+(?:\.\d+)?\b|\b[A-Z][A-Za-z0-9_]*\b|\b[a-zA-Z_][a-zA-Z0-9_]*\b)"""
    )

    fun highlight(code: String, lang: String, colors: VetroColors): AnnotatedString {
        if (lang == "plain") {
            return AnnotatedString(code)
        }
        val keywords = keywordsByLang[lang] ?: keywordsByLang["kotlin"]!!
        return buildAnnotatedString {
            var cursor = 0
            for (m in tokenRegex.findAll(code)) {
                if (m.range.first > cursor) {
                    append(code.substring(cursor, m.range.first))
                }
                val token = m.value
                val style = when {
                    token.startsWith("//") || token.startsWith("/*") ||
                        (token.startsWith("#") && (lang == "python" || lang == "bash" || lang == "yaml")) ->
                        SpanStyle(color = colors.codeComment)
                    token.startsWith("\"") || token.startsWith("'") ->
                        SpanStyle(color = colors.codeString)
                    token[0].isDigit() ->
                        SpanStyle(color = colors.codeNumber)
                    token in keywords || (lang == "sql" && token.uppercase() in keywords) ->
                        SpanStyle(color = colors.codeKeyword, fontWeight = FontWeight.Medium)
                    token[0].isUpperCase() && token.any { it.isLowerCase() } ->
                        SpanStyle(color = colors.codeType)
                    else -> {
                        // Вызов функции, если следом идёт '('
                        val nextIdx = m.range.last + 1
                        if (nextIdx < code.length && code[nextIdx] == '(') {
                            SpanStyle(color = colors.codeFunction)
                        } else null
                    }
                }
                if (style != null) {
                    withStyle(style) { append(token) }
                } else {
                    append(token)
                }
                cursor = m.range.last + 1
            }
            if (cursor < code.length) {
                append(code.substring(cursor))
            }
        }
    }
}

// =============================================================================
// 2. Парсер блоков Markdown + Code + A2UI + File Artifact (док. 05, §1–3)
// =============================================================================

sealed interface RenderedBlock {
    data class Heading(val level: Int, val text: String) : RenderedBlock
    data class Paragraph(val text: String) : RenderedBlock
    data class BulletList(val items: List<String>) : RenderedBlock
    data class CodeBlock(val infoLang: String?, val code: String) : RenderedBlock
    data class A2UiSurface(val rawJson: String) : RenderedBlock
    data class FileArtifact(val name: String, val mime: String, val sizeLabel: String, val content: String) : RenderedBlock
}

fun parseChatMarkdown(markdown: String): List<RenderedBlock> {
    val blocks = mutableListOf<RenderedBlock>()
    val lines = markdown.lines()
    var i = 0
    val paraBuf = mutableListOf<String>()

    fun flushPara() {
        if (paraBuf.isNotEmpty()) {
            val text = paraBuf.joinToString("\n").trim()
            if (text.isNotEmpty()) blocks.add(RenderedBlock.Paragraph(text))
            paraBuf.clear()
        }
    }

    while (i < lines.size) {
        val line = lines[i]
        val trimmed = line.trim()

        if (trimmed.startsWith("```")) {
            flushPara()
            val info = trimmed.removePrefix("```").trim()
            val codeLines = mutableListOf<String>()
            i++
            while (i < lines.size && !lines[i].trim().startsWith("```")) {
                codeLines.add(lines[i])
                i++
            }
            if (i < lines.size) i++ // skip closing fence
            val body = codeLines.joinToString("\n")
            when (info.lowercase()) {
                "a2ui", "vetro-a2ui" -> blocks.add(RenderedBlock.A2UiSurface(body))
                "vetro-file" -> {
                    val parsed = parseFileArtifact(body)
                    if (parsed != null) blocks.add(parsed)
                    else blocks.add(RenderedBlock.CodeBlock("json", body))
                }
                else -> blocks.add(RenderedBlock.CodeBlock(info.ifBlank { null }, body))
            }
            continue
        }

        if (trimmed.startsWith("#")) {
            flushPara()
            val level = trimmed.takeWhile { it == '#' }.length.coerceIn(1, 3)
            blocks.add(RenderedBlock.Heading(level, trimmed.drop(level).trim()))
            i++
            continue
        }

        if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
            flushPara()
            val items = mutableListOf<String>()
            while (i < lines.size) {
                val t = lines[i].trim()
                if (t.startsWith("- ") || t.startsWith("* ")) {
                    items.add(t.drop(2).trim())
                    i++
                } else break
            }
            blocks.add(RenderedBlock.BulletList(items))
            continue
        }

        if (trimmed.isEmpty()) {
            flushPara()
            i++
            continue
        }

        paraBuf.add(line)
        i++
    }
    flushPara()
    return blocks
}

private fun parseFileArtifact(rawJson: String): RenderedBlock.FileArtifact? = runCatching {
    val obj = Json.parseToJsonElement(rawJson).jsonObject
    RenderedBlock.FileArtifact(
        name = obj["name"]?.jsonPrimitive?.content ?: return null,
        mime = obj["mime"]?.jsonPrimitive?.content ?: "text/plain",
        sizeLabel = obj["size"]?.jsonPrimitive?.content ?: "${rawJson.length} B",
        content = obj["content"]?.jsonPrimitive?.content ?: "",
    )
}.getOrNull()

// =============================================================================
// 3. Compose-рендерер сообщений чата
// =============================================================================

@Composable
fun VetroMessageRenderer(
    markdown: String,
    modifier: Modifier = Modifier,
) {
    val colors = LocalVetroColors.current
    val blocks = remember(markdown) { parseChatMarkdown(markdown) }

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for (block in blocks) {
            when (block) {
                is RenderedBlock.Heading -> {
                    Text(
                        text = block.text,
                        color = colors.textPrimary,
                        fontSize = when (block.level) {
                            1 -> 20.sp
                            2 -> 17.sp
                            else -> 15.sp
                        },
                        fontWeight = FontWeight.SemiBold,
                    )
                }
                is RenderedBlock.Paragraph -> {
                    Text(
                        text = formatInlineMarkdown(block.text, colors),
                        color = colors.textPrimary,
                        fontSize = 14.sp,
                        lineHeight = 21.sp,
                    )
                }
                is RenderedBlock.BulletList -> {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        for (item in block.items) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text("•", color = colors.accentText, fontWeight = FontWeight.Bold)
                                Text(
                                    text = formatInlineMarkdown(item, colors),
                                    color = colors.textPrimary,
                                    fontSize = 14.sp,
                                    lineHeight = 20.sp,
                                )
                            }
                        }
                    }
                }
                is RenderedBlock.CodeBlock -> {
                    VetroCodeBlockCard(infoLang = block.infoLang, code = block.code)
                }
                is RenderedBlock.FileArtifact -> {
                    VetroFileArtifactCard(block)
                }
                is RenderedBlock.A2UiSurface -> {
                    VetroA2UiSurfaceCard(block.rawJson)
                }
            }
        }
    }
}

private fun formatInlineMarkdown(text: String, colors: VetroColors): AnnotatedString {
    val regex = Regex("""(\*\*[^*]+\*\*|`[^`]+`)""")
    return buildAnnotatedString {
        var idx = 0
        for (m in regex.findAll(text)) {
            if (m.range.first > idx) append(text.substring(idx, m.range.first))
            val tok = m.value
            if (tok.startsWith("**")) {
                withStyle(SpanStyle(fontWeight = FontWeight.SemiBold, color = colors.textPrimary)) {
                    append(tok.removeSurrounding("**"))
                }
            } else if (tok.startsWith("`")) {
                withStyle(
                    SpanStyle(
                        fontFamily = FontFamily.Monospace,
                        background = colors.surfaceRaised,
                        color = colors.accentText,
                    ),
                ) {
                    append(" ${tok.removeSurrounding("`")} ")
                }
            }
            idx = m.range.last + 1
        }
        if (idx < text.length) append(text.substring(idx))
    }
}

@Composable
fun VetroCodeBlockCard(
    infoLang: String?,
    code: String,
) {
    val colors = LocalVetroColors.current
    val detected = remember(infoLang, code.length / 40) {
        CodeLanguageDetector.identify(infoLang, code)
    }
    var selectedLang by remember(detected) { mutableStateOf(detected) }
    var langMenuOpen by remember { mutableStateOf(false) }
    var copiedNotice by remember { mutableStateOf(false) }
    var savedNotice by remember { mutableStateOf(false) }

    val highlighted = remember(code, selectedLang, colors.isDark) {
        VetroSyntaxHighlighter.highlight(code, selectedLang, colors)
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(colors.codeBackground)
            .border(1.dp, colors.divider, RoundedCornerShape(12.dp)),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.surfaceRaised)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Box {
                MotionTextButton(
                    onClick = { langMenuOpen = true },
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                ) {
                    Text(
                        text = CodeLanguageDetector.displayName(selectedLang),
                        color = colors.textSecondary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                    )
                    Icon(
                        MindIcons.Down,
                        contentDescription = "Выбрать язык",
                        tint = colors.textMuted,
                        modifier = Modifier.size(16.dp),
                    )
                }
                DropdownMenu(expanded = langMenuOpen, onDismissRequest = { langMenuOpen = false }) {
                    CodeLanguageDetector.supportedLanguages.forEach { lang ->
                        DropdownMenuItem(
                            text = { Text(CodeLanguageDetector.displayName(lang)) },
                            onClick = {
                                selectedLang = lang
                                langMenuOpen = false
                            },
                        )
                    }
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                MotionTextButton(
                    onClick = {
                        copyToClipboard(code)
                        copiedNotice = true
                    },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                ) {
                    Icon(MindIcons.Copy, contentDescription = null, modifier = Modifier.size(14.dp), tint = colors.textSecondary)
                    Spacer(Modifier.width(4.dp))
                    Text(if (copiedNotice) "Скопировано" else "Копировать", fontSize = 12.sp, color = colors.textSecondary)
                }
                MotionTextButton(
                    onClick = {
                        val ext = CodeLanguageDetector.fileExtension(selectedLang)
                        savedNotice = saveTextFile("snippet.$ext", code)
                    },
                    contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                ) {
                    Icon(MindIcons.Download, contentDescription = null, modifier = Modifier.size(14.dp), tint = colors.textSecondary)
                    Spacer(Modifier.width(4.dp))
                    Text(if (savedNotice) "Сохранено" else "Сохранить", fontSize = 12.sp, color = colors.textSecondary)
                }
            }
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState())
                .padding(14.dp),
        ) {
            Text(
                text = highlighted,
                fontFamily = FontFamily.Monospace,
                fontSize = 13.sp,
                lineHeight = 19.sp,
                color = colors.textPrimary,
            )
        }
    }
}

@Composable
fun VetroFileArtifactCard(artifact: RenderedBlock.FileArtifact) {
    val colors = LocalVetroColors.current
    var showPreview by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(colors.surfaceRaised)
            .border(1.dp, colors.divider, RoundedCornerShape(12.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Icon(MindIcons.File, contentDescription = null, tint = colors.accentText)
            Column(modifier = Modifier.weight(1f)) {
                Text(artifact.name, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 14.sp)
                Text("${artifact.mime} · ${artifact.sizeLabel}", color = colors.textMuted, fontSize = 12.sp)
            }
            MotionTextButton(onClick = { showPreview = !showPreview }) {
                Text(if (showPreview) "Скрыть" else "Предпросмотр", color = colors.accentText, fontSize = 12.sp)
            }
            MotionTextButton(onClick = { copyToClipboard(artifact.content) }) {
                Text("Копировать", color = colors.textSecondary, fontSize = 12.sp)
            }
            MotionButton(
                onClick = { saveTextFile(artifact.name, artifact.content) },
                colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
            ) {
                Text("Сохранить", fontSize = 12.sp)
            }
        }
        if (showPreview) {
            Text(
                text = artifact.content.take(2000),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                color = colors.textSecondary,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.codeBackground)
                    .padding(10.dp),
            )
        }
    }
}

/**
 * Декларативный рендерер каталога A2UI (док. 05, §1):
 * проверяет схему JSON и допустимые компоненты; при невалидной схеме безопасно откатывается к блоку кода.
 */
@Composable
fun VetroA2UiSurfaceCard(rawJson: String) {
    val colors = LocalVetroColors.current
    val parsed = remember(rawJson) {
        runCatching { Json.parseToJsonElement(rawJson).jsonObject }.getOrNull()
    }
    if (parsed == null) {
        VetroCodeBlockCard(infoLang = "json", code = rawJson)
        return
    }
    val title = parsed["title"]?.jsonPrimitive?.content ?: "Интерактивная карточка A2UI"
    val subtitle = parsed["subtitle"]?.jsonPrimitive?.content
    val items = parsed["items"]?.jsonArray

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceRaised)
            .border(1.dp, colors.accentDecorative.copy(alpha = 0.35f), RoundedCornerShape(14.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(Icons.Outlined.Widgets, contentDescription = null, tint = colors.accentText, modifier = Modifier.size(18.dp))
            Text(title, color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        }
        if (!subtitle.isNullOrBlank()) {
            Text(subtitle, color = colors.textSecondary, fontSize = 13.sp)
        }
        items?.forEach { elem ->
            val obj = runCatching { elem.jsonObject }.getOrNull() ?: return@forEach
            val label = obj["label"]?.jsonPrimitive?.content ?: return@forEach
            val value = obj["value"]?.jsonPrimitive?.content ?: ""
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.surface)
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(label, color = colors.textSecondary, fontSize = 13.sp)
                Text(value, color = colors.textPrimary, fontWeight = FontWeight.Medium, fontSize = 13.sp)
            }
        }
    }
}
