package ai.vetro.ui.screens

import androidx.compose.animation.animateContentSize

import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.*
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * Нативные модули и скиллы в Настройках с обычными переключателями и рациональной ленивой установкой:
 * - Graft (код-граф репозитория)
 * - Локальный RAG + Reranker (SQLite + FTS5 + векторы, без внешних БД)
 * - Web Search / Fetch (SearXNG или лёгкий фетчер)
 * - Встроенный менеджер MCP-серверов (пресеты + подтверждение опасных операций)
 * - Prompt Caching / KV-cache snapshots
 * - Голосовой контур ASR + TTS (ленивая установка Whisper / Piper)
 */
@Composable
internal fun NativeModulesSettingsSection(
    client: VetroHostClient,
    settings: AppSettings,
    local: Boolean,
    onUpdateSettings: (AppSettings) -> Unit,
    onToast: (String) -> Unit,
) {
    val colors = LocalVetroColors.current
    val scope = rememberCoroutineScope()

    var graftStatus by remember { mutableStateOf<GraftStatus?>(null) }
    var ragSources by remember { mutableStateOf<List<RagSourceRecord>>(emptyList()) }
    var ragFolderInput by remember { mutableStateOf("") }
    var ragQueryInput by remember { mutableStateOf("") }
    var ragHits by remember { mutableStateOf<List<RagSearchHit>>(emptyList()) }

    var mcpPresets by remember { mutableStateOf<List<McpPreset>>(emptyList()) }
    var mcpServers by remember { mutableStateOf<List<McpServerRecord>>(emptyList()) }
    var discoveredByServer by remember { mutableStateOf<Map<String, List<McpDiscoveredTool>>>(emptyMap()) }
    var pendingDangerCall by remember { mutableStateOf<Pair<McpServerRecord, McpDiscoveredTool>?>(null) }

    var kvSnapshots by remember { mutableStateOf<List<KvSnapshotRecord>>(emptyList()) }
    var voiceStatus by remember { mutableStateOf<VoiceStatus?>(null) }
    var busyVoiceInstall by remember { mutableStateOf(false) }
    var voiceOffer by remember { mutableStateOf<VoiceStatus?>(null) }

    LaunchedEffect(
        settings.moduleGraftEnabled,
        settings.moduleRagEnabled,
        settings.moduleMcpEnabled,
        settings.moduleKvCacheEnabled,
        settings.moduleVoiceEnabled,
    ) {
        if (settings.moduleGraftEnabled) graftStatus = runCatching { client.graftStatus() }.getOrNull()
        if (settings.moduleRagEnabled) ragSources = runCatching { client.listRagSources() }.getOrDefault(emptyList())
        if (settings.moduleMcpEnabled) {
            mcpPresets = runCatching { client.listMcpPresets() }.getOrDefault(emptyList())
            mcpServers = runCatching { client.listMcpServers() }.getOrDefault(emptyList())
        }
        if (settings.moduleKvCacheEnabled) kvSnapshots = runCatching { client.listKvSnapshots() }.getOrDefault(emptyList())
        if (settings.moduleVoiceEnabled) voiceStatus = runCatching { client.voiceStatus() }.getOrNull()
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(colors.card)
            .animateContentSize(ai.vetro.ui.motion.MotionTokens.springSurface())
            .padding(18.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Text("Нативные модули и скиллы", color = colors.textPrimary, style = MaterialTheme.typography.titleMedium)
        Text(
            "Включаются простыми переключателями. Тяжёлые компоненты (Whisper, Piper, MCP-пакеты) не скачиваются из коробки — используется ленивая установка.",
            color = colors.textSecondary,
            fontSize = 12.sp,
        )

        // 0. Graft
        ModuleSwitchRow(
            title = "Graft — нативный код-граф репозитория",
            subtitle = graftStatus?.let {
                if (it.graftDirPresent) "Найдено карточек: ${it.cardCount} · CLI: ${if (it.cliAvailable) "установлен" else "нативное чтение"}"
                else "Читает graft/INDEX.md и wiring.json без внешних зависимостей"
            } ?: "Карта кода, символы и граф вызовов прямо из проекта",
            checked = settings.moduleGraftEnabled,
            onCheckedChange = { onUpdateSettings(settings.copy(moduleGraftEnabled = it)) },
        )

        HorizontalDivider(color = colors.divider)

        // 1. Локальный RAG + Reranker
        ModuleSwitchRow(
            title = "1. Локальный RAG + Reranker (SQLite FTS5 + векторы)",
            subtitle = "Индексация папок, PDF, Markdown и кода прямо в SQLite без внешних баз. Источников: ${ragSources.size}",
            checked = settings.moduleRagEnabled,
            onCheckedChange = { onUpdateSettings(settings.copy(moduleRagEnabled = it)) },
        )
        if (settings.moduleRagEnabled && local) {
            Column(
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.control).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    ai.vetro.ui.components.SpringyOutlinedField(
                        value = ragFolderInput,
                        onValueChange = { ragFolderInput = it },
                        modifier = Modifier.weight(1f),
                        singleLine = true,
                        label = { Text("Путь к папке или файлу (MD, код, PDF)") },
                    )
                    MotionButton(
                        enabled = ragFolderInput.isNotBlank(),
                        onClick = {
                            val target = ragFolderInput.trim()
                            scope.launch {
                                runCatching { client.indexRagPath(target) }
                                    .onSuccess { src ->
                                        ragFolderInput = ""
                                        ragSources = client.listRagSources()
                                        onToast("Проиндексировано: ${src.name} (${src.fileCount} файлов, ${src.chunkCount} фрагментов)")
                                    }
                                    .onFailure { onToast("Ошибка индексации RAG: ${it.message}") }
                            }
                        },
                    ) { Text("Индексировать") }
                }
                ragSources.forEach { src ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(src.name, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                            Text("${src.fileCount} файлов · ${src.chunkCount} чанков · ${src.path}", color = colors.textMuted, fontSize = 11.sp, maxLines = 1)
                        }
                        MotionTextButton(onClick = {
                            scope.launch {
                                runCatching { client.deleteRagSource(src.id) }
                                ragSources = runCatching { client.listRagSources() }.getOrDefault(ragSources)
                            }
                        }) { Text("Удалить", color = colors.onDanger, fontSize = 11.sp) }
                    }
                }
                if (ragSources.isNotEmpty()) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        ai.vetro.ui.components.SpringyOutlinedField(
                            value = ragQueryInput,
                            onValueChange = { ragQueryInput = it },
                            modifier = Modifier.weight(1f),
                            singleLine = true,
                            label = { Text("Проверка гибридного поиска + реранкера") },
                        )
                        MotionOutlinedButton(
                            enabled = ragQueryInput.isNotBlank(),
                            onClick = {
                                scope.launch {
                                    ragHits = runCatching { client.ragSearch(ragQueryInput, 4).hits }.getOrDefault(emptyList())
                                }
                            },
                        ) { Text("Найти") }
                    }
                    ragHits.forEach { h ->
                        Text(
                            "${h.filePath}:${h.startLine}-${h.endLine} (score ${(h.rerankScore * 100).toInt() / 100.0}) — ${h.snippet.take(120)}",
                            color = colors.textSecondary,
                            fontSize = 11.sp,
                        )
                    }
                }
            }
        }

        HorizontalDivider(color = colors.divider)

        // 2. Web Search / Fetch
        ModuleSwitchRow(
            title = "2. Web Search / Fetch (встроенный поиск и фетчер)",
            subtitle = "Локальный SearXNG (если указан URL) или лёгкий встроенный headless-фетчер без Docker и cookies",
            checked = settings.moduleWebSearchEnabled,
            onCheckedChange = { onUpdateSettings(settings.copy(moduleWebSearchEnabled = it)) },
        )
        if (settings.moduleWebSearchEnabled) {
            var searxDraft by remember(settings.searxngUrl) { mutableStateOf(settings.searxngUrl) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = searxDraft,
                    onValueChange = { searxDraft = it },
                    modifier = Modifier.weight(1f),
                    singleLine = true,
                    label = { Text("URL локального SearXNG (опционально)") },
                    placeholder = { Text("http://127.0.0.1:8080") },
                )
                MotionOutlinedButton(onClick = { onUpdateSettings(settings.copy(searxngUrl = searxDraft.trim())) }) {
                    Text("Сохранить")
                }
            }
        }

        HorizontalDivider(color = colors.divider)

        // 3. Встроенный менеджер MCP-серверов
        ModuleSwitchRow(
            title = "3. Встроенный менеджер MCP-серверов",
            subtitle = "Подключение MCP-инструментов в пару кликов с обязательным подтверждением опасных операций",
            checked = settings.moduleMcpEnabled,
            onCheckedChange = { onUpdateSettings(settings.copy(moduleMcpEnabled = it)) },
        )
        if (settings.moduleMcpEnabled && local) {
            Column(
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.control).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("Быстрое добавление (ленивый запуск)", color = colors.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    mcpPresets.forEach { p ->
                        MotionOutlinedButton(onClick = {
                            scope.launch {
                                runCatching {
                                    client.saveMcpServer(
                                        McpServerRecord(
                                            name = p.name,
                                            description = p.description,
                                            transport = p.transport,
                                            command = p.command,
                                            args = p.args,
                                            enabled = true,
                                            requireConfirmDangerous = true,
                                        ),
                                    )
                                }.onSuccess {
                                    mcpServers = client.listMcpServers()
                                    onToast("MCP-сервер «${p.name}» добавлен")
                                }.onFailure { onToast("Ошибка MCP: ${it.message}") }
                            }
                        }) { Text("+ ${p.name}", fontSize = 12.sp) }
                    }
                }
                mcpServers.forEach { srv ->
                    Column(
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.card).padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(srv.name, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text("${srv.transport}: ${srv.command} ${srv.args.joinToString(" ")}", color = colors.textMuted, fontSize = 11.sp)
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                MotionOutlinedButton(onClick = {
                                    scope.launch {
                                        runCatching { client.discoverMcpTools(srv.id) }
                                            .onSuccess { tools ->
                                                discoveredByServer = discoveredByServer + (srv.id to tools)
                                                onToast("Найдено инструментов MCP: ${tools.size}")
                                            }
                                            .onFailure { onToast("Ошибка опроса MCP: ${it.message}") }
                                    }
                                }) { Text("Инструменты", fontSize = 11.sp) }
                                MotionTextButton(onClick = {
                                    scope.launch {
                                        runCatching { client.deleteMcpServer(srv.id) }
                                        mcpServers = runCatching { client.listMcpServers() }.getOrDefault(mcpServers)
                                    }
                                }) { Text("Удалить", color = colors.onDanger, fontSize = 11.sp) }
                            }
                        }
                        discoveredByServer[srv.id]?.forEach { t ->
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    (if (t.dangerous) "⚠ " else "• ") + "${t.name} — ${t.description.take(80)}",
                                    color = if (t.dangerous) colors.onWarning else colors.textSecondary,
                                    fontSize = 11.sp,
                                    modifier = Modifier.weight(1f),
                                )
                                MotionTextButton(onClick = {
                                    if (t.dangerous) {
                                        pendingDangerCall = srv to t
                                    } else {
                                        scope.launch {
                                            runCatching { client.callMcpTool(srv.id, t.name, confirmedByUser = false) }
                                                .onSuccess { onToast("MCP ${t.name}: выполнено за ${it.durationMs} мс") }
                                                .onFailure { onToast("MCP ошибка: ${it.message}") }
                                        }
                                    }
                                }) { Text("Вызвать", fontSize = 11.sp) }
                            }
                        }
                    }
                }
            }
        }

        HorizontalDivider(color = colors.divider)

        // 4. Prompt Caching / KV-cache snapshots
        ModuleSwitchRow(
            title = "4. Prompt Caching / KV-cache snapshots",
            subtitle = "Сохранение разогретого состояния контекста llama.cpp на диск для мгновенного возврата. Снимков: ${kvSnapshots.size}",
            checked = settings.moduleKvCacheEnabled,
            onCheckedChange = { onUpdateSettings(settings.copy(moduleKvCacheEnabled = it)) },
        )
        if (settings.moduleKvCacheEnabled && kvSnapshots.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                kvSnapshots.forEach { snap ->
                    Row(
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.control).padding(10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(snap.name, color = colors.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                            Text("${snap.tokenCount} токенов · ${formatBytes(snap.sizeBytes)}", color = colors.textMuted, fontSize = 11.sp)
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            MotionOutlinedButton(onClick = {
                                scope.launch {
                                    runCatching { client.restoreKvSnapshot(snap.id) }
                                        .onSuccess { onToast("KV-снимок «${snap.name}» восстановлен в слот модели") }
                                        .onFailure { onToast("Ошибка восстановления KV: ${it.message}") }
                                }
                            }) { Text("Восстановить", fontSize = 11.sp) }
                            MotionTextButton(onClick = {
                                scope.launch {
                                    runCatching { client.deleteKvSnapshot(snap.id) }
                                    kvSnapshots = runCatching { client.listKvSnapshots() }.getOrDefault(kvSnapshots)
                                }
                            }) { Text("Удалить", color = colors.onDanger, fontSize = 11.sp) }
                        }
                    }
                }
            }
        }

        HorizontalDivider(color = colors.divider)

        // 5. Голосовой контур (ASR + TTS, ленивая установка)
        ModuleSwitchRow(
            title = "5. Голосовой контур (ASR Whisper + локальный TTS)",
            subtitle = voiceStatus?.let {
                "ASR: ${it.asrEngine} · TTS: ${it.ttsEngine} (тяжёлые пакеты ставятся только по запросу)"
            } ?: "Лениво подключаемый модуль голоса для любой локальной LLM",
            checked = settings.moduleVoiceEnabled,
            onCheckedChange = { on ->
                onUpdateSettings(settings.copy(moduleVoiceEnabled = on))
                // Switching the voice loop on is the moment to offer the models it cannot work without.
                if (on) scope.launch {
                    val status = runCatching { client.voiceStatus() }.getOrNull()
                    voiceStatus = status
                    if (status != null && (!status.asrReady || !status.ttsReady)) voiceOffer = status
                }
            },
        )
        if (settings.moduleVoiceEnabled && local) {
            Column(
                modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.control).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                voiceStatus?.let { vs ->
                    Text(vs.colabT4Hint, color = colors.textSecondary, fontSize = 11.sp)
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    MotionOutlinedButton(
                        enabled = !busyVoiceInstall,
                        onClick = {
                            busyVoiceInstall = true
                            scope.launch {
                                runCatching { client.installVoiceComponent("asr") }
                                    .onSuccess {
                                        voiceStatus = client.voiceStatus()
                                        onToast("Whisper ASR установлен в изолированное окружение uv")
                                    }
                                    .onFailure { onToast("Ошибка установки ASR: ${it.message}") }
                                busyVoiceInstall = false
                            }
                        },
                    ) { Text(if (busyVoiceInstall) "Установка…" else "Установить Whisper ASR (uv)", fontSize = 12.sp) }
                    MotionOutlinedButton(
                        enabled = !busyVoiceInstall,
                        onClick = {
                            busyVoiceInstall = true
                            scope.launch {
                                runCatching { client.installVoiceComponent("tts") }
                                    .onSuccess {
                                        voiceStatus = client.voiceStatus()
                                        onToast("Piper TTS установлен в изолированное окружение uv")
                                    }
                                    .onFailure { onToast("Ошибка установки TTS: ${it.message}") }
                                busyVoiceInstall = false
                            }
                        },
                    ) { Text("Установить Piper TTS (uv)", fontSize = 12.sp) }
                    MotionTextButton(onClick = {
                        scope.launch {
                            runCatching { client.speakText("Голосовой контур Vetro AI готов к работе.", playLocally = true) }
                                .onSuccess { onToast("Тест TTS выполнен (${it.engine})") }
                                .onFailure { onToast("Ошибка TTS: ${it.message}") }
                        }
                    }) { Text("Тест озвучивания", color = colors.accentText, fontSize = 12.sp) }
                }
            }
        }
    }

    voiceOffer?.let { offer ->
        CollectionSheet("Скачать модели для голоса?", { voiceOffer = null }) {
            val dismiss = LocalSheetDismiss.current
            Text(
                "Голосовому контуру нужны две модели. Они ставятся на хост в изолированное окружение и не нужны, пока вы не используете голос.",
                color = colors.textSecondary, fontSize = 14.sp, lineHeight = 20.sp,
            )
            @Composable fun need(name: String, detail: String, ready: Boolean) {
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(colors.card).padding(14.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(name, color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        Text(detail, color = colors.textMuted, fontSize = 12.sp)
                    }
                    ModelPill(if (ready) "Установлено" else "Нужно скачать", accent = !ready)
                }
            }
            need("Whisper ASR", "Распознавание речи (faster-whisper, модель small)", offer.asrReady)
            need("Piper TTS", "Озвучивание ответов, работает локально", offer.ttsReady)
            if (!offer.uvAvailable) Text(
                "На хосте не найден uv: установка может не пройти. Установите uv и повторите.",
                color = colors.onWarning, fontSize = 12.sp,
            )
            VetroPrimaryButton(
                text = "Скачать", height = 48.dp, modifier = Modifier.fillMaxWidth(),
                onClick = {
                    dismiss()
                    busyVoiceInstall = true
                    onToast("Скачиваю модели голоса…")
                    scope.launch {
                        var failed: String? = null
                        if (!offer.asrReady) runCatching { client.installVoiceComponent("asr") }.onFailure { failed = "ASR: ${it.message}" }
                        if (failed == null && !offer.ttsReady) runCatching { client.installVoiceComponent("tts") }.onFailure { failed = "TTS: ${it.message}" }
                        voiceStatus = runCatching { client.voiceStatus() }.getOrNull() ?: voiceStatus
                        busyVoiceInstall = false
                        onToast(failed?.let { "Не удалось установить $it" } ?: "Голосовой контур готов")
                    }
                },
            )
            VetroSecondaryButton("Позже", dismiss, Modifier.fillMaxWidth(), height = 44.dp)
        }
    }

    // Явное подтверждение опасной MCP-операции
    pendingDangerCall?.let { (srv, tool) ->
        VetroAlertDialog(
            onDismissRequest = { pendingDangerCall = null },
            containerColor = colors.surfaceRaised,
            title = { Text("Подтвердить опасный вызов MCP?", color = colors.textPrimary) },
            text = {
                Text(
                    "Сервер: ${srv.name}\nИнструмент: ${tool.name}\n${tool.dangerReason ?: "Возможны побочные эффекты."}",
                    color = colors.textSecondary,
                    fontSize = 13.sp,
                )
            },
            confirmButton = {
                MotionButton(
                    onClick = {
                        pendingDangerCall = null
                        scope.launch {
                            runCatching { client.callMcpTool(srv.id, tool.name, confirmedByUser = true) }
                                .onSuccess { onToast("MCP ${tool.name}: выполнено (${it.durationMs} мс)") }
                                .onFailure { onToast("Ошибка MCP: ${it.message}") }
                        }
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = colors.dangerActionFill, contentColor = colors.onDangerAction),
                ) { Text("Подтвердить выполнение") }
            },
            dismissButton = {
                MotionTextButton(onClick = { pendingDangerCall = null }) { Text("Отмена") }
            },
        )
    }
}

@Composable
private fun ModuleSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    ai.vetro.ui.components.VetroSwitchRow(title, subtitle, checked, onCheckedChange)
}

/**
 * Быстрая панель нативных модулей прямо из чата (RAG / Graft / Web Fetch / KV-снимки).
 */
@Composable
internal fun NativeModulesChatSheet(
    client: VetroHostClient,
    settings: AppSettings,
    activeModelId: String?,
    activeChatId: String?,
    only: String? = null,
    onClose: () -> Unit,
    onInsertToDraft: (String) -> Unit,
    onToast: (String) -> Unit,
) {
    val colors = LocalVetroColors.current
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var output by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }

    CollectionSheet("Нативные модули", onClose) {
        ai.vetro.ui.components.SpringyOutlinedField(
            value = query,
            onValueChange = { query = it },
            modifier = Modifier.fillMaxWidth(),
            singleLine = true,
            label = { Text("Запрос (RAG / Graft / Web) или URL / имя KV-снимка") },
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (settings.moduleRagEnabled && (only == null || only == "rag")) {
                MotionButton(enabled = !busy && query.isNotBlank(), onClick = {
                    busy = true
                    scope.launch {
                        output = runCatching {
                            val res = client.ragSearch(query, 5)
                            if (res.hits.isEmpty()) "В локальном RAG совпадений не найдено (проиндексируйте папку в Настройках)."
                            else res.hits.joinToString("\n\n") { h ->
                                "[${h.filePath}:${h.startLine}-${h.endLine}]\n${h.snippet}"
                            }
                        }.getOrElse { "Ошибка RAG: ${it.message}" }
                        busy = false
                    }
                }) { Text("Поиск RAG") }
            }
            if (settings.moduleGraftEnabled && (only == null || only == "graft")) {
                MotionOutlinedButton(enabled = !busy && query.isNotBlank(), onClick = {
                    busy = true
                    scope.launch {
                        output = runCatching {
                            val res = client.graftQuery(query)
                            if (res.matches.isEmpty()) "В графе Graft совпадений не найдено."
                            else res.matches.joinToString("\n") { "${it.cardPath}:${it.lineNumber} — ${it.excerpt}" }
                        }.getOrElse { "Ошибка Graft: ${it.message}" }
                        busy = false
                    }
                }) { Text("Код-граф Graft") }
            }
            if (settings.moduleWebSearchEnabled && (only == null || only == "web")) {
                MotionOutlinedButton(enabled = !busy && query.isNotBlank(), onClick = {
                    busy = true
                    scope.launch {
                        output = runCatching {
                            if (query.trim().startsWith("http://") || query.trim().startsWith("https://")) {
                                val page = client.webFetch(query.trim())
                                "${page.title} (${page.url})\n\n${page.text.take(4000)}"
                            } else {
                                val res = client.webSearch(query.trim(), 5)
                                res.results.joinToString("\n\n") { "${it.title}\n${it.url}\n${it.snippet}" }
                            }
                        }.getOrElse { "Ошибка Web: ${it.message}" }
                        busy = false
                    }
                }) { Text("Web Search / Fetch") }
            }
            if (settings.moduleKvCacheEnabled && activeModelId != null && (only == null || only == "kv")) {
                MotionOutlinedButton(enabled = !busy, onClick = {
                    busy = true
                    scope.launch {
                        runCatching {
                            client.saveKvSnapshot(activeModelId, activeChatId, query.ifBlank { "Контекст чата" })
                        }.onSuccess { snap ->
                            onToast("KV-снимок «${snap.name}» сохранён (${snap.tokenCount} токенов)")
                            output = "Сохранён KV-снимок: ${snap.name} (${snap.tokenCount} токенов)"
                        }.onFailure {
                            output = "Не удалось сохранить KV-снимок: ${it.message}"
                        }
                        busy = false
                    }
                }) { Text("Сохранить KV-снимок") }
            }
        }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth(), color = colors.accentDecorative)
        if (output.isNotBlank()) {
            Text(output.take(3000), color = colors.textPrimary, fontSize = 12.sp)
            MotionButton(onClick = {
                onInsertToDraft(output.take(10_000))
                onClose()
            }) {
                Icon(MindIcons.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Вставить в черновик чата")
            }
        }
    }
}
