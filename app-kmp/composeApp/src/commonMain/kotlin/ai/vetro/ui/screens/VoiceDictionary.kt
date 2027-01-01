package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.importVoiceEntries
import ai.vetro.model.voiceEntries
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.MenuBook
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

private val topics = mapOf(
    "vetro" to ("Vetro Mind" to "Vetro Mind"),
    "data-ai" to ("ИИ и данные" to "AI and data"),
    "mobile" to ("Мобильная разработка" to "Mobile development"),
    "web-dev" to ("Веб-разработка" to "Web development"),
    "dotnet" to (".NET и C#" to ".NET and C#"),
    "devops" to ("DevOps и облако" to "DevOps and cloud"),
    "databases" to ("Базы данных" to "Databases"),
    "design" to ("Дизайн" to "Design"),
    "gamedev" to ("Разработка игр" to "Game development"),
    "security" to ("Безопасность" to "Security"),
    "music" to ("Музыка" to "Music"),
    "medical" to ("Медицина" to "Medicine"),
    "finance" to ("Финансы" to "Finance"),
)

@Composable
internal fun VoiceDictionarySettings(client: VetroHostClient, notify: (String) -> Unit) {
    val en = vetroStrings().langCode == "en"
    val name = if (en) "Dictation dictionary" else "Словарь диктовки"
    val scope = rememberCoroutineScope()
    var dictionary by remember(client) { mutableStateOf<VetroHostClient.VoiceDictionary?>(null) }
    var loading by remember { mutableStateOf(false) }
    VetroSecondaryButton(if (loading) "…" else name, {
        loading = true
        scope.launch {
            try { dictionary = client.voiceDictionary() }
            catch (e: CancellationException) { throw e }
            catch (_: Exception) { notify(if (en) "Check your host connection and version" else "Проверьте подключение и версию хоста") }
            finally { loading = false }
        }
    }, Modifier.fillMaxWidth(), icon = Icons.Outlined.MenuBook, enabled = !loading)
    dictionary?.let { current ->
        CollectionSheet(name, { dictionary = null }) {
            DictionaryEditor(current) { packs, entries ->
                client.saveVoiceDictionary(packs, entries)
                notify(if (en) "Dictionary saved on your PC" else "Словарь сохранён на ПК")
            }
        }
    }
}

@Composable
internal fun DictionaryEditor(
    current: VetroHostClient.VoiceDictionary,
    save: suspend (List<String>, List<String>) -> Unit,
) {
    val strings = vetroStrings()
    val en = strings.langCode == "en"
    val c = LocalVetroColors.current
    val dismiss = LocalSheetDismiss.current
    val scope = rememberCoroutineScope()
    var packs by remember(current) { mutableStateOf(current.packs) }
    var personal by remember(current) { mutableStateOf(current.entries.joinToString("\n")) }
    var importing by remember { mutableStateOf(false) }
    var pasted by remember { mutableStateOf("") }
    var saving by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val rows = remember(personal) { runCatching { voiceEntries(personal) }.getOrNull() }
    val invalid = if (en) "Check for duplicates, empty replacements or lines over 80 characters."
        else "Проверьте повторы, пустые замены и слова длиннее 80 символов."

    Text(if (en) "Personal words take priority. Changes apply to the next recording on all connected devices."
        else "Личные слова имеют приоритет. Изменения действуют со следующей записи на всех устройствах этого ПК.",
        color = c.textSecondary, fontSize = 14.sp, lineHeight = 19.sp)
    SpringyOutlinedField(personal, { personal = it; problem = null }, Modifier.fillMaxWidth(),
        label = { Text(if (en) "Personal words" else "Мои слова") },
        placeholder = { Text(if (en) "Vetro Studio\nmy sequel => MySQL" else "Vetro Studio\nветро майнд => Vetro Mind") },
        isError = rows == null, minLines = 3, maxLines = 6, enabled = !saving)
    Text(if (en) "One term per line. For corrections use “what you hear => spelling”."
        else "По одному термину в строке. Для замены укажите «как слышится => как пишется».",
        color = c.textMuted, fontSize = 12.sp, lineHeight = 17.sp)
    VetroSecondaryButton(
        if (importing) { if (en) "Close import" else "Закрыть импорт" }
        else if (en) "Import words" else "Импортировать слова",
        { importing = !importing; problem = null; pasted = "" },
        Modifier.fillMaxWidth(), enabled = !saving)
    AnimatedVisibility(importing) {
        Column(verticalArrangement = spacedBy(10.dp)) {
            Text(if (en) "Paste a list, TypeWhisper JSON, Handy custom_words or a Whisper Local hotwords list. Only the words you add are saved."
                else "Вставьте список, JSON TypeWhisper, custom_words из Handy или список hotwords из Whisper Local. Сохраняются только добавленные слова.",
                color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
            SpringyOutlinedField(pasted, { pasted = it; problem = null }, Modifier.fillMaxWidth(),
                placeholder = { Text("OpenRouter, Qwen, ComfyUI") }, minLines = 2, maxLines = 4)
            VetroSecondaryButton(if (en) "Add to my words" else "Добавить в мои слова", {
                val next = runCatching { importVoiceEntries(pasted, requireNotNull(rows)) }.getOrNull()
                if (next == null) {
                    problem = if (en) "No new words or unsupported format." else "Нет новых слов или формат не поддерживается."
                } else {
                    personal = next.joinToString("\n")
                    problem = null
                    pasted = ""
                    importing = false
                }
            }, Modifier.fillMaxWidth(), enabled = pasted.isNotBlank() && rows != null)
        }
    }
    val error = if (rows == null) invalid else problem
    if (error != null) Text(error, color = c.danger.orNext { ink }, fontSize = 13.sp)
    val saveChanges: () -> Unit = {
        if (!saving && rows != null) {
            saving = true
            scope.launch {
                try { save(packs, rows); dismiss() }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { problem = if (en) "Could not save dictionary" else "Не удалось сохранить словарь" }
                finally { saving = false }
            }
        }
    }
    VetroPrimaryButton(if (saving) "…" else strings.save, saveChanges, Modifier.fillMaxWidth(),
        enabled = rows != null && !saving && !importing)
    Text(if (en) "Topic packs" else "Тематические наборы", color = c.textPrimary, fontSize = 18.sp)
    Column(Modifier.fillMaxWidth().cardFill(RoundedCornerShape(24.dp), c.card).padding(if (isNext) 16.dp else 4.dp)) {
        for ((id, title) in topics) {
            val terms = current.catalog[id] ?: continue
            val chosen = id in packs
            val detail = if (chosen) terms.joinToString(" · ")
                else terms.take(3).joinToString(" · ") + " …"
            VetroSwitchRow((if (en) title.second else title.first) + "  ·  " + terms.size, detail, chosen, { on ->
                if (!saving) packs = if (on) packs + id else packs - id
            }, Modifier.animateContentSize(MotionTokens.springSurface()))
        }
    }
    Text(if (en) "Includes vocabulary adapted from TypeWhisper for Windows · GPLv3"
        else "Включены адаптированные наборы TypeWhisper for Windows · GPLv3", color = c.textMuted, fontSize = 12.sp)
    VetroPrimaryButton(if (saving) "…" else strings.save, saveChanges, Modifier.fillMaxWidth(),
        enabled = rows != null && !saving && !importing, lead = false)
}
