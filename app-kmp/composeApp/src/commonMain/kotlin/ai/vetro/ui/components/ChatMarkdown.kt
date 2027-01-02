package ai.vetro.ui.components

import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.FilesBlock
import ai.vetro.model.GenBlock
import ai.vetro.model.ShowBlock
import ai.vetro.model.SpaceFile
import ai.vetro.model.StepsSummary
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.serialization.json.*

// Everything an assistant message can contain. Five blocks carry the whole app (code, steps, data, decision,
// file); anything else the model wants to draw goes through the HTML sandbox.

internal enum class Align { Start, Center, End }

internal data class ListItem(val depth: Int, val marker: String, val text: String, val check: Int? = null, val checked: Boolean = false)

internal data class TimelineItem(val time: String, val text: String, val state: String)

sealed interface RenderedBlock {
    data class Heading(val level: Int, val text: String) : RenderedBlock
    data class Paragraph(val text: String) : RenderedBlock
    data class Quote(val text: String) : RenderedBlock
    data object Rule : RenderedBlock
    data class CodeBlock(val infoLang: String?, val code: String, val closed: Boolean = true) : RenderedBlock
    data class A2UiSurface(val rawJson: String) : RenderedBlock
    data class FileArtifact(val name: String, val mime: String, val sizeLabel: String, val content: String) : RenderedBlock
    /** A block that is still being written and cannot be drawn yet. */
    data class Pending(val label: String) : RenderedBlock
    data class Error(val message: String) : RenderedBlock
    data class Suggest(val options: List<String>) : RenderedBlock
    /** A photo or a video the assistant made. */
    data class GenMedia(val gen: GenBlock) : RenderedBlock
    /** The answer read aloud by two hosts. */
    data class Show(val show: ShowBlock) : RenderedBlock
}

internal data class ListBlock(val items: List<ListItem>) : RenderedBlock
internal data class TableBlock(val header: List<String>, val rows: List<List<String>>, val aligns: List<Align>) : RenderedBlock
internal data class ChartBlock(val spec: ChartSpec) : RenderedBlock
internal data class TimelineBlock(val items: List<TimelineItem>) : RenderedBlock
internal data class StepsBlock(val summary: StepsSummary) : RenderedBlock
internal data class FilesListBlock(val space: String, val files: List<SpaceFile>) : RenderedBlock

internal val blockJson = Json { ignoreUnknownKeys = true; isLenient = true }

private val serviceFence = Regex("""(?ms)^```vetro-[a-z]+[^\n]*\n.*?^```[ \t]*\n?""")

/** The message as a person reads it: without the bookkeeping the host stores next to the report. */
internal fun readable(content: String): String =
    if ("```vetro-" !in content) content else serviceFence.replace(content, "").trim()

private val tableRule = Regex("""^(?=.*\|)\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$""")
private val listMarker = Regex("""^(\s*)([-*+•]|\d{1,3}[.)])\s+(.*)$""")
private val checkMarker = Regex("""^\[([ xX])]\s*(.*)$""")
private val ruleLine = Regex("""^\s*([-*_])(\s*\1){2,}\s*$""")
private val headingLine = Regex("""^#{1,6}\s+.*$""")

private fun cells(line: String): List<String> {
    val out = mutableListOf<String>()
    val cell = StringBuilder()
    var code = false
    val body = line.trim().removePrefix("|")
    var i = 0
    while (i < body.length) {
        val ch = body[i]
        when {
            ch == '\\' && body.getOrNull(i + 1) == '|' -> { cell.append('|'); i++ }
            ch == '`' -> { code = !code; cell.append(ch) }
            ch == '|' && !code -> { out += cell.toString().trim(); cell.clear() }
            else -> cell.append(ch)
        }
        i++
    }
    if (cell.isNotBlank()) out += cell.toString().trim()
    return out
}

internal fun parseChatMarkdown(markdown: String): List<RenderedBlock> {
    val blocks = mutableListOf<RenderedBlock>()
    val lines = markdown.lines()
    val paragraph = mutableListOf<String>()
    var checks = 0
    var i = 0

    fun flush() {
        val text = paragraph.joinToString("\n").trim()
        if (text.isNotEmpty()) blocks += RenderedBlock.Paragraph(text)
        paragraph.clear()
    }

    while (i < lines.size) {
        val line = lines[i]
        val trimmed = line.trim()
        when {
            trimmed.startsWith("```") -> {
                flush()
                val info = trimmed.trimStart('`').trim()
                val code = mutableListOf<String>()
                i++
                while (i < lines.size && !lines[i].trim().startsWith("```")) code += lines[i++]
                val closed = i < lines.size
                if (closed) i++
                fenced(info, code.joinToString("\n"), closed)?.let(blocks::add)
            }
            headingLine.matches(trimmed) -> {
                flush()
                val level = trimmed.takeWhile { it == '#' }.length.coerceIn(1, 3)
                blocks += RenderedBlock.Heading(level, trimmed.trimStart('#').trim().trimEnd('#').trim())
                i++
            }
            ruleLine.matches(line) -> { flush(); blocks += RenderedBlock.Rule; i++ }
            '|' in line && i + 1 < lines.size && '-' in lines[i + 1] && tableRule.matches(lines[i + 1]) -> {
                flush()
                val header = cells(line)
                val aligns = cells(lines[i + 1]).map {
                    when {
                        it.startsWith(":") && it.endsWith(":") -> Align.Center
                        it.endsWith(":") -> Align.End
                        else -> Align.Start
                    }
                }
                i += 2
                val rows = mutableListOf<List<String>>()
                while (i < lines.size && '|' in lines[i] && !lines[i].trim().startsWith("```")) {
                    val row = cells(lines[i++])
                    rows += List(header.size) { row.getOrElse(it) { "" } }
                }
                if (header.isNotEmpty()) blocks += TableBlock(header, rows, List(header.size) { aligns.getOrElse(it) { Align.Start } })
            }
            trimmed.startsWith(">") -> {
                flush()
                val quote = mutableListOf<String>()
                while (i < lines.size && lines[i].trim().startsWith(">")) quote += lines[i++].trim().removePrefix(">").trim()
                blocks += RenderedBlock.Quote(quote.joinToString("\n"))
            }
            listMarker.matches(line) -> {
                flush()
                val items = mutableListOf<ListItem>()
                while (i < lines.size) {
                    val match = listMarker.matchEntire(lines[i])
                    if (match != null && !ruleLine.matches(lines[i])) {
                        val (pad, marker, text) = match.destructured
                        val check = checkMarker.matchEntire(text)?.takeIf { marker == "-" || marker == "*" }
                        items += ListItem(
                            depth = (pad.replace("\t", "  ").length / 2).coerceAtMost(4),
                            marker = if (marker[0].isDigit()) marker.dropLast(1) + "." else "•",
                            text = check?.groupValues?.get(2) ?: text,
                            check = if (check != null) checks++ else null,
                            checked = check != null && check.groupValues[1].isNotBlank(),
                        )
                        i++
                    } else if (items.isNotEmpty() && lines[i].isNotBlank() && lines[i].startsWith("  ") && !lines[i].trim().startsWith("```")) {
                        // A wrapped line belongs to the item above it.
                        items += items.removeAt(items.lastIndex).let { it.copy(text = it.text + "\n" + lines[i].trim()) }
                        i++
                    } else if (lines[i].isBlank() && lines.getOrNull(i + 1)?.let(listMarker::matches) == true) i++
                    else break
                }
                blocks += ListBlock(items)
            }
            trimmed.isEmpty() -> { flush(); i++ }
            else -> { paragraph += line; i++ }
        }
    }
    flush()
    return blocks
}

private fun fenced(info: String, body: String, closed: Boolean): RenderedBlock? {
    val kind = info.lowercase().substringBefore(' ')
    if (!closed) when (kind) {
        "chart" -> return RenderedBlock.Pending("Строю график")
        "timeline" -> return RenderedBlock.Pending("Строю план")
        "a2ui", "vetro-a2ui" -> return RenderedBlock.Pending("Собираю карточку")
        "suggest" -> return null
    }
    // Models often wrap a table into a code fence. A reader still wants the table.
    if (kind in setOf("", "markdown", "md", "table")) (parseChatMarkdown(body).singleOrNull() as? TableBlock)?.let { return it }
    fun <T> read(block: () -> T): T? = runCatching(block).getOrNull()
    return when (kind) {
        "chart" -> parseChart(body)?.let(::ChartBlock)
        "timeline" -> TimelineBlock(body.lines().filter { it.isNotBlank() }.map { line ->
            val parts = line.trim().trim('|').split('|').map(String::trim)
            val state = parts.getOrNull(2)?.lowercase().orEmpty()
            TimelineItem(if (parts.size > 1) parts[0] else "", if (parts.size > 1) parts[1] else parts[0], when (state) {
                "done", "готово", "сделано" -> "done"
                "now", "сейчас", "в работе" -> "now"
                else -> "next"
            })
        }).takeIf { it.items.isNotEmpty() }
        "suggest" -> return body.lines().map { it.trim().removePrefix("-").trim() }.filter { it.isNotEmpty() }.take(4)
            .takeIf { it.isNotEmpty() }?.let { RenderedBlock.Suggest(it) }
        "vetro-steps" -> read { StepsBlock(blockJson.decodeFromString<StepsSummary>(body)) }
        "vetro-files" -> read { blockJson.decodeFromString<FilesBlock>(body) }?.let { FilesListBlock(it.chat, it.files) }
        "vetro-gen" -> read { blockJson.decodeFromString<GenBlock>(body) }?.takeIf { it.path.isNotBlank() }?.let { RenderedBlock.GenMedia(it) }
        "vetro-show" -> read { blockJson.decodeFromString<ShowBlock>(body) }?.takeIf { it.path.isNotBlank() }?.let { RenderedBlock.Show(it) }
        "vetro-error" -> read { RenderedBlock.Error(blockJson.parseToJsonElement(body).jsonObject["message"]!!.jsonPrimitive.content) }
        "a2ui", "vetro-a2ui" -> RenderedBlock.A2UiSurface(body)
        "vetro-file" -> read {
            val obj = blockJson.parseToJsonElement(body).jsonObject
            fun field(name: String) = obj[name]?.jsonPrimitive?.content
            RenderedBlock.FileArtifact(field("name")!!, field("mime") ?: "text/plain", field("size") ?: "${body.length} B", field("content").orEmpty())
        }
        else -> RenderedBlock.CodeBlock(info.ifBlank { null }, body, closed)
    } ?: RenderedBlock.CodeBlock(if (kind in setOf("chart", "vetro-file")) "json" else "txt", body, closed)
}

private val inline = Regex(
    """(`+)(.+?)\1|\*\*(.+?)\*\*|__(.+?)__|~~(.+?)~~|!?\[([^\]\n]*)]\(([^)\n]+)\)|(?<![\w*])\*([^*\n]+?)\*(?![\w*])|(?<![\w_])_([^_\n]+?)_(?![\w_])|(https?://[^\s<>)\]`"«»]+)""",
)

internal fun formatInline(text: String, colors: VetroColors, onLink: (String) -> Unit): AnnotatedString = buildAnnotatedString {
    fun walk(part: String) {
        var at = 0
        for (m in inline.findAll(part)) {
            append(part.substring(at, m.range.first))
            at = m.range.last + 1
            val g = m.groupValues
            fun link(target: String, label: () -> Unit) {
                val style = TextLinkStyles(
                    SpanStyle(color = colors.accentText, fontWeight = FontWeight.Medium),
                    hoveredStyle = SpanStyle(textDecoration = TextDecoration.Underline),
                    pressedStyle = SpanStyle(background = colors.accentSoft),
                )
                withLink(LinkAnnotation.Clickable(target, style) { onLink(target) }) { label() }
            }
            when {
                g[2].isNotEmpty() -> withStyle(SpanStyle(fontFamily = FontFamily.Monospace, fontSize = .92.em, background = colors.inset, color = colors.textPrimary)) {
                    append("\u2009" + g[2].trim() + "\u2009")
                }
                g[3].isNotEmpty() || g[4].isNotEmpty() -> withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { walk(g[3] + g[4]) }
                g[5].isNotEmpty() -> withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { walk(g[5]) }
                g[7].isNotEmpty() -> link(g[7].trim().substringBefore(" \"")) { append(g[6].ifBlank { g[7].substringAfterLast('/') }) }
                g[8].isNotEmpty() || g[9].isNotEmpty() -> withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { walk(g[8] + g[9]) }
                g[10].isNotEmpty() -> {
                    val url = g[10].trimEnd('.', ',', ';', ':', '!', '?')
                    link(url) { append(url) }
                    append(g[10].removePrefix(url))
                }
            }
        }
        append(part.substring(at))
    }
    walk(text)
}

private val Float.em get() = androidx.compose.ui.unit.TextUnit(this, androidx.compose.ui.unit.TextUnitType.Em)
private val Double.em get() = toFloat().em

@Composable
internal fun InlineText(
    text: String, modifier: Modifier = Modifier, size: Float = 15f, color: androidx.compose.ui.graphics.Color = LocalVetroColors.current.textPrimary,
    weight: FontWeight? = null, align: androidx.compose.ui.text.style.TextAlign? = null,
) {
    val colors = LocalVetroColors.current
    val open = LocalLinkOpener.current
    val value = remember(text, colors, open) { formatInline(text, colors, open) }
    Text(value, modifier, color = color, fontSize = size.sp, lineHeight = (size * 1.5f).sp, fontWeight = weight, textAlign = align)
}

internal val LocalLinkOpener = staticCompositionLocalOf<(String) -> Unit> { {} }

/** Draws a whole message. [streaming] text is still growing, so follow-ups and playback wait until it is complete. */
@Composable
fun VetroMessageRenderer(markdown: String, modifier: Modifier = Modifier, streaming: Boolean = false) {
    val blocks = remember(markdown) { parseChatMarkdown(markdown) }
    val uri = LocalUriHandler.current
    val actions = LocalChatActions.current
    val message = LocalMessage.current
    val files = rememberFileActions(message.space)
    var linked by remember { mutableStateOf<SpaceFile?>(null) }
    val known = remember(blocks) { blocks.filterIsInstance<FilesListBlock>().flatMap { it.files } }
    val opener = remember(uri, files, known) {
        { target: String ->
            if (target.startsWith("http://") || target.startsWith("https://") || target.startsWith("mailto:")) {
                runCatching { uri.openUri(target) }.onFailure { actions.notify("Не удалось открыть ссылку") }
                Unit
            } else {
                val path = decodePath(target)
                val file = known.firstOrNull { it.path == path } ?: SpaceFile(path, mime = mimeFor(path))
                if (actions.onPc) files.reveal(file) else linked = file
            }
        }
    }
    CompositionLocalProvider(LocalLinkOpener provides opener) {
        Column(modifier, verticalArrangement = spacedBy(12.dp)) {
            val mark = LocalSearchMark.current
            val found = remember(blocks, mark) { mark?.let { m -> blocks.indexOfFirst { it.says(m.needle) } } ?: -1 }
            blocks.forEachIndexed { index, block ->
                val draw: @Composable () -> Unit = {
                    when (block) {
                        is RenderedBlock.Heading, is RenderedBlock.Paragraph, is RenderedBlock.Quote, is ListBlock -> Block(block, streaming)
                        // Menus and dialogs open from these, and text in another window must not join this selection.
                        else -> DisableSelection { Block(block, streaming) }
                    }
                }
                if (mark != null && index == found) SearchSpot(mark, content = draw) else draw()
            }
        }
    }
    linked?.let { DisableSelection { FileSheet(it, files) { linked = null } } }
}

/** Whether the words a search looked for are in what this block shows. Service blocks are never searched. */
private fun RenderedBlock.says(needle: String): Boolean = when (this) {
    is RenderedBlock.Heading, is RenderedBlock.Paragraph, is RenderedBlock.Quote, is RenderedBlock.CodeBlock,
    is ListBlock, is TableBlock, is TimelineBlock,
    -> needle in toString().replace("**", "").lowercase()
    else -> false
}

private fun decodePath(target: String): String {
    val raw = target.removePrefix("file://").removePrefix("file:").removePrefix("./")
    return runCatching { java.net.URLDecoder.decode(raw.replace("+", "%2B"), "UTF-8") }.getOrDefault(raw)
}

@Composable
private fun Block(block: RenderedBlock, streaming: Boolean) {
    val colors = LocalVetroColors.current
    val message = LocalMessage.current
    when (block) {
        is RenderedBlock.Heading -> InlineText(block.text, Modifier.quoteHeading(block.text).padding(top = 2.dp),
            size = when (block.level) { 1 -> 21f; 2 -> 18f; else -> 16f }, weight = FontWeight.SemiBold)
        is RenderedBlock.Paragraph -> InlineText(block.text)
        is RenderedBlock.Quote -> Box(Modifier.drawBehind { drawRect(colors.textQuaternary, size = Size(2.dp.toPx(), size.height)) }.padding(start = 14.dp)) {
            InlineText(block.text, color = colors.textSecondary)
        }
        RenderedBlock.Rule -> Box(Modifier.fillMaxWidth().height(1.dp).background(colors.separator))
        is ListBlock -> ListView(block)
        is TableBlock -> TableView(block)
        is ChartBlock -> ChartCard(block.spec)
        is TimelineBlock -> TimelineView(block.items)
        is StepsBlock -> StepsSummaryView(block.summary)
        is FilesListBlock -> FilesCard(block.space, block.files)
        is RenderedBlock.Pending -> PendingBlock(block.label)
        is RenderedBlock.Error -> ErrorCard(block.message, retry = message.last && !streaming)
        is RenderedBlock.Suggest -> if (message.last && !streaming) SuggestChips(block.options)
        is RenderedBlock.CodeBlock -> VetroCodeBlockCard(block.infoLang, block.code, block.closed)
        is RenderedBlock.GenMedia -> GenMediaCard(block.gen.shot())
        is RenderedBlock.Show -> ShowCard(block.show)
        is RenderedBlock.FileArtifact -> VetroFileArtifactCard(block)
        is RenderedBlock.A2UiSurface -> VetroA2UiSurfaceCard(block.rawJson)
    }
}

@Composable
private fun PendingBlock(label: String) {
    val colors = LocalVetroColors.current
    Box(Modifier.fillMaxWidth().background(colors.inset, RoundedCornerShape(16.dp)).padding(16.dp)) {
        ThinkingIndicator(label, seed = label.hashCode())
    }
}

@Composable
private fun ListView(block: ListBlock) {
    val colors = LocalVetroColors.current
    val actions = LocalChatActions.current
    val message = LocalMessage.current
    val checks = block.items.count { it.check != null }
    Column(verticalArrangement = spacedBy(if (checks > 0) 2.dp else 6.dp)) {
        if (checks > 1) {
            val done = block.items.count { it.check != null && it.checked }
            Row(horizontalArrangement = spacedBy(10.dp), verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
                modifier = Modifier.padding(bottom = 4.dp)) {
                ProgressTrack(done.toFloat() / checks, Modifier.weight(1f, fill = false).width(150.dp))
                Text("$done из $checks", color = colors.textMuted, fontSize = 12.sp)
            }
        }
        for (item in block.items) {
            val index = item.check
            if (index != null) CheckRow(
                checked = item.checked, text = item.text, modifier = Modifier.padding(start = (item.depth * 18).dp), fades = true,
                onChange = message.id?.let { id -> { value -> actions.check(id, index, value) } },
            ) else Row(Modifier.padding(start = (item.depth * 18).dp), horizontalArrangement = spacedBy(9.dp)) {
                if (item.marker == "•") Box(Modifier.padding(top = 9.dp).size(5.dp).background(colors.textMuted, CircleShape))
                else Text(item.marker, color = colors.textSecondary, fontSize = 15.sp, lineHeight = 22.5.sp)
                InlineText(item.text, Modifier.weight(1f, fill = false))
            }
        }
    }
}
