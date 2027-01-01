package ai.vetro.ui.screens

import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.isNext
import androidx.compose.animation.togetherWith
import ai.vetro.ui.design.CircularProgressIndicator
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.MenuAction
import ai.vetro.PageBack
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.semantics.*
import androidx.compose.ui.state.ToggleableState
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

// Host session owns requests so navigation cannot cancel an in-flight keychain change.
internal class ProviderLibrary(private val client: VetroHostClient, private val scope: CoroutineScope) {
    var sources by mutableStateOf(emptyList<ApiAccount>())
        private set
    var loaded by mutableStateOf(false)
        private set
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    private var revision = 0
    val plainHttp = client.baseUrl.startsWith("http://") &&
        client.baseUrl.substringAfter("://").substringBefore(':') !in listOf("127.0.0.1", "localhost")

    suspend fun load() {
        if (busy) return
        val tag = ++revision
        try {
            val current = client.providers()
            if (tag == revision) {
                sources = current
                error = null
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (tag == revision) error = e.message
        } finally {
            if (tag == revision) loaded = true
        }
    }

    fun change(done: () -> Unit = {}, request: suspend VetroHostClient.() -> List<ApiAccount>) {
        if (busy) return
        revision++
        busy = true
        error = null
        scope.launch {
            try {
                sources = client.request()
                done()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = e.message ?: "Нет связи с API"
            } finally {
                loaded = true
                busy = false
            }
        }
    }
}

@Composable
private fun RequestStatus(library: ProviderLibrary) {
    if (library.busy || !library.loaded) LinearProgressIndicator(Modifier.fillMaxWidth())
    library.error?.let { Text(it, color = LocalVetroColors.current.danger.orNext { ink }, fontSize = 13.sp) }
}

@Composable
internal fun ProviderSettings(library: ProviderLibrary) {
    val en = vetroStrings().langCode == "en"
    val c = LocalVetroColors.current
    var draft by remember { mutableStateOf("") }
    var manual by remember { mutableStateOf<String?>(null) }
    var pick by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<ApiAccount?>(null) }
    val key = draft.trim()
    val detected = detectProvider(key)
    val provider = detected ?: manual
    val valid = key.length in 12..2048 && key.all { it.code in 33..126 }
    VetroSurfaceCard(Modifier.fillMaxWidth().animateContentSize()) {
        Column(verticalArrangement = spacedBy(12.dp)) {
            Text(if (en) "Model providers" else "Провайдеры моделей", fontSize = 19.sp,
                fontWeight = FontWeight.SemiBold, color = c.textPrimary)
            Text(if (en) "Choose up to 3 models per key in the model library."
                else "После проверки выберите до 3 моделей на ключ в библиотеке.",
                color = c.textSecondary, fontSize = 13.sp)
            library.sources.forEach { source ->
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(source.title, color = c.textPrimary)
                        Text("••••••••  ·  " + source.models.size + (if (en) " models" else " мод.") +
                            if (source.active) (if (en) "  ·  Active" else "  ·  Активен") else "",
                            color = c.textSecondary, fontSize = 13.sp)
                    }
                    Orb(MindIcons.Trash, if (en) "Remove key" else "Удалить ключ", enabled = !library.busy) { deleting = source }
                }
            }
            SpringyOutlinedField(draft, {
                if (it.isBlank() || detectProvider(it) != null) manual = null
                draft = it
            }, Modifier.fillMaxWidth(), enabled = !library.busy, singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                label = { Text(if (en) "API key" else "Ключ API") })
            if (key.isNotEmpty() && !valid) {
                Text(if (en) "Enter the complete key without spaces." else "Введите ключ целиком, без пробелов.",
                    color = c.textSecondary, fontSize = 13.sp)
            }
            if (detected != null) {
                Text(apiProviders.getValue(detected), color = c.accentText)
            } else {
                MenuAction(MindIcons.Down, apiProviders[manual] ?: if (en) "Choose provider" else "Выберите провайдера") { pick = true }
            }
            if (library.plainHttp) Text(if (en) "The link to the host is unencrypted. Add keys on the host or use HTTPS."
                else "Связь с хостом по HTTP без шифрования. Добавляйте ключи на ПК или через HTTPS.",
                color = c.danger.orNext { ink }, fontSize = 13.sp)
            RequestStatus(library)
            VetroPrimaryButton(if (en) "Verify and save" else "Проверить и сохранить", {
                if (provider != null) library.change(done = { draft = ""; manual = null }) { addProvider(provider, key) }
            }, Modifier.fillMaxWidth(), enabled = valid && provider != null && !library.busy)
        }
    }
    if (pick) CollectionSheet(if (en) "Provider" else "Провайдер", { pick = false }) {
        apiProviders.forEach { (id, label) ->
            MenuAction(MindIcons.Host, label, manual == id) { manual = id; pick = false }
        }
    }
    deleting?.let { source ->
        CollectionSheet(source.title, { deleting = null }) {
            Text(if (en) "Remove this key and its model selection? Chats will be kept."
                else "Удалить ключ и его список выбранных моделей? Переписка останется.", color = c.textPrimary)
            VetroPrimaryButton(if (en) "Remove key" else "Удалить ключ", {
                deleting = null
                library.change { removeProvider(source.id) }
            }, Modifier.fillMaxWidth())
        }
    }
}

@Composable
internal fun ProviderLibraryScreen(
    library: ProviderLibrary,
    keys: () -> Unit,
    huggingFace: @Composable ((() -> Unit)?) -> Unit,
) {
    val en = vetroStrings().langCode == "en"
    val c = LocalVetroColors.current
    var opened by remember { mutableStateOf<String?>(null) }
    val sources = library.sources
    val back = { opened = null }
    if (!library.loaded) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        return
    }
    val root = sources.isNotEmpty()
    PageBack(root && opened != null, back)
    val page = when {
        !root -> "hf"
        opened == "hf" || sources.any { it.id == opened } -> opened
        else -> null
    }
    val next = isNext
    AnimatedContent(page, transitionSpec = {
        // Into a source and back to the list: the same move as between the sections.
        if (next) ai.vetro.panoramaTransition(targetState != null) else (androidx.compose.animation.fadeIn(androidx.compose.animation.core.tween(220, delayMillis = 90)) +
            androidx.compose.animation.scaleIn(androidx.compose.animation.core.tween(220, delayMillis = 90), .92f)) togetherWith
            androidx.compose.animation.fadeOut(androidx.compose.animation.core.tween(90))
    }, label = "modelSource") { id ->
        when (id) {
            "hf" -> huggingFace(if (root) back else null)
            null -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp, 16.dp, 16.dp, 128.dp),
                verticalArrangement = spacedBy(12.dp)) {
                item {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) { ScreenTitle(if (en) "Library" else "Библиотека") }
                        Orb(MindIcons.Tune, if (en) "API keys" else "Ключи API", onClick = keys)
                    }
                    RequestStatus(library)
                }
                item("hf") {
                    VetroSurfaceCard(Modifier.fillMaxWidth()) {
                        SourceLink("Hugging Face", if (en) "Catalog and local models" else "Каталог и локальные модели") { opened = "hf" }
                    }
                }
                items(sources, key = { it.id }) { source ->
                    VetroSurfaceCard(Modifier.fillMaxWidth()) {
                        SourceLink(source.title, source.models.size.toString() +
                            (if (en) " available   ·   Selected " else " доступно   ·   Выбрано ") + source.selected.size + "/3") {
                            opened = source.id
                        }
                        if (sources.count { it.provider == source.provider } > 1) {
                            VetroSwitchRow(if (en) "Active key" else "Активный ключ", checked = source.active,
                                onCheckedChange = { if (it) library.change { changeProvider(source.id, activate = true) } })
                        }
                    }
                }
            }
            else -> sources.find { it.id == id }?.let { source -> ProviderCatalog(library, source, back) }
        }
    }
}

@Composable
private fun SourceLink(title: String, detail: String, click: () -> Unit) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().vetroClickable(shape = CircleShape, onClick = click).padding(8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
        Icon(MindIcons.Models, null, tint = c.accentText)
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
            Text(detail, color = c.textSecondary, fontSize = 13.sp)
        }
        Icon(MindIcons.Right, null, tint = c.textSecondary)
    }
}

@Composable
internal fun CatalogTitle(title: String, back: () -> Unit) {
    Row(horizontalArrangement = spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
        Orb(MindIcons.Left, if (vetroStrings().langCode == "en") "Sources" else "Источники", onClick = back)
        ScreenTitle(title)
    }
}

@Composable
internal fun ProviderCatalog(library: ProviderLibrary, source: ApiAccount, back: () -> Unit) {
    val en = vetroStrings().langCode == "en"
    val c = LocalVetroColors.current
    var query by remember(source.id) { mutableStateOf("") }
    // Pin the current picks on entry without jumping the list while toggling rows.
    val initialPicks = remember(source.id) { source.selected }
    val ordered = remember(source.models) { source.models.sortedByDescending { it.id in initialPicks } }
    val matches = remember(ordered, query) {
        ordered.filter { it.name.contains(query.trim(), true) || it.id.contains(query.trim(), true) }
    }
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp).padding(top = 16.dp),
        verticalArrangement = spacedBy(10.dp)) {
        CatalogTitle(source.title, back)
        Row(horizontalArrangement = spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            SpringyOutlinedField(query, { query = it }, Modifier.weight(1f), singleLine = true,
                placeholder = { Text(if (en) "Search models" else "Поиск моделей") })
            VetroPrimaryButton(if (en) "Refresh" else "Обновить", {
                library.change { refreshProvider(source.id) }
            }, enabled = !library.busy, lead = false)
        }
        Text((if (en) "Selected " else "Выбрано ") + source.selected.size + "/3" +
            if (source.active) "" else (if (en) " · Inactive key" else " · Ключ неактивен"),
            color = c.textSecondary, fontSize = 14.sp)
        RequestStatus(library)
        LazyColumn(Modifier.weight(1f).underHeader(), contentPadding = PaddingValues(bottom = 128.dp),
            verticalArrangement = spacedBy(8.dp)) {
            if (matches.isEmpty()) item { Text(if (en) "No matches" else "Модели не найдены", color = c.textSecondary) }
            items(matches, key = { it.id }) { model ->
                val chosen = model.id in source.selected
                val enabled = !library.busy && (chosen || source.selected.size < 3)
                VetroSurfaceCard(Modifier.fillMaxWidth(), contentPadding = PaddingValues(6.dp)) {
                    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {
                        role = Role.Checkbox
                        toggleableState = ToggleableState(chosen)
                        if (!enabled) disabled()
                    }.vetroClickable(shape = CircleShape, enabled = enabled) {
                        val ids = if (chosen) source.selected - model.id else source.selected + model.id
                        library.change { changeProvider(source.id, selected = ids) }
                    }.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
                        Column(Modifier.weight(1f)) {
                            Text(model.name, color = if (enabled || chosen) c.textPrimary else c.textMuted)
                            val info = listOfNotNull(model.id.takeUnless { it == model.name },
                                model.context.takeIf { it > 0 }?.let { "$it tok" }).joinToString("  ·  ")
                            if (info.isNotEmpty()) Text(info, color = c.textSecondary, fontSize = 12.sp)
                        }
                        val fill by animateColorAsState(if (chosen) c.accentSoft else c.fillSelected, label = "pick")
                        Box(Modifier.size(32.dp).background(fill, CircleShape).border(1.dp, c.rim, CircleShape),
                            contentAlignment = Alignment.Center) {
                            AnimatedContent(chosen, label = "pickIcon") { checked ->
                                Icon(if (checked) MindIcons.Check else MindIcons.Add, null, Modifier.size(18.dp),
                                    tint = if (checked) c.accentText else if (enabled) c.textSecondary else c.textMuted)
                            }
                        }
                    }
                }
            }
        }
    }
}
