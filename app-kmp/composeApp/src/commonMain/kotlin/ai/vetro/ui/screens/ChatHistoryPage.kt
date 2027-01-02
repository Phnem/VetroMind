package ai.vetro.ui.screens

import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import ai.vetro.ui.design.card
import ai.vetro.ui.design.isNext
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.spring
import ai.vetro.ui.design.step
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.NavSection
import ai.vetro.PageBack
import ai.vetro.model.AgentRunBrief
import ai.vetro.model.ChatSession
import ai.vetro.model.HistoryBranch
import ai.vetro.model.PIPELINE_ROUTE
import ai.vetro.model.PipelineRecord
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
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
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Extension
import androidx.compose.ui.graphics.vector.ImageVector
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

internal data class HistoryRow(
    val chat: ChatSession,
    val branch: HistoryBranch? = null,
    // At each level, continue the vertical line if another sibling follows.
    val rails: List<Boolean> = emptyList(),
)

// Only the root chats participate in sorting. Traverse children in creation order.
internal fun historyRows(chats: List<ChatSession>): List<HistoryRow> = buildList {
    for (chat in chats) {
        add(HistoryRow(chat))
        if (chat.branches.isEmpty()) continue
        val children = chat.branches.groupBy { it.parent }
        val stack = ArrayDeque<HistoryRow>()
        fun push(parent: String?, rails: List<Boolean>) {
            val group = children[parent].orEmpty()
            for (i in group.indices.reversed()) {
                stack.addLast(HistoryRow(chat, group[i], rails.takeLast(3) + (i < group.lastIndex)))
            }
        }
        push(null, emptyList())
        while (stack.isNotEmpty()) {
            val row = stack.removeLast()
            add(row)
            push(row.branch!!.id, row.rails)
        }
    }
}

@Composable
private fun Modifier.branchLines(rails: List<Boolean>, ink: Color): Modifier {
    if (rails.isEmpty()) return this
    val step = 22.dp.step()
    val shift = if (isNext) 8.dp else 0.dp
    return drawBehind {
        val width = 1.5.dp.toPx()
        val y = size.height / 2f
        val radius = 7.dp.toPx()
        rails.forEachIndexed { level, continues ->
            val x = (level + .5f) * step.toPx() + shift.toPx()
            if (continues) drawLine(ink, Offset(x, 0f), Offset(x, size.height), width)
            if (level == rails.lastIndex) {
                val elbow = Path().apply {
                    moveTo(x, 0f)
                    lineTo(x, y - radius)
                    quadraticTo(x, y, x + radius, y)
                    lineTo(x + 12.dp.toPx(), y)
                }
                drawPath(elbow, ink, style = Stroke(width, cap = StrokeCap.Round))
            }
        }
    }.padding(start = step * rails.size)
}

internal fun filteredChats(chats: List<ChatSession>, query: String, pinned: Boolean, projectMatches: Set<String> = emptySet()): List<ChatSession> =
    chats.filter { (!pinned || it.pinned) && (it.projectId in projectMatches || it.title.contains(query.trim(), ignoreCase = true) ||
        it.branches.any { branch -> branch.title.contains(query.trim(), true) }) }
        .sortedByDescending { it.pinned }

@Composable
internal fun ChatHistoryPage(
    chats: List<ChatSession>, selected: String?, runs: List<AgentRunBrief>, close: () -> Unit,
    select: (String) -> Unit, create: () -> Unit, settings: () -> Unit,
    pin: (ChatSession) -> Unit, delete: (String) -> Unit, visible: Boolean = true,
    projects: List<ChatProject> = emptyList(), newInProject: (String) -> Unit = {},
    desktop: Boolean = false, activeProject: String? = null,
    openMcp: (() -> Unit)? = null,
    selectedBranch: String? = null, selectBranch: (ChatSession, String?) -> Unit = { chat, _ -> select(chat.id) },
    openCloud: (() -> Unit)? = null, openPipelines: (() -> Unit)? = null,
    pipelines: List<PipelineRecord> = emptyList(), openPipeline: (String) -> Unit = {}, activePipeline: String? = null,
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
    // A saved pipeline's chats are reached through its own entry, not listed among the others.
    val routes = remember(pipelines) { pipelines.map { PIPELINE_ROUTE + it.id }.toSet() }
    val shelf = remember(pipelines, query, pinned) {
        if (pinned) emptyList() else pipelines.filter { it.name.contains(query.trim(), ignoreCase = true) }
    }
    val rows = remember(chats, projects, routes, query, pinned) {
        val matches = projects.filter { it.name.contains(query.trim(), ignoreCase = true) }.map { it.id }.toSet()
        filteredChats(chats.filterNot { it.modelId in routes }, query, pinned, matches)
    }
    val groups = remember(rows) { rows.groupBy { it.projectId } }
    val folders = projects.filter { p -> groups.containsKey(p.id) || (!pinned && p.name.contains(query.trim(), true)) }
    val search = if (en) "Search chats" else "Поиск по чатам"
    val next = isNext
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
    // In the new design a row that can be pressed is a pill that reaches past its text by 16 dp on both sides.
    val aside = if (next) Modifier.padding(horizontal = 8.dp) else Modifier
    val inset = if (next) 16.dp else 10.dp
    HistorySurface(desktop) {
        Column(Modifier.fillMaxSize().padding(horizontal = if (next) 8.dp else 16.dp)) {
            Row(aside.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = spacedBy(6.dp)) {
                // The narrow drawer of the new design has no room for the long title beside its buttons.
                Text(if (desktop && next) strings.navChat else if (en) "Chat history" else "История чатов", color = c.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 22.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 6.dp))
                if (desktop && openMcp != null) VetroSecondaryButton("MCP", openMcp, height = 42.dp)
                VetroIconAction(MindIcons.Search, search, { if (searching) resetSearch() else searching = true },
                    Modifier.background(if (searching) c.accentSoft else c.card, CircleShape), size = 44.dp, shape = CircleShape)
                VetroIconAction(MindIcons.Close, closeText, close, Modifier.background(c.card, CircleShape), size = 44.dp, shape = CircleShape)
            }
            AnimatedVisibility(searching, aside,
                if (next) expandVertically(MotionTokens.present()) + fadeIn(MotionTokens.easeEnter()) else fadeIn() + expandVertically(),
                if (next) shrinkVertically(MotionTokens.retire()) + fadeOut(MotionTokens.easeExit()) else fadeOut() + shrinkVertically()) {
                SpringyOutlinedField(query, { query = it }, Modifier.fillMaxWidth().padding(top = 12.dp),
                    placeholder = { Text(search) }, singleLine = true)
            }
            // The phone's way into what has no tab in the dock. The desktop rail already lists these sections.
            if (!desktop && !searching) Column(Modifier.fillMaxWidth().padding(top = 10.dp)) {
                openCloud?.let { HistoryShortcut(NavSection.Cloud.icon, "Cloud GPU", it) }
                openPipelines?.let { HistoryShortcut(NavSection.Pipelines.icon, strings.navPipelines, it) }
                openMcp?.let { HistoryShortcut(Icons.Outlined.Extension, "MCP", it) }
            }
            Row(aside.fillMaxWidth().padding(start = 6.dp, top = 12.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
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
                if (rows.isEmpty() && folders.isEmpty() && shelf.isEmpty()) item {
                    Text(if (chats.isEmpty()) strings.noChatsYet else if (en) "No matching chats" else "Чатов не найдено",
                        Modifier.padding(if (next) 16.dp else 12.dp), color = c.textMuted)
                }
                fun LazyListScope.chatRows(list: List<ChatSession>, nested: Boolean) {
                    items(historyRows(list), key = { row -> row.branch?.let { "branch:" + it.id } ?: row.chat.id }) { row ->
                        val chat = row.chat
                        val branch = row.branch
                        val current = chat.id == selected && selectedBranch == branch?.id
                        val active = runs.firstOrNull { it.chatId == chat.id }
                        val shape = RoundedCornerShape(23.dp)
                        Row(Modifier.animateItem().fillMaxWidth().padding(start = if (nested) 28.dp else 0.dp)
                            .branchLines(row.rails, c.textSecondary.copy(alpha = .5f))
                            .heightIn(min = if (branch == null) 48.dp else 44.dp)
                            .background(if (current) c.fillSelected else Color.Transparent, shape)
                            .vetroClickable(shape = shape, enabled = active == null || branch == null || current, onClick = {
                                if (chat.branches.isEmpty() || current || active != null) select(chat.id)
                                else selectBranch(chat, branch?.id)
                            })
                            .padding(start = inset, top = 5.dp, end = if (next) 8.dp else 0.dp, bottom = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text((branch?.title ?: chat.title).ifBlank { strings.newChat },
                                    color = if (current || branch == null) c.textPrimary else c.textSecondary,
                                    fontSize = if (branch == null) 15.sp else 14.sp,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                                    fontWeight = if (current) FontWeight.SemiBold else FontWeight.Normal)
                                if (active != null && (current || chat.id != selected && branch == null)) Text(if (active.waiting) {
                                    if (en) "Needs you" else "Ждёт ответа"
                                } else if (en) "Working" else "Работает", color = c.accentText, fontSize = 12.sp)
                            }
                            if (branch == null && (managing || chat.pinned)) VetroIconAction(Icons.Outlined.PushPin, if (chat.pinned) {
                                if (en) "Unpin" else "Открепить"
                            } else if (en) "Pin" else "Закрепить", { pin(chat) },
                                tint = if (chat.pinned) c.accentText else c.textMuted.copy(alpha = if (next) 1f else .45f), size = 42.dp, iconSize = 17.dp)
                            if (branch == null && managing) VetroIconAction(MindIcons.Trash, strings.deleteChat, { deleting = chat },
                                tint = c.textMuted, size = 42.dp, iconSize = 17.dp)
                        }
                    }
                }
                if (shelf.isNotEmpty()) {
                    val expanded = collapsed[PIPELINE_ROUTE] != true
                    item(PIPELINE_ROUTE) {
                        val angle by animateFloatAsState(if (expanded) 90f else 0f, if (next) MotionTokens.glide() else spring(), label = "pipelinesArrow")
                        Row(Modifier.fillMaxWidth().animateItem().vetroClickable(CircleShape, hoverColor = c.fillHover) {
                            collapsed[PIPELINE_ROUTE] = expanded
                        }.heightIn(min = 48.dp).padding(horizontal = inset),
                            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
                            Icon(NavSection.Pipelines.icon, null, Modifier.size(20.dp), tint = c.textPrimary)
                            Text(if (en) "My pipelines" else "Мои пайплайны", color = c.textPrimary, fontSize = 16.sp,
                                fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                            Icon(MindIcons.Right, null, Modifier.size(16.dp).rotate(angle), tint = c.textSecondary)
                        }
                    }
                    if (expanded) items(shelf, key = { PIPELINE_ROUTE + it.id }) { pipeline ->
                        val chat = chats.filter { it.modelId == PIPELINE_ROUTE + pipeline.id }.maxByOrNull { it.updatedAtMs }
                        val current = activePipeline == pipeline.id
                        val active = chat?.let { found -> runs.firstOrNull { it.chatId == found.id } }
                        val shape = RoundedCornerShape(23.dp)
                        Row(Modifier.animateItem().fillMaxWidth().padding(start = 28.dp).heightIn(min = 48.dp)
                            .background(if (current) c.fillSelected else Color.Transparent, shape)
                            .vetroClickable(shape = shape, onClick = { openPipeline(pipeline.id) })
                            .padding(start = inset, top = 5.dp, end = if (next) 8.dp else 0.dp, bottom = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(pipeline.name, color = c.textPrimary, fontSize = 15.sp, maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    fontWeight = if (current) FontWeight.SemiBold else FontWeight.Normal)
                                if (active != null) Text(if (active.waiting) {
                                    if (en) "Needs you" else "Ждёт ответа"
                                } else if (en) "Working" else "Работает", color = c.accentText, fontSize = 12.sp)
                            }
                            if (managing && chat != null) VetroIconAction(MindIcons.Trash, strings.deleteChat, { deleting = chat },
                                tint = c.textMuted, size = 42.dp, iconSize = 17.dp)
                        }
                    }
                }
                folders.forEach { project ->
                    val expanded = collapsed[project.id] != true
                    val children = groups[project.id].orEmpty()
                    item("folder:" + project.id) {
                        val angle by animateFloatAsState(if (expanded) 90f else 0f, if (next) MotionTokens.glide() else spring(), label = "folderArrow")
                        val ink = if (activeProject == project.id) c.accentText else c.textPrimary
                        Row(Modifier.fillMaxWidth().animateItem().padding(end = if (next) 8.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
                            Row(Modifier.weight(1f).vetroClickable(CircleShape, hoverColor = c.fillHover) {
                                collapsed[project.id] = expanded
                            }.heightIn(min = 48.dp).padding(horizontal = inset),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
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
                if (loose.isNotEmpty() && (folders.isNotEmpty() || shelf.isNotEmpty())) item("other") {
                    Text(if (en) "Other chats" else "Другие чаты", Modifier.padding(start = if (next) 16.dp else 8.dp, top = 14.dp, bottom = 6.dp),
                        color = c.textSecondary, fontSize = 14.sp)
                }
                chatRows(loose, false)
            }
            Row(aside.fillMaxWidth().navigationBarsPadding().padding(vertical = 14.dp),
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
private fun HistoryShortcut(icon: ImageVector, label: String, open: () -> Unit) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().vetroClickable(CircleShape, hoverColor = c.fillHover, onClick = open)
        .heightIn(min = 48.dp).padding(horizontal = if (isNext) 16.dp else 10.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
        Icon(icon, null, Modifier.size(21.dp), tint = c.textSecondary)
        Text(label, color = c.textPrimary, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun HistorySurface(desktop: Boolean, content: @Composable () -> Unit) {
    if (!desktop) VetroAtmosphericCanvas(Modifier.fillMaxSize()) { Box(Modifier.fillMaxSize().safeDrawingPadding()) { content() } }
    else {
        val shape = RoundedCornerShape(26.dp)
        Box(Modifier.fillMaxSize().card(shape, if (isNext) LocalVetroColors.current.card else if (LocalVetroColors.current.isDark) Color(0xFF1B2028) else Color.White.copy(.80f))) { content() }
    }
}
