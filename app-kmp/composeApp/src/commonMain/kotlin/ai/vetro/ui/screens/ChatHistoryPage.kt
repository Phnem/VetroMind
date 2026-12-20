package ai.vetro.ui.screens

import ai.vetro.PageBack
import ai.vetro.model.AgentRunBrief
import ai.vetro.model.ChatSession
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal fun filteredChats(chats: List<ChatSession>, query: String, pinned: Boolean): List<ChatSession> =
    chats.filter { (!pinned || it.pinned) && it.title.contains(query.trim(), ignoreCase = true) }
        .sortedByDescending { it.pinned }

@Composable
internal fun ChatHistoryPage(
    chats: List<ChatSession>, selected: String?, runs: List<AgentRunBrief>, close: () -> Unit,
    select: (String) -> Unit, create: () -> Unit, settings: () -> Unit,
    pin: (ChatSession) -> Unit, delete: (String) -> Unit, visible: Boolean = true,
) {
    val c = LocalVetroColors.current
    val strings = vetroStrings()
    val en = strings.langCode == "en"
    var managing by remember { mutableStateOf(false) }
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var pinned by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<ChatSession?>(null) }
    val rows = remember(chats, query, pinned) { filteredChats(chats, query, pinned) }
    val search = if (en) "Search chats" else "Поиск по чатам"
    val closeText = if (en) "Close" else "Закрыть"
    val focus = LocalFocusManager.current
    val resetSearch = { searching = false; query = ""; focus.clearFocus() }
    LaunchedEffect(visible) {
        if (!visible) {
            searching = false
            query = ""
            managing = false
        }
    }
    PageBack(visible && managing) { managing = false }
    PageBack(visible && searching, resetSearch)
    VetroAtmosphericCanvas(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
            Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(if (en) "Chat history" else "История чатов", color = c.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 22.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 6.dp))
                VetroIconAction(MindIcons.Search, search, { if (searching) resetSearch() else searching = true },
                    Modifier.background(if (searching) c.accentSoft else c.card, CircleShape), size = 44.dp, shape = CircleShape)
                VetroIconAction(MindIcons.Close, closeText, close, Modifier.background(c.card, CircleShape), size = 44.dp, shape = CircleShape)
            }
            AnimatedVisibility(searching) {
                SpringyOutlinedField(query, { query = it }, Modifier.fillMaxWidth().padding(top = 12.dp),
                    placeholder = { Text(search) }, singleLine = true)
            }
            Row(Modifier.fillMaxWidth().padding(start = 6.dp, top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(if (pinned) { if (en) "Pinned" else "Закреплённые" } else if (en) "All" else "Все",
                    color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                VetroIconAction(MindIcons.Edit, if (en) "Manage chats" else "Управление чатами",
                    { managing = !managing }, tint = if (managing) c.accentText else c.textSecondary, size = 44.dp, shape = CircleShape)
                VetroIconAction(Icons.Outlined.PushPin, if (en) "Filter pinned" else "Только закреплённые",
                    { pinned = !pinned }, tint = if (pinned) c.accentText else c.textSecondary, size = 44.dp, shape = CircleShape)
            }
            LazyColumn(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(bottom = 12.dp)) {
                if (rows.isEmpty()) item {
                    Text(if (chats.isEmpty()) strings.noChatsYet else if (en) "No matching chats" else "Чатов не найдено",
                        Modifier.padding(12.dp), color = c.textMuted)
                }
                items(rows, key = { it.id }) { chat ->
                    val active = runs.firstOrNull { it.chatId == chat.id }
                    val shape = RoundedCornerShape(23.dp)
                    Row(Modifier.animateItem().fillMaxWidth().heightIn(min = 52.dp)
                        .background(if (chat.id == selected) c.fillSelected else Color.Transparent, shape)
                        .vetroClickable(shape = shape, onClick = { select(chat.id) })
                        .padding(start = 10.dp, top = 5.dp, bottom = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(chat.title.ifBlank { strings.newChat }, color = c.textPrimary, fontSize = 15.sp,
                                maxLines = 1, overflow = TextOverflow.Ellipsis,
                                fontWeight = if (chat.id == selected) FontWeight.SemiBold else FontWeight.Normal)
                            if (active != null) Text(if (active.waiting) {
                                if (en) "Needs you" else "Ждёт ответа"
                            } else if (en) "Working" else "Работает", color = c.accentText, fontSize = 12.sp)
                        }
                        if (managing || chat.pinned) VetroIconAction(Icons.Outlined.PushPin, if (chat.pinned) {
                            if (en) "Unpin" else "Открепить"
                        } else if (en) "Pin" else "Закрепить", { pin(chat) },
                            tint = if (chat.pinned) c.accentText else c.textMuted.copy(alpha = .45f), size = 42.dp, iconSize = 17.dp)
                        if (managing) VetroIconAction(MindIcons.Trash, strings.deleteChat, { deleting = chat },
                            tint = c.textMuted, size = 42.dp, iconSize = 17.dp)
                    }
                }
            }
            Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(vertical = 14.dp),
                horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                VetroIconAction(MindIcons.Tune, strings.settingsTitle, settings, Modifier.background(c.card, CircleShape),
                    size = 50.dp, iconSize = 23.dp, shape = CircleShape)
                VetroPrimaryButton(strings.newChat, create, height = 50.dp, icon = MindIcons.Edit)
            }
        }
    }
    deleting?.let { chat ->
        VetroAlertDialog(onDismissRequest = { deleting = null }, title = { Text(strings.deleteChat) },
            text = { Text(chat.title.ifBlank { strings.newChat }) },
            confirmButton = { VetroPrimaryButton(strings.delete, { deleting = null; delete(chat.id) }) },
            dismissButton = { VetroSecondaryButton(strings.cancel, { deleting = null }) })
    }
}
