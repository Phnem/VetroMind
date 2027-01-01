package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.*
import ai.vetro.ui.components.*
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import java.text.DateFormat
import java.util.Date

@Composable
internal fun OfflineHistoryPage(
    cache: HistoryCache, en: Boolean, connecting: Boolean, initialChat: String?,
    onSelect: (String?) -> Unit, reconnect: () -> Unit, reset: () -> Unit,
) {
    var confirmReset by remember { mutableStateOf(false) }
    val initial = remember(cache) { initialChat }
    var query by remember { mutableStateOf("") }
    var selected by remember { mutableStateOf<SavedMatch?>(null) }
    var error by remember { mutableStateOf(false) }
    val data by produceState<SavedHistory?>(null, cache) {
        try {
            val saved = withContext(Dispatchers.IO) { cache.read() }
            value = saved
            initial?.let { id -> selected = saved.chats.firstOrNull { it.id == id }?.let { SavedMatch(it, null) } }
        }
        catch (e: CancellationException) { throw e }
        catch (_: Exception) { error = true }
    }
    val results by produceState(emptyList<SavedMatch>(), query, data) {
        val term = query
        val history = data ?: return@produceState
        if (term.isNotEmpty()) delay(130)
        value = withContext(Dispatchers.Default) { history.find(term) }
    }
    val back = { selected = null; onSelect(null) }
    PageBack(selected != null, back)
    if (confirmReset) VetroAlertDialog(
        onDismissRequest = { confirmReset = false },
        title = { Text(if (en) "Change host?" else "Сменить компьютер?") },
        text = { Text(if (en) "This removes the offline copy on this device. Chats on the PC are kept."
            else "С телефона будет удалена офлайн-копия. На ПК чаты сохранятся.") },
        confirmButton = { VetroPrimaryButton(if (en) "Change" else "Сменить", reset) },
        dismissButton = { VetroSecondaryButton(if (en) "Cancel" else "Отмена", { confirmReset = false }) },
    )
    val colors = LocalVetroColors.current
    val listState = rememberLazyListState()
    val shape = RoundedCornerShape(22.dp)
    VetroAtmosphericCanvas {
        Box(Modifier.fillMaxSize().safeDrawingPadding().imePadding()) {
        Column(Modifier.fillMaxSize().padding(horizontal = 18.dp),
            verticalArrangement = spacedBy(12.dp)) {
            Row(Modifier.padding(top = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                if (selected != null) {
                    if (isNext) Orb(MindIcons.Left, if (en) "Back" else "Назад", onClick = back) else VetroSecondaryButton(if (en) "Back" else "Назад", back)
                    Spacer(Modifier.width(if (isNext) 16.dp else 12.dp))
                }
                Text(selected?.chat?.title ?: if (en) "Chat history" else "История чатов",
                    Modifier.weight(1f), color = colors.textPrimary, fontSize = 21.sp,
                    fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (selected == null) VetroSecondaryButton(if (en) "Change PC" else "Сменить ПК", { confirmReset = true })
            }
            val history = data
            if (history == null || history.chats.isEmpty()) {
                val label = when {
                    error -> if (en) "Unable to open saved chats" else "Не удалось открыть сохранённые чаты"
                    history == null -> if (en) "Opening…" else "Открываем…"
                    else -> if (en) "Connect to your PC to sync chats" else "Подключитесь к ПК для первой синхронизации"
                }
                Box(Modifier.fillMaxSize().padding(bottom = 90.dp), contentAlignment = Alignment.Center) {
                    Text(label, color = colors.textMuted)
                }
                return@Column
            }
            val saved = DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(history.date))
            Text(if (en) "Read only · Saved $saved" else "Только чтение · Сохранено $saved", color = colors.textMuted, fontSize = 13.sp)
            val current = selected
            if (current == null) {
                SpringyOutlinedField(query, { query = it }, Modifier.fillMaxWidth(), singleLine = true,
                    placeholder = { Text(if (en) "Search chats and messages" else "Поиск по чатам и сообщениям") })
                LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 98.dp), state = listState, verticalArrangement = spacedBy(8.dp)) {
                    if (results.isEmpty()) item { Text(if (en) "No matches" else "Ничего не найдено", color = colors.textMuted) }
                    items(results) { hit ->
                        Column(Modifier.fillMaxWidth().cardFill(shape, colors.card)
                            .vetroClickable(shape) { selected = hit; onSelect(hit.chat.id) }.padding(16.dp)) {
                            hit.chat.project?.let { Text(it, color = colors.accentText, fontSize = 12.sp) }
                            Text(hit.chat.title, color = colors.textPrimary, fontWeight = FontWeight.Medium,
                                maxLines = 2, overflow = TextOverflow.Ellipsis)
                            hit.turn?.let {
                                val start = (it.text.indexOf(query.trim(), ignoreCase = true) - 34).coerceAtLeast(0)
                                Text((if (start > 0) "…" else "") + it.text.drop(start).take(210), color = colors.textMuted,
                                    maxLines = 3, fontSize = 14.sp, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            } else {
                val turns = remember(current) { current.chat.path(current.turn?.id) }
                val state = rememberLazyListState(turns.indexOf(current.turn).coerceAtLeast(0))
                LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 98.dp), state = state, verticalArrangement = spacedBy(14.dp)) {
                    items(turns, key = { it.id }) { turn ->
                        Column(Modifier.fillMaxWidth().cardFill(shape, if (current.turn == turn) colors.accentSoft else colors.card).padding(16.dp)) {
                            Text(if (turn.role == "user") (if (en) "You" else "Вы") else "Vetro Mind",
                                color = colors.textMuted, fontSize = 12.sp)
                            SelectionContainer { Text(turn.text, color = colors.textPrimary, lineHeight = 22.sp) }
                        }
                    }
                }
            }
        }
        Row(Modifier.align(Alignment.BottomCenter).padding(bottom = 16.dp)
            .cardFill(CircleShape, colors.surfaceElevated.copy(alpha = .97f)).padding(6.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Text(if (en) "Offline" else "Офлайн", color = colors.textMuted, fontSize = 14.sp,
                modifier = Modifier.padding(horizontal = 18.dp))
            VetroPrimaryButton(if (connecting) (if (en) "Connecting…" else "Подключение…")
                else if (en) "Connect" else "Подключить", reconnect, enabled = !connecting)
        }
        }
    }
}
