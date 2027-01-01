package ai.vetro.ui.screens

import androidx.compose.ui.graphics.Color
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.CircularProgressIndicator
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.*
import kotlinx.coroutines.flow.conflate
import ai.vetro.model.ChatMessageRecord
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*

internal data class Artifact(val name: String, val kind: String, val source: String, val message: String)
private val fence = Regex("""(?ms)^[ \t]*```([^\r\n]*)\r?\n(.*?)^[ \t]*```[ \t]*\r?$""")
private val safeFilename = Regex("""[\p{L}\d._-]{1,80}""")

// Derive versions from the selected path. Switching branches cannot mix siblings.
internal fun artifacts(messages: List<ChatMessageRecord>, live: String = ""): List<Artifact> = buildList {
    fun parse(id: String, body: String) {
        val slots = mutableMapOf<String,Int>()
        for (match in fence.findAll(body)) {
            val tag = match.groupValues[1].trim().split(Regex("\\s+"), limit = 2)
            val kind = tag.first().lowercase()
            if (kind !in setOf("html", "svg", "mermaid")) continue
            val ext = if (kind == "mermaid") "mmd" else kind
            val slot = (slots[kind] ?: 0) + 1
            slots[kind] = slot
            val name = tag.getOrNull(1)?.substringAfterLast('/')?.takeIf {
                safeFilename.matches(it) && it.endsWith(".$ext", true)
            } ?: "canvas-$slot.$ext"
            val source = match.groupValues[2].trimEnd('\r','\n')
            if (source.isNotBlank()) add(Artifact(name, kind, source, id))
        }
    }
    messages.filter { it.role == "assistant" }.forEach { parse(it.id, it.content) }
    if (live.isNotBlank()) parse("live", live)
}

// A virtual closing fence is only used to preview a partial streaming block.
// Never write this into history, or promote unfinished code to a saved version.
internal fun streamingArtifacts(text: String): List<Artifact> {
    if (!text.contains("```")) return emptyList()
    val open = text.lineSequence().count { it.trimStart().startsWith("```") } % 2 != 0
    return artifacts(emptyList(), if (open) "$text\n```" else text)
}

internal fun lineDiff(before: String, after: String): List<String> {
    val a = before.lines()
    val b = after.lines()
    if (a.size.toLong() * b.size > 800_000L || a.size + b.size > 6000) {
        val start = a.indices.firstOrNull { it >= b.size || a[it] != b[it] } ?: a.size
        var n = 0
        while (n < minOf(a.size,b.size) - start && a[a.lastIndex-n] == b[b.lastIndex-n]) n++
        return a.take(start).map { "  $it" } + a.subList(start, a.size-n).map { "- $it" } +
            b.subList(start, b.size-n).map { "+ $it" } + b.takeLast(n).map { "  $it" }
    }
    val lengths = Array(a.size + 1) { IntArray(b.size + 1) }
    for (i in a.indices.reversed()) for (j in b.indices.reversed()) {
        lengths[i][j] = if (a[i] == b[j]) lengths[i+1][j+1] + 1 else maxOf(lengths[i+1][j], lengths[i][j+1])
    }
    return buildList {
        var i = 0; var j = 0
        while (i < a.size || j < b.size) when {
            i < a.size && j < b.size && a[i] == b[j] -> { add("  " + a[i++]); j++ }
            i < a.size && (j == b.size || lengths[i+1][j] >= lengths[i][j+1]) -> add("- " + a[i++])
            else -> add("+ " + b[j++])
        }
    }
}

@Composable
internal fun ArtifactCanvas(items: List<Artifact>, client: VetroHostClient, en: Boolean, close: () -> Unit) {
    val c = LocalVetroColors.current
    val files = remember(items) { items.groupBy { it.name } }
    var name by remember { mutableStateOf<String?>(null) }
    val versions = files[name] ?: files.values.lastOrNull() ?: return
    var revision by remember(name) { mutableStateOf<Int?>(null) }
    val index = revision?.takeIf { it in versions.indices } ?: versions.lastIndex
    val item = versions[index]
    var tab by remember(item.name) { mutableIntStateOf(0) }
    var feedback by remember(item) { mutableStateOf("") }
    Column(Modifier.fillMaxSize().background(c.card.orNext { Color.Transparent }).padding(14.dp), verticalArrangement = spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Canvas", fontWeight = FontWeight.SemiBold, fontSize = 22.sp, color = c.textPrimary, modifier = Modifier.weight(1f))
            VetroSecondaryButton(if (en) "Save" else "Сохранить", {
                feedback = if (saveTextFile(item.name,item.source)) (if (en) "Saved" else "Сохранено")
                    else (if (en) "Not saved" else "Не сохранено")
            })
            VetroIconAction(MindIcons.Close, if (en) "Close" else "Закрыть", close)
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(6.dp)) {
            files.keys.forEach { file ->
                if (item.name == file) VetroPrimaryButton(file, {}, height = 38.dp, lead = false)
                else VetroSecondaryButton(file, { name = file; revision = null })
            }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(6.dp)) {
            versions.indices.reversed().forEach { n ->
                VetroSecondaryButton("v"+(n+1), { revision = n; if (n == 0 && tab == 2) tab = 1 }, enabled = n != index)
            }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(6.dp)) {
            val tabs = if (en) listOf("Preview","Code","Diff") else listOf("Превью","Код","Изменения")
            tabs.forEachIndexed { n, label ->
                if (n == tab) VetroPrimaryButton(label, {}, height = 38.dp, lead = false)
                else VetroSecondaryButton(label, { tab = n }, enabled = n != 2 || index > 0)
            }
        }
        if (feedback.isNotEmpty()) Text(feedback, color = c.textMuted)
        if (tab == 0) key(item.name, item.message, index) {
            var bitmap by remember { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
            var error by remember { mutableStateOf<String?>(null) }
            var retry by remember { mutableIntStateOf(0) }
            val latest by rememberUpdatedState(item.source)
            LaunchedEffect(client, retry) {
                // Backpressure on the renderer. Keep the last frame while streaming
                // and request only the newest source once the renderer is available.
                snapshotFlow { latest }.conflate().collect { source ->
                    error = null
                    try {
                        bitmap = withContext(Dispatchers.IO) {
                            checkNotNull(decodePicture(client.renderCanvas(item.kind, source)))
                        }
                    } catch (e: CancellationException) { throw e }
                    catch (e: Exception) { bitmap = null; error = e.message ?: "Canvas" }
                    if (item.message == "live") delay(850)
                }
            }
            Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                val picture = bitmap
                if (picture != null) Image(picture, item.name, Modifier.fillMaxSize())
                else if (error != null) Column {
                    Text(error.orEmpty(), color = c.textPrimary)
                    VetroSecondaryButton(if (en) "Retry" else "Повторить", { retry++ })
                } else CircularProgressIndicator(color = c.accentText)
            }
            Text(if (en) "Preview · External resources and scripts off" else "Превью · Внешние ресурсы и скрипты отключены",
                color = c.textMuted, fontSize = 12.sp)
        } else {
            val diff = tab == 2 && index > 0
            val lines = remember(item, diff, versions.getOrNull(index - 1)) { if (diff) lineDiff(versions[index-1].source,item.source) else item.source.lines() }
            if (diff) Text("v$index → v"+(index+1), color = c.textMuted)
            SelectionContainer(Modifier.weight(1f)) {
                LazyColumn(Modifier.fillMaxSize()) {
                    items(lines) { line ->
                        val color = when {
                            diff && line.startsWith("+ ") -> c.accentText
                            diff && line.startsWith("- ") -> c.danger
                            else -> c.textPrimary
                        }
                        Text(line, fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = color)
                    }
                }
            }
        }
    }
}
