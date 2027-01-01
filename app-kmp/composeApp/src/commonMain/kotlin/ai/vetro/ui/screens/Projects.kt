package ai.vetro.ui.screens

import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.ChatProject
import ai.vetro.net.VetroHostClient
import ai.vetro.pickProjectFolder
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

@Composable
internal fun ProjectButton(
    project: ChatProject?, compact: Boolean, local: Boolean, click: () -> Unit,
    modifier: Modifier = Modifier, enabled: Boolean = true,
) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    val title = project?.name ?: if (en) "No project" else "Без проекта"
    val ink = if (project?.available == false) c.onDanger else c.textPrimary
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(14.dp)) {
        Row(Modifier.weight(1f, fill = false).vetroClickable(CircleShape, enabled = enabled, hoverColor = c.fillHover, onClick = click)
            .height(if (compact) 46.dp else 36.dp).padding(horizontal = 12.dp),
            horizontalArrangement = spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(MindIcons.Folder, null, Modifier.size(18.dp), tint = ink)
            AnimatedContent(title, modifier = Modifier.weight(1f, fill = false), label = "project") { text ->
                Text(text, color = ink, fontSize = if (compact) 14.sp else 13.sp, fontWeight = FontWeight.Medium,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Icon(MindIcons.Down, null, Modifier.size(13.dp), tint = c.textSecondary)
        }
        if (!compact) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(6.dp)) {
                Icon(Icons.Outlined.Computer, null, Modifier.size(16.dp), tint = c.textSecondary)
                Text(if (local) { if (en) "Local" else "Локально" } else { if (en) "Host" else "На хосте" },
                    color = c.textSecondary, fontSize = 13.sp)
            }
            project?.branch?.let { branch ->
                Row(Modifier.widthIn(max = 150.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = spacedBy(6.dp)) {
                    Icon(MindIcons.Branch, null, Modifier.size(16.dp), tint = c.textSecondary)
                    Text(branch, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
internal fun ProjectSheet(
    client: VetroHostClient, local: Boolean, projects: List<ChatProject>, selected: String?,
    refresh: (List<ChatProject>) -> Unit, choose: (ChatProject?) -> Unit, close: () -> Unit,
) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    val createLabel = if (en) "New project" else "Новый проект"
    var creating by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("") }
    var attach by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(client) {
        runCatching { client.listProjects() }.onSuccess { if (!creating) refresh(it) }
            .onFailure { error = it.message }
    }
    CollectionSheet(if (creating) createLabel else if (en) "Projects" else "Проекты", close) {
        val dismiss = LocalSheetDismiss.current
        fun pick(p: ChatProject?) { choose(p); dismiss() }
        fun save() {
            if (busy) return
            val path = attach
            busy = true
            error = null
            scope.launch {
                try {
                    val added = if (path != null) client.attachProject(path) else client.createProject(name.trim())
                    refresh(listOf(added) + projects.filterNot { it.id == added.id })
                    pick(added)
                } catch (e: Exception) {
                    error = e.message
                } finally { busy = false }
            }
        }
        @Composable fun entry(icon: ImageVector, title: String, detail: String? = null, checked: Boolean = false,
                              enabled: Boolean = true, action: () -> Unit) {
            val shape = RoundedCornerShape(18.dp)
            Row(Modifier.fillMaxWidth().cardFill(shape, if (checked) c.accentSoft else c.card)
                .vetroClickable(shape, enabled = enabled, hoverColor = c.fillHover, onClick = action)
                .heightIn(min = 50.dp).padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
                Icon(icon, null, Modifier.size(21.dp), tint = if (checked) c.accentText else c.textPrimary)
                Column(Modifier.weight(1f)) {
                    Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    detail?.let { Text(it, fontSize = 12.sp, color = if (enabled) c.textSecondary else c.onDanger,
                        maxLines = 2, overflow = TextOverflow.Ellipsis) }
                }
                if (checked) Icon(MindIcons.Check, null, Modifier.size(17.dp), tint = c.accentText)
            }
        }
        Column(Modifier.fillMaxWidth().animateContentSize(), verticalArrangement = spacedBy(8.dp)) {
            if (!creating) {
                entry(MindIcons.Add, createLabel) { creating = true; error = null }
                projects.forEach { p ->
                    val path = if (local) p.path else {
                        val parts = p.path.replace('\\', '/').split('/').filter { it.isNotEmpty() }
                        if (parts.size > 2) "…/" + parts.takeLast(2).joinToString("/") else p.path
                    }
                    val detail = if (p.available) path else (if (en) "Unavailable · " else "Недоступна · ") + path
                    entry(MindIcons.Folder, p.name, detail, selected == p.id, p.available) { pick(p) }
                }
                entry(MindIcons.File, if (en) "No project" else "Без проекта", checked = selected == null) { pick(null) }
                Text(if (en) "Switching projects opens a new chat. Enable Agent in the + menu to work with shared project files."
                    else "При смене проекта откроется новый чат. Для работы с общими файлами проекта включите «Агент» в меню «+».",
                    Modifier.padding(8.dp), color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
            } else {
                if (attach == null) {
                    if (local) entry(MindIcons.Folder, if (en) "Open existing folder" else "Выбрать папку на компьютере") {
                        runCatching { pickProjectFolder() }.onSuccess { attach = it }.onFailure { error = it.message }
                    }
                    Text(if (en) "Create a folder on the host" else "Создать папку на хосте",
                        Modifier.padding(top = 10.dp), fontSize = 14.sp, color = c.textSecondary)
                    SpringyOutlinedField(name, { name = it; error = null }, Modifier.fillMaxWidth(), singleLine = true,
                        placeholder = { Text(if (en) "Project name" else "Название проекта") })
                } else {
                    entry(MindIcons.Folder, attach.orEmpty(), if (en) "Change folder" else "Изменить выбор") { attach = null }
                    Text(if (en) "The agent and paired devices will have access to files in this directory."
                        else "Агент и подключённые устройства получат доступ к файлам в этой папке.",
                        fontSize = 14.sp, color = c.textSecondary)
                }
                Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = spacedBy(8.dp, Alignment.End)) {
                    VetroSecondaryButton(if (en) "Back" else "Назад", { creating = false; attach = null; error = null }, enabled = !busy)
                    VetroPrimaryButton(if (attach != null) { if (en) "Add" else "Добавить" } else if (en) "Create" else "Создать",
                        ::save, enabled = !busy && (attach != null || name.isNotBlank()))
                }
            }
            error?.let { Text(it, color = c.onDanger, fontSize = 13.sp) }
        }
    }
}
