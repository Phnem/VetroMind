package ai.vetro.ui.components

import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.formatFileSize
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.screens.CollectionSheet
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private const val FOLD_CHARS = 1_200
private const val FOLD_LINES = 16

/** A long message of the user's own, folded to its beginning. */
@Composable
internal fun FoldedText(text: String, en: Boolean) {
    val c = LocalVetroColors.current
    val long = remember(text) { text.length > FOLD_CHARS || text.count { it == '\n' } >= FOLD_LINES }
    val mark = LocalSearchMark.current
    val found = remember(text, mark) { mark?.let { text.lowercase().indexOf(it.needle) } ?: -1 }
    // A search result opens the text it is folded into.
    var open by remember(text, found) { mutableStateOf(found >= 0) }
    var foundY by remember(text) { mutableStateOf(0f) }
    Column {
        val said: @Composable () -> Unit = {
            Text(text, color = c.textPrimary, fontSize = 14.sp, lineHeight = 20.sp,
                maxLines = if (long && !open) FOLD_LINES - 4 else Int.MAX_VALUE, overflow = TextOverflow.Ellipsis,
                onTextLayout = { if (found in 0 until text.length) foundY = it.getLineTop(it.getLineForOffset(found)) })
        }
        if (mark != null && found >= 0) SearchSpot(mark, at = { foundY }, content = said) else said()
        if (long) DisableSelection {
            Text(if (open) if (en) "Show less" else "Свернуть" else if (en) "Read more" else "Читать далее",
                color = c.accentText, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.vetroClickable(RoundedCornerShape(8.dp)) { open = !open }.padding(vertical = 6.dp))
        }
    }
}

/** A text shown as a file: the card opens it for reading. */
@Composable
internal fun TextFileCard(name: String, body: String, en: Boolean) {
    val c = LocalVetroColors.current
    var reading by remember { mutableStateOf(false) }
    val size = remember(body) { formatFileSize(body.encodeToByteArray().size.toLong(), en) }
    val lines = remember(body) { body.count { it == '\n' } + 1 }
    val shape = RoundedCornerShape(14.dp)
    DisableSelection {
        Row(Modifier.widthIn(max = 320.dp).background(c.inset, shape).vetroClickable(shape) { reading = true }.padding(12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
            Icon(MindIcons.File, null, Modifier.size(26.dp), tint = c.accentText)
            Column {
                Text(name, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
                    overflow = TextOverflow.Ellipsis)
                Text("$size · " + if (en) "$lines lines" else "строк: $lines", color = c.textMuted, fontSize = 12.sp)
            }
        }
    }
    if (reading) CollectionSheet(name, { reading = false }) {
        // Laid out in pieces: one Text of a whole book would freeze the sheet.
        val pieces = remember(body) { body.lines().flatMap { it.chunked(2_000).ifEmpty { listOf("") } } }
        SelectionContainer {
            LazyColumn(Modifier.fillMaxWidth().heightIn(max = 520.dp)) {
                items(pieces) { Text(it, color = c.textPrimary, fontSize = 13.sp, lineHeight = 19.sp) }
            }
        }
    }
}
