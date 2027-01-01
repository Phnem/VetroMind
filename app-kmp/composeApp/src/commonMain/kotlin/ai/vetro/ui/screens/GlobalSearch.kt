package ai.vetro.ui.screens

import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.NavSection
import ai.vetro.model.ChatProject
import ai.vetro.model.ChatSession
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import ai.vetro.model.HostSearchHit
import ai.vetro.plainMessage
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.SpringyOutlinedField
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.ChatBubbleOutline
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay

internal sealed interface SearchTarget {
    /** [messageId] and [needle] are set when the words were found inside a message: the chat opens there. */
    data class Chat(val id: String, val messageId: String? = null, val needle: String = "") : SearchTarget
    data class Setting(val page: Int) : SearchTarget
    data class Section(val section: NavSection) : SearchTarget
}

internal enum class HitSource { File, Chat, Message, Setting, Section }

internal data class SearchResult(
    val source: HitSource, val title: String, val detail: String, val target: SearchTarget,
)

/** One row of the settings index. `page` matches the page numbers in SettingsScreen. */
private class SettingEntry(val page: Int, val ru: String, val en: String, val keys: String)

private val settingsIndex = listOf(
    SettingEntry(1, "Тема оформления", "Theme", "тёмная светлая тема dark light оформление внешний вид"),
    SettingEntry(1, "Язык интерфейса", "Interface language", "русский english язык language"),
    SettingEntry(2, "Не беспокоить", "Do not disturb", "уведомления тишина dnd"),
    SettingEntry(2, "Автозапуск хоста", "Host autostart", "автозапуск запуск при старте демон host"),
    SettingEntry(2, "Доступ по LAN", "LAN access", "сеть lan wi-fi вайфай телефон удалённый доступ"),
    SettingEntry(2, "Лимит VRAM", "VRAM limit", "память видеопамять скорость производительность speed performance gpu"),
    SettingEntry(3, "QR-код подключения", "Pairing QR code", "qr сопряжение телефон подключить сканировать"),
    SettingEntry(3, "Сопряжённые устройства", "Paired devices", "устройства клиенты отозвать"),
    SettingEntry(3, "Диагностика сети", "Network diagnostics", "сеть диагностика relay маршрут"),
    SettingEntry(3, "Сменить роль устройства", "Change device role", "роль хост клиент сброс"),
    SettingEntry(4, "Локальный RAG", "Local RAG", "поиск по файлам индекс документы rag"),
    SettingEntry(4, "Graft: граф кода", "Graft code graph", "код граф graft"),
    SettingEntry(4, "Веб-поиск", "Web search", "интернет searxng поиск web"),
    SettingEntry(4, "MCP-серверы", "MCP servers", "mcp инструменты серверы"),
    SettingEntry(4, "KV-кэш", "KV cache", "кэш снимки контекст kv"),
    SettingEntry(4, "Голос и Whisper", "Voice and Whisper", "микрофон диктовка озвучивание tts whisper piper"),
    SettingEntry(7, "Ключ API для агента", "API key for an agent", "внешний агент ключ api харнесс harness управление claude codex интеграции agent"),
    SettingEntry(5, "Токен Hugging Face", "Hugging Face token", "ключ токен hf huggingface"),
    SettingEntry(5, "Ключ Vast.ai", "Vast.ai key", "ключ api vast облако gpu"),
    SettingEntry(5, "Ключ Runpod", "Runpod key", "ключ api runpod облако gpu"),
    SettingEntry(5, "Токен Google TPU", "Google TPU token", "ключ токен tpu gcp"),
    SettingEntry(5, "Токен Google Colab", "Google Colab token", "ключ токен colab"),
    SettingEntry(6, "Обновление приложения", "App update", "обновления версия github релиз"),
    SettingEntry(6, "Версии компонентов", "Component versions", "движки llama версии компоненты"),
)

@Composable
internal fun GlobalSearchSheet(
    chats: List<ChatSession>,
    search: suspend (String) -> List<HostSearchHit>,
    onOpen: (SearchTarget) -> Unit,
    onClose: () -> Unit,
    projects: List<ChatProject> = emptyList(),
) {
    val colors = LocalVetroColors.current
    val s = vetroStrings()
    val en = s.langCode == "en"
    var query by remember { mutableStateOf("") }
    var remote by remember { mutableStateOf<List<HostSearchHit>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    val needle = query.trim().lowercase()

    LaunchedEffect(needle) {
        remote = emptyList()
        if (needle.length < 2) { loading = false; return@LaunchedEffect }
        loading = true
        delay(250)
        remote = runCatching { search(needle) }.getOrDefault(emptyList())
        loading = false
    }

    val results = remember(needle, remote, chats, projects, en) {
        // A chat is named together with the folder it lies in.
        fun place(chatId: String, title: String): String {
            val folder = chats.firstOrNull { it.id == chatId }?.projectId
            return projects.firstOrNull { it.id == folder }?.let { "$title / ${it.name}" } ?: title
        }
        if (needle.length < 2) emptyList() else buildList {
            remote.filter { it.kind == "file" }.forEach {
                add(SearchResult(HitSource.File, it.title,
                    place(it.chatId, it.chatTitle) +
                        it.snippet.takeIf(String::isNotBlank)?.let { snippet -> " · " + plainMessage(snippet) }.orEmpty(),
                    SearchTarget.Chat(it.chatId, it.messageId, needle)))
            }
            chats.filter { it.title.lowercase().contains(needle) }.take(6).forEach {
                add(SearchResult(HitSource.Chat, place(it.id, it.title), "", SearchTarget.Chat(it.id)))
            }
            remote.filter { it.kind == "message" }.take(8).forEach {
                add(SearchResult(HitSource.Message, place(it.chatId, it.chatTitle), plainMessage(it.snippet),
                    SearchTarget.Chat(it.chatId, it.messageId, needle)))
            }
            settingsIndex.filter { (it.ru + " " + it.en + " " + it.keys).lowercase().contains(needle) }.take(8).forEach {
                add(SearchResult(HitSource.Setting, if (en) it.en else it.ru, "", SearchTarget.Setting(it.page)))
            }
            NavSection.entries.filter { it.title.lowercase().contains(needle) ||
                it.localizedTitleText(s.langCode).lowercase().contains(needle) }.forEach {
                add(SearchResult(HitSource.Section, it.localizedTitleText(s.langCode), "", SearchTarget.Section(it)))
            }
        }
    }

    CollectionSheet(if (en) "Search" else "Поиск", onClose) {
        SpringyOutlinedField(
            value = query, onValueChange = { query = it.take(120) }, modifier = Modifier.fillMaxWidth(),
            singleLine = true, shape = CircleShape,
            placeholder = { Text(if (en) "Chats, files, settings" else "Чаты, файлы, настройки", maxLines = 1) },
            leadingIcon = { Icon(MindIcons.Search, null) },
        )
        when {
            needle.length < 2 -> Text(
                if (en) "Type at least two characters. Search covers chats, attached files and settings."
                else "Введите от двух символов. Поиск идёт по чатам, прикреплённым файлам и настройкам.",
                color = colors.textMuted, fontSize = 13.sp, lineHeight = 18.sp)
            results.isEmpty() && !loading -> Text(if (en) "Nothing found" else "Ничего не найдено",
                color = colors.textMuted, fontSize = 14.sp)
            else -> Column(verticalArrangement = spacedBy(8.dp)) {
                results.forEach { result ->
                    ResultRow(result, needle, en) { onOpen(result.target); onClose() }
                }
                if (loading) Text(if (en) "Searching chats…" else "Ищу в чатах…", color = colors.textMuted, fontSize = 12.sp)
            }
        }
    }
}

private fun NavSection.localizedTitleText(lang: String): String = when (this) {
    NavSection.Chat -> if (lang == "en") "Chats" else "Чаты"
    NavSection.Models -> if (lang == "en") "Model store" else "Магазин моделей"
    NavSection.Pipelines -> "Pipelines"
    NavSection.System -> if (lang == "en") "System" else "Система"
    NavSection.Cloud -> "Cloud GPU"
    NavSection.Settings -> if (lang == "en") "Settings" else "Настройки"
}

/** The text with every occurrence of the looked for words in bold. */
private fun marked(text: String, needle: String, color: Color): AnnotatedString = buildAnnotatedString {
    append(text)
    if (needle.length < 2) return@buildAnnotatedString
    var at = text.indexOf(needle, ignoreCase = true)
    while (at >= 0) {
        addStyle(SpanStyle(fontWeight = FontWeight.Bold, color = color), at, at + needle.length)
        at = text.indexOf(needle, at + needle.length, ignoreCase = true)
    }
}

@Composable
private fun ResultRow(result: SearchResult, needle: String, en: Boolean, click: () -> Unit) {
    val c = LocalVetroColors.current
    val shape = RoundedCornerShape(22.dp)
    val icon: ImageVector = when (result.source) {
        HitSource.File -> Icons.Outlined.Description
        HitSource.Chat, HitSource.Message -> Icons.Outlined.ChatBubbleOutline
        HitSource.Setting -> MindIcons.Tune
        HitSource.Section -> (result.target as? SearchTarget.Section)?.section?.icon ?: MindIcons.Search
    }
    val label = when (result.source) {
        HitSource.File -> if (en) "Attached file" else "Прикреплённый файл"
        HitSource.Chat -> if (en) "Chat" else "Чат"
        HitSource.Message -> if (en) "Message" else "Сообщение"
        HitSource.Setting -> if (en) "Settings" else "Настройки"
        HitSource.Section -> if (en) "Section" else "Раздел"
    }
    Row(
        Modifier.fillMaxWidth().cardFill(shape, c.card).vetroClickable(shape = shape, onClick = click)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp),
    ) {
        Icon(icon, null, tint = c.textSecondary, modifier = Modifier.size(21.dp))
        Column(Modifier.weight(1f), verticalArrangement = spacedBy(3.dp)) {
            Text(result.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (result.detail.isNotBlank()) Text(marked(result.detail, needle, c.textPrimary), color = c.textMuted,
                fontSize = 12.sp, maxLines = 3, overflow = TextOverflow.Ellipsis, lineHeight = 16.sp)
        }
        Text(label, color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
            modifier = Modifier.background(c.inset, CircleShape).outline(1.dp, c.rim, CircleShape)
                .padding(horizontal = 10.dp, vertical = 4.dp))
    }
}
