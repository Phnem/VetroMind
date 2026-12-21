package ai.vetro.ui.screens

import ai.vetro.PageBack
import ai.vetro.model.AgentRunBrief
import ai.vetro.model.ChatSession
import ai.vetro.model.ChatProject
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.lazy.LazyListScope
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
    projects: List<ChatProject> = emptyList(), newInProject: (String) -> Unit = {},
    desktop: Boolean = false, activeProject: String? = null,
) {
    val c = LocalVetroColors.current
    val strings = vetroStrings()
    val en = strings.langCode == "en"
    var managing by remember { mutableStateOf(false) }
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var pinned by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<ChatSession?>(null) }
    val collapsed = remember(query, pinned) { mutableStateMapOf<String, Boolean>() }
    val rows = remember(chats, projects, query, pinned) {
        val matches = projects.filter { it.name.contains(query.trim(), ignoreCase = true) }.map { it.id }.toSet()
        chats.filter { (!pinned || it.pinned) && (it.title.contains(query.trim(), true) || it.projectId in matches) }
            .sortedByDescending { it.pinned }
    }
    val groups = remember(rows) { rows.groupBy { it.projectId } }
    val folders = projects.filter { p -> groups.containsKey(p.id) || (!pinned && p.name.contains(query.trim(), true)) }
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
    HistorySurface(desktop) {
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
                Text(when {
                    pinned -> if (en) "Pinned" else "Закреплённые"
                    folders.isNotEmpty() -> if (en) "Projects" else "Проекты"
                    else -> if (en) "All" else "Все"
                },
                    color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                VetroIconAction(MindIcons.Edit, if (en) "Manage chats" else "Управление чатами",
                    { managing = !managing }, tint = if (managing) c.accentText else c.textSecondary, size = 44.dp, shape = CircleShape)
                VetroIconAction(Icons.Outlined.PushPin, if (en) "Filter pinned" else "Только закреплённые",
                    { pinned = !pinned }, tint = if (pinned) c.accentText else c.textSecondary, size = 44.dp, shape = CircleShape)
            }
            LazyColumn(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(bottom = 12.dp)) {
                if (rows.isEmpty() && folders.isEmpty()) item {
                    Text(if (chats.isEmpty()) strings.noChatsYet else if (en) "No matching chats" else "Чатов не найдено",
                        Modifier.padding(12.dp), color = c.textMuted)
                }
                fun LazyListScope.chatRows(list: List<ChatSession>, nested: Boolean) {
                    items(list, key = { it.id }) { chat ->
                        val active = runs.firstOrNull { it.chatId == chat.id }
                        val shape = RoundedCornerShape(23.dp)
                        Row(Modifier.animateItem().fillMaxWidth().padding(start = if (nested) 28.dp else 0.dp).heightIn(min = 48.dp)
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
                folders.forEach { project ->
                    val expanded = collapsed[project.id] != true
                    val children = groups[project.id].orEmpty()
                    item("folder:" + project.id) {
                        val angle by animateFloatAsState(if (expanded) 90f else 0f, label = "folderArrow")
                        val ink = if (activeProject == project.id) c.accentText else c.textPrimary
                        Row(Modifier.fillMaxWidth().animateItem(), verticalAlignment = Alignment.CenterVertically) {
                            Row(Modifier.weight(1f).vetroClickable(CircleShape, hoverColor = c.fillHover) {
                                collapsed[project.id] = expanded
                            }.heightIn(min = 48.dp).padding(horizontal = 10.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                Icon(MindIcons.Folder, null, Modifier.size(20.dp), tint = ink)
                                Text(project.name, color = ink, fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                                Icon(MindIcons.Right, null, Modifier.size(16.dp).rotate(angle), tint = c.textSecondary)
                            }
                            VetroIconAction(MindIcons.Edit, strings.newChat + " · " + project.name,
                                { newInProject(project.id) }, size = 42.dp, iconSize = 18.dp, tint = c.textSecondary,
                                enabled = project.available)
                        }
                    }
                    if (expanded) chatRows(children, true)
                }
                // Older hosts and temporarily unavailable catalog entries must not hide chats.
                val loose = rows.filter { chat -> projects.none { it.id == chat.projectId } }
                if (loose.isNotEmpty() && folders.isNotEmpty()) item("other") {
                    Text(if (en) "Other chats" else "Другие чаты", Modifier.padding(start = 8.dp, top = 14.dp, bottom = 6.dp),
                        color = c.textSecondary, fontSize = 14.sp)
                }
                chatRows(loose, false)
            }
            Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(vertical = 14.dp),
                horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                if (!desktop) VetroIconAction(MindIcons.Tune, strings.settingsTitle, settings, Modifier.background(c.card, CircleShape),
                    size = 50.dp, iconSize = 23.dp, shape = CircleShape)
                VetroPrimaryButton(strings.newChat, create, modifier = if (desktop) Modifier.fillMaxWidth() else Modifier, height = 50.dp, icon = MindIcons.Edit)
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

@Composable
private fun HistorySurface(desktop: Boolean, content: @Composable () -> Unit) {
    if (!desktop) VetroAtmosphericCanvas(Modifier.fillMaxSize()) { content() }
    else Box(Modifier.fillMaxSize().clip(RoundedCornerShape(26.dp))
        .background(if (LocalVetroColors.current.isDark) Color(0xFF1B2028) else Color.White.copy(.80f))) { content() }
}
