package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import ai.vetro.ui.motion.MotionTextButton
import androidx.compose.foundation.layout.RowScope
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.PendingAttachment
import ai.vetro.PendingQuote
import ai.vetro.composeOutgoingMessage
import ai.vetro.formatFileSize
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import ai.vetro.ui.design.CircularProgressIndicator
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Job
import kotlinx.coroutines.joinAll

/** A message sent while its files are still uploading: it is on screen, greyed, and leaves when they arrive. */
internal class WaitingMessage(
    val chatId: String?,
    val projectId: String?,
    val text: String,
    val quote: PendingQuote?,
    val files: List<PendingAttachment>,
) {
    /** The wait itself. Cancelling it leaves the uploads running. */
    var job: Job? = null

    /** True once every file has arrived, false if one of them did not. */
    suspend fun uploaded(): Boolean {
        files.mapNotNull { it.job }.joinAll()
        return files.all { it.isReady }
    }

    fun outgoing(): String = composeOutgoingMessage(text, files, quote)

    /** The message goes back into the composer, in front of whatever was typed since. */
    fun giveBack(draft: ChatDraft) {
        draft.text.value = listOf(text, draft.text.value).filter { it.isNotBlank() }.joinToString("\n")
        if (draft.quote.value == null) draft.quote.value = quote
        draft.files.addAll(0, files)
    }
}

@Composable
internal fun WaitingBubble(message: WaitingMessage, en: Boolean, cancel: () -> Unit) {
    val colors = LocalVetroColors.current
    Column(
        Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.End,
        verticalArrangement = spacedBy(6.dp),
    ) {
        Column(Modifier.alpha(if (isNext) .75f else .5f), horizontalAlignment = Alignment.End, verticalArrangement = spacedBy(6.dp)) {
            message.files.forEach { file ->
                val shape = RoundedCornerShape(16.dp)
                val photo = file.thumbnail
                if (photo != null) {
                    Image(photo, file.name, Modifier.size(132.dp).clip(shape), contentScale = ContentScale.Crop)
                } else {
                    Text(
                        file.name + " · " + formatFileSize(file.size, en),
                        modifier = Modifier.widthIn(max = 280.dp).clip(shape).background(colors.fillHover)
                            .padding(horizontal = 14.dp, vertical = 10.dp),
                        color = colors.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (message.text.isNotBlank()) VetroUserBubble(text = message.text, en = en, actions = false)
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(8.dp)) {
            CircularProgressIndicator(Modifier.size(13.dp), color = colors.textMuted, strokeWidth = 1.5.dp)
            Text(if (en) "Uploading the file" else "Загружаю файл", color = colors.textMuted, fontSize = 12.sp)
            val label: @Composable RowScope.() -> Unit = { Text(if (en) "Cancel" else "Отменить", color = colors.accentText, fontSize = 12.sp) }
            if (isNext) MotionTextButton(cancel, content = label) else TextButton(cancel, content = label)
        }
    }
}
