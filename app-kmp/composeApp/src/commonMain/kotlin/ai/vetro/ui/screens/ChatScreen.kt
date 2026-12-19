package ai.vetro.ui.screens

import ai.vetro.*
import ai.vetro.ui.components.*
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.*
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import ai.vetro.AppMeta
import ai.vetro.ToolKind
import ai.vetro.copyToClipboard
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatSession
import ai.vetro.model.RunningModelInfo
import ai.vetro.model.cloudName
import ai.vetro.model.isRemoteGpu
import ai.vetro.ui.components.VetroGlassPopover
import ai.vetro.ui.components.VetroIconAction
import ai.vetro.ui.components.VetroMessageRenderer
import ai.vetro.ui.components.VetroSectionLabel
import ai.vetro.ui.components.VetroStatusPill
import ai.vetro.ui.components.VetroSurfaceCard
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import ai.vetro.ui.theme.VetroStack
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex

/**
 * Vetro Fixik–inspired Chat Screen for Vetro Mind:
 * - Centered editorial reading column (maxWidth 780dp) over the atmospheric canvas
 * - Calm welcome card with 3 interactive starter rows + chevrons when empty
 * - Neutral Vetro Fixik user & assistant bubbles with 1px hairline rim, leading avatar, copy & TTS actions
 * - Floating frosted glass composer dock (24dp continuous corners) with size-morphed model selector popover,
 *   generation parameters popover, tools/modules integration, and circular Vetro Azure send/stop button.
 */
@Composable
internal fun ChatScreen(
    client: ai.vetro.net.VetroHostClient,
    voiceEnabled: Boolean,
    enableVoice: suspend () -> Unit,
    notify: (String) -> Unit,
    speed: Double?,
    effort: Int,
    onEffort: (Int) -> Unit,
    onEditChat: (String, String?, Boolean?) -> Unit,
    toolsEnabled: Boolean,
    onPlanTool: (suspend (String) -> String)?,
    onSaveTool: suspend (String) -> Unit,
    chats: List<ChatSession>,
    selectedChatId: String?,
    messages: List<ChatMessageRecord>,
    streamingReply: String,
    isStreaming: Boolean,
    onStopGeneration: (() -> Unit)?,
    runningModels: List<RunningModelInfo>,
    selectedModelId: String?,
    onSelectModel: (String) -> Unit,
    onCreateChat: () -> Unit,
    onSelectChat: (String) -> Unit,
    onDeleteChat: (String) -> Unit,
    onSendMessage: (text: String, temperature: Float, topP: Float, maxTokens: Int) -> Unit,
    onInsertRendererDemo: () -> Unit,
    modulesSheet: (@Composable (only: String?, close: () -> Unit, insert: (String) -> Unit) -> Unit)? = null,
    moduleItems: List<Pair<String, String>> = emptyList(),
    localHost: Boolean = false,
    onSpeakMessage: ((String) -> Unit)? = null,
    backdrop: VetroBackdropState = rememberVetroBackdrop(),
    compactMode: Boolean = false,
    onOpenModels: (() -> Unit)? = null,
    run: ai.vetro.model.AgentRun? = null,
    runText: String = "",
    runThink: String = "",
    usage: ai.vetro.model.AgentUsage? = null,
    agentMode: Boolean = false,
    onAgentMode: (Boolean) -> Unit = {},
    onRetry: () -> Unit = {},
    onAnswer: (kotlinx.serialization.json.JsonObject) -> Unit = {},
    onCheck: (String, Int, Boolean) -> Unit = { _, _, _ -> },
    installedModels: List<ai.vetro.model.ModelRecord> = emptyList(),
    activeRuns: List<ai.vetro.model.AgentRunBrief> = emptyList(),
    /** Text of a message that could not be sent. It goes back into the field. */
    unsent: String? = null,
) {
    val working = isStreaming || run != null
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }

    val cloudProvider = selectedModelId
        ?.substringBefore(':')
        ?.takeIf { it in listOf("vast", "runpod", "tpu", "colab") }
        ?.let(::cloudName)

    var inputText by remember { mutableStateOf("") }
    var temperature by remember(selectedModelId) { mutableStateOf(0.7f) }
    var topP by remember(selectedModelId) { mutableStateOf(0.9f) }
    // 0 leaves the length to the model and its context.
    var maxTokens by remember(selectedModelId) { mutableIntStateOf(0) }

    var showModelPopover by remember { mutableStateOf(false) }
    val en = strings.langCode == "en"
    val scope = rememberCoroutineScope()
    val session = chats.firstOrNull { it.id == selectedChatId }
    var rename by remember(selectedChatId) { mutableStateOf<String?>(null) }
    var showMenu by remember { mutableStateOf(false) }
    var showContext by remember { mutableStateOf(false) }
    var plus by remember { mutableStateOf(false) }
    var composerHeight by remember { mutableStateOf(66.dp) }
    val capacity = usage?.context?.takeIf { it > 0 } ?: runningModels.firstOrNull { it.modelId == selectedModelId }?.contextLength?.takeIf { it > 0 }
    val historySize = remember(messages) { messages.filter { it.role != "tool" }.sumOf { estimateTokens(readable(it.content)) + 4 } }
    val measured = usage?.used?.takeIf { it > 0 }
    val used = (measured ?: (historySize + estimateTokens(streamingReply))) + estimateTokens(inputText)
    val percent = contextPercent(used, capacity)
    var recording by remember { mutableStateOf(false) }
    var finishRecording by remember { mutableStateOf(false) }
    var busyVoice by remember { mutableStateOf(false) }
    var installVoice by remember { mutableStateOf<Boolean?>(null) }
    LaunchedEffect(unsent) { if (unsent != null && inputText.isBlank()) inputText = unsent }
    fun insert(text: String) { inputText = if (inputText.isBlank()) text else "$inputText\n$text" }
    val pending = remember { mutableStateListOf<PendingAttachment>() }
    fun attachFile(file: PickedFile) {
        val item = PendingAttachment(file.name, file.size)
        pending.add(item)
        item.job = scope.launch {
            try {
                item.ref = deliverAttachment(client, file, localHost)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                item.error = e.message ?: "Не удалось передать файл"
                notify(item.error.orEmpty())
            } finally {
                runCatching { file.file.delete() }
            }
        }
    }
    val media = rememberChatMedia(::insert, notify, ::attachFile) {
        if (!recording && !busyVoice) scope.launch {
            finishRecording = false
            recording = true
            try {
                val audio = recordVoice { finishRecording }
                recording = false
                busyVoice = true
                val text = client.transcribe(audio)
                if (text.isBlank()) notify("Речь не распознана") else insert(text)
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                notify(e.message ?: "Ошибка диктовки")
            } finally { recording = false; busyVoice = false }
        }
    }
    fun requestVoice() {
        scope.launch {
            busyVoice = true
            val status = runCatching { client.voiceStatus() }.onFailure { notify(it.message ?: "Whisper недоступен") }.getOrNull()
            busyVoice = false
            if (status != null) {
                if (!status.asrReady || !voiceEnabled) installVoice = !status.asrReady
                else media.microphone()
            }
        }
    }
    installVoice?.let { download ->
        CollectionSheet(if (download) "Скачать Whisper?" else "Включить диктовку?", { installVoice = null }) {
            Text(if (download) "На хосте будет включён голосовой модуль и установлен faster-whisper с моделью small. Для установки нужен uv."
                else "Включить голосовой модуль на хосте для распознавания речи?", color = colors.textPrimary)
            Text("Аудио отправляется на подключённый хост. До 40 секунд за запись.", color = colors.textSecondary)
            VetroPrimaryButton(text = if (download) "Включить и скачать" else "Включить", onClick = {
                installVoice = null
                busyVoice = true
                scope.launch {
                    try {
                        if (!voiceEnabled) enableVoice()
                        if (download) client.installVoiceComponent("asr")
                        notify("Whisper готов. Нажмите микрофон для записи.")
                    } catch (e: Exception) { notify(e.message ?: "Не удалось включить Whisper") }
                    finally { busyVoice = false }
                }
            })
        }
    }
    if (rename != null && session != null) {
        CollectionSheet(if (en) "Rename" else "Переименовать чат", { rename = null }) {
            SpringyOutlinedField(rename.orEmpty(), { rename = it.take(160) }, Modifier.fillMaxWidth(), singleLine = true)
            VetroPrimaryButton(text = strings.save, enabled = !rename.isNullOrBlank(), onClick = {
                onEditChat(session.id, rename?.trim(), null)
                rename = null
            })
        }
    }
    if (showContext) CollectionSheet(if (en) "Context" else "Контекст", { showContext = false }) {
        Text("≈ $used / " + (capacity?.toString() ?: "—") + (percent?.let { "   ·   $it%" } ?: ""), color = colors.textPrimary)
        Text(if (capacity == null) "Выберите запущенную модель с заданным размером контекста."
            else if (measured != null) "Число от движка. Когда контекст почти заполнен, старые сообщения сжимаются в краткое изложение."
            else "Оценка по тексту диалога и черновика. Точное число придёт от движка после первого ответа.",
            color = colors.textSecondary)
    }
    if (showModelPopover) CollectionSheet(strings.selectModel, { showModelPopover = false }) {
        runningModels.forEach { model ->
            MenuAction(MindIcons.Models, model.modelName + if (en) " · running" else " · запущена", selectedModelId == model.modelId) { onSelectModel(model.modelId) }
        }
        installedModels.filter { m -> runningModels.none { it.modelId == m.id } }.forEach { model ->
            MenuAction(MindIcons.Models, model.displayName, selectedModelId == model.id) { onSelectModel(model.id) }
        }
        if (onOpenModels != null) MenuAction(MindIcons.Add, if (en) "Model store" else "Магазин моделей") {
            showModelPopover = false; onOpenModels()
        }
        if (selectedModelId != null) {
            ReaderSlider(effort.toFloat(), { onEffort(it.toInt()) }, 0f..3f,
                effort = listOf("Auto", "Low", "Medium", "High")[effort], label = "Effort")
            Text(if (en) "For models supporting reasoning_effort. Auto uses model defaults."
                else "Для моделей с поддержкой reasoning_effort. Auto оставляет выбор движку.",
                color = colors.textMuted, fontSize = 12.sp)
            Text("Temperature   ·   %.2f".format(temperature), color = colors.textPrimary)
            ReaderSlider(temperature, { temperature = it }, 0f..1.5f, label = "Temperature")
            Text("Top-P   ·   %.2f".format(topP), color = colors.textPrimary)
            ReaderSlider(topP, { topP = it }, .1f..1f, label = "Top-P")
            Text("Max tokens   ·   " + if (maxTokens == 0) "Auto" else "$maxTokens", color = colors.textPrimary)
            ReaderSlider(maxTokens.toFloat(), { maxTokens = it.toInt().let { n -> if (n < 256) 0 else n / 64 * 64 } }, 0f..16384f, label = "Max tokens")
        }
    }
    var showHistorySheet by remember { mutableStateOf(false) }
    var showToolsChooser by remember { mutableStateOf(false) }
    var showModulesSheet by remember { mutableStateOf(false) }
    var modulesFocus by remember { mutableStateOf<String?>(null) }
    var activeTool by remember { mutableStateOf<ToolKind?>(null) }

    val listState = rememberLazyListState()
    // The end stays in view until the reader scrolls up, and again once they come back to it.
    var stick by remember(selectedChatId) { mutableStateOf(true) }
    // A card was on screen: once it is answered the chat follows the work again.
    var hadCard by remember(selectedChatId) { mutableStateOf(false) }
    LaunchedEffect(listState, selectedChatId) {
        snapshotFlow { Triple(listState.isScrollInProgress, listState.canScrollForward, listState.lastScrolledBackward) }.collect { (moving, more, back) ->
            if (!more) stick = true else if (moving && back) stick = false
        }
    }
    LaunchedEffect(messages.size, streamingReply.length, runText.length, run?.steps, run?.pending, run?.status, selectedChatId) {
        val target = messages.size + if (streamingReply.isNotEmpty() || working) 1 else 0
        if (run?.pending == null && hadCard) { stick = true; hadCard = false } else if (run?.pending != null) hadCard = true
        if (target > 0 && stick) runCatching { listState.scrollToItem(target - 1, 1_000_000) }
    }

    val activeModelLabel = remember(selectedModelId, runningModels, installedModels, cloudProvider) {
        val running = runningModels.firstOrNull { it.modelId == selectedModelId }
        when {
            running != null -> running.modelName
            selectedModelId != null && installedModels.any { it.id == selectedModelId } -> installedModels.first { it.id == selectedModelId }.displayName
            cloudProvider != null -> "$cloudProvider · ${selectedModelId.substringAfter(':')}"
            selectedModelId != null -> selectedModelId
            else -> null
        }
    }

    fun submitInput() {
        val typed = inputText.trim()
        val ready = pending.filter { it.ref != null }
        if ((typed.isEmpty() && ready.isEmpty()) || busyVoice || recording) return
        if (run?.pending != null) { notify(if (en) "Answer on the card above" else "Модель ждёт ответа на карточке"); return }
        if (working) return
        if (pending.any { it.ref == null && it.error == null }) { notify(if (en) "Wait for the upload to finish" else "Дождитесь окончания загрузки"); return }
        if (selectedModelId == null) { showModelPopover = true; return }
        val text = (ready.joinToString(" ") { it.ref!!.marker } + "\n" + typed).trim()
        inputText = ""
        pending.clear()
        stick = true
        onSendMessage(text, temperature, topP, maxTokens)
    }

    // Sub-sheets
    if (showModulesSheet && modulesSheet != null) {
        modulesSheet(modulesFocus, { showModulesSheet = false }) { inserted ->
            inputText = if (inputText.isBlank()) inserted else "$inputText\n\n$inserted"
        }
    }
    if (showToolsChooser) {
        CollectionSheet(strings.quickTools, { showToolsChooser = false }) {
            ToolChoices { kind ->
                showToolsChooser = false
                activeTool = kind
            }
        }
    }
    activeTool?.let { kind ->
        ToolSheet(
            kind = kind,
            initial = inputText,
            generate = onPlanTool,
            close = { activeTool = null },
            insert = { inserted -> inputText = if (inputText.isBlank()) inserted else "$inputText\n\n$inserted" },
            save = onSaveTool,
        )
    }
    if (showHistorySheet) {
        CollectionSheet(strings.navChat, { showHistorySheet = false }) {
            VetroSurfaceCard(contentPadding = PaddingValues(8.dp)) {
                if (chats.isEmpty()) {
                    Text(
                        strings.noChatsYet,
                        color = colors.textMuted,
                        fontSize = 13.sp,
                        modifier = Modifier.padding(12.dp),
                    )
                } else {
                    chats.sortedByDescending { it.pinned }.forEach { session ->
                        val isSelected = session.id == selectedChatId
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(VetroRadii.Row))
                                .background(if (isSelected) colors.fillSelected else Color.Transparent)
                                .vetroClickable(
                                    shape = RoundedCornerShape(VetroRadii.Row),
                                    hoverColor = colors.fillHover,
                                    pressColor = colors.fillPressed,
                                    onClick = {
                                        onSelectChat(session.id)
                                        showHistorySheet = false
                                    },
                                )
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                                if (session.pinned) Icon(Icons.Outlined.PushPin, "Закреплено", Modifier.padding(end = 8.dp).size(17.dp), tint = colors.accentText)
                                Text(
                                text = session.title.ifBlank { strings.newChat },
                                color = colors.textPrimary,
                                fontSize = 14.sp,
                                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Normal,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            activeRuns.firstOrNull { it.chatId == session.id }?.let { active ->
                                Text(if (active.waiting) { if (en) "Needs you" else "Ждёт ответа" } else if (en) "Working" else "Работает",
                                    color = if (active.waiting) colors.onWarning else colors.accentText, fontSize = 12.sp,
                                    modifier = Modifier.background(if (active.waiting) colors.warningSurface else colors.accentSoft, CircleShape).padding(horizontal = 9.dp, vertical = 4.dp))
                            }
                            VetroIconAction(
                                icon = MindIcons.Trash,
                                contentDescription = strings.deleteChat,
                                size = 30.dp,
                                iconSize = 16.dp,
                                onClick = { onDeleteChat(session.id) },
                            )
                        }
                    }
                }
            }
        }
    }

    Box(modifier = Modifier.fillMaxSize()) {
        // 1) Conversation timeline or Vetro Fixik welcome empty state
        val bottomClearance = composerHeight + if (compactMode) 105.dp else 36.dp
        val topClearance = 84.dp

        // Only record the timeline. A glass node must never sample its own ancestor.
        ai.vetro.ui.theme.VetroAtmosphericCanvas(Modifier.vetroBackdropSource(backdrop)) {
        if (messages.isEmpty() && streamingReply.isEmpty() && !working) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(start = 20.dp, end = 20.dp, top = topClearance, bottom = bottomClearance),
                contentAlignment = Alignment.Center,
            ) {
                VetroWelcomeCard(
                    activeModelLabel = activeModelLabel,
                    onPickStarter = { prompt ->
                        if (selectedModelId != null) {
                            onSendMessage(prompt, temperature, topP, maxTokens)
                        } else {
                            inputText = prompt
                        }
                    },
                    onOpenModels = onOpenModels,
                )
            }
        } else {
            val chatActions = remember(client, localHost, selectedChatId, selectedModelId, temperature, topP, maxTokens, working) {
                ChatActions(client, localHost, notify, send = { text -> if (!working) onSendMessage(text, temperature, topP, maxTokens) },
                    retry = onRetry, answer = onAnswer, check = onCheck)
            }
            CompositionLocalProvider(LocalChatActions provides chatActions) {
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(
                    start = if (compactMode) 14.dp else 28.dp,
                    end = if (compactMode) 14.dp else 28.dp,
                    top = topClearance,
                    bottom = bottomClearance,
                ),
                verticalArrangement = Arrangement.spacedBy(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                items(messages, key = { it.id }) { msg ->
                    Box(modifier = Modifier.animateItem(placementSpec = MotionTokens.springObject()).widthIn(max = 780.dp).fillMaxWidth()) {
                        if (msg.role == "user") {
                            VetroUserBubble(text = msg.content)
                        } else {
                            val place = remember(msg.id, selectedChatId, messages.size, working) {
                                MessageScope(msg.id, selectedChatId.orEmpty(), last = !working && msg.id == messages.last().id)
                            }
                            CompositionLocalProvider(LocalMessage provides place) {
                                VetroAssistantBubble(text = msg.content, isStreaming = false, onSpeak = onSpeakMessage, wide = compactMode)
                            }
                        }
                    }
                }
                if (isStreaming || streamingReply.isNotEmpty()) {
                    item(key = "__streaming__") {
                        Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                            VetroAssistantBubble(
                                text = streamingReply,
                                isStreaming = isStreaming,
                                onSpeak = null,
                                wide = compactMode,
                            )
                        }
                    }
                }
                if (run != null) item(key = "__run__") {
                    Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                        val place = remember(run.chatId) { MessageScope(null, run.chatId, last = false) }
                        CompositionLocalProvider(LocalMessage provides place) {
                            AssistantFrame(compactMode) {
                                LiveSteps(run, runThink, writing = runText.isNotBlank())
                                if (runText.isNotBlank()) SelectionContainer { VetroMessageRenderer(runText, streaming = true) }
                                run.pending?.let { card ->
                                    // A long form opens at its title, not at its last field.
                                    val top = remember(card) { BringIntoViewRequester() }
                                    Box(Modifier.bringIntoViewRequester(top)) { DecisionCard(card) }
                                    val focus = LocalFocusManager.current
                                    LaunchedEffect(card) {
                                        // The keyboard left open after sending would cover the card.
                                        focus.clearFocus()
                                        delay(120)
                                        with(density) { top.bringIntoView(Rect(0f, -110.dp.toPx(), 1f, 60.dp.toPx())) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            }
        }

        }

        // Invisible scrim for size-morphed popovers (drawn inside screen, never separate window!)
        val shape = RoundedCornerShape(30.dp)
        val bubble = Modifier.vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, colors.isDark)
        Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            VetroIconAction(Icons.Rounded.History, strings.chatsHistory, { showHistorySheet = true },
                modifier = bubble, size = 48.dp, iconSize = 22.dp, enabled = !isStreaming)
            Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                val left = RoundedCornerShape(25.dp, 13.dp, 13.dp, 25.dp)
                val right = RoundedCornerShape(13.dp, 25.dp, 25.dp, 13.dp)
                Box(Modifier.size(width = 60.dp, height = 50.dp)
                    .vetroFrostedGlass(backdrop, left, GlassSurfaceKind.Dock, colors.isDark)
                    .vetroClickable(shape = left, onClick = { showContext = true })
                    .semantics { contentDescription = percent?.let { "Контекст ≈ $it%" } ?: "Контекст неизвестен" },
                    contentAlignment = Alignment.Center) {
                    val arc by animateFloatAsState((percent ?: 0) * 3.6f, MotionTokens.springObject(), label = "context")
                    Canvas(Modifier.size(36.dp)) {
                        val stroke = Stroke(3.dp.toPx(), cap = StrokeCap.Round)
                        drawArc(colors.textMuted.copy(.28f), -90f, 360f, false, style = stroke)
                        if (arc > 0) drawArc(if (arc > 324f) colors.danger else colors.accentText, -90f, arc, false, style = stroke)
                    }
                    Text(percent?.toString() ?: "–", fontSize = 13.sp, fontWeight = FontWeight.Bold, color = colors.textPrimary)
                }
                Box {
                    VetroIconAction(Icons.Rounded.MoreVert, "Меню чата", { showMenu = true },
                        modifier = Modifier.vetroFrostedGlass(backdrop, right, GlassSurfaceKind.Dock, colors.isDark),
                        size = 50.dp, iconSize = 23.dp, shape = right)
                    ChatMenu(showMenu, { showMenu = false }) {
                        MenuAction(MindIcons.Edit, strings.newChat) { showMenu = false; if (!isStreaming) onCreateChat() }
                        if (session != null) {
                            MenuAction(Icons.Outlined.DriveFileRenameOutline, if (en) "Rename" else "Переименовать") {
                                showMenu = false
                                rename = session.title
                            }
                            MenuAction(Icons.Outlined.PushPin, if (session.pinned) {
                                if (en) "Unpin" else "Открепить"
                            } else if (en) "Pin" else "Закрепить") {
                                showMenu = false
                                onEditChat(session.id, null, !session.pinned)
                            }
                            MenuAction(Icons.Outlined.Share, if (en) "Share Markdown" else "Поделиться") {
                                showMenu = false
                                val rows = if (streamingReply.isBlank()) messages else messages + ChatMessageRecord(
                                    "partial", session.id, "assistant", streamingReply)
                                media.share(transcriptName(session.title), transcript(session.title, rows))
                            }
                        }
                    }
                }
            }
        }

        Column(Modifier.align(Alignment.BottomCenter).widthIn(max = 780.dp).fillMaxWidth()
            .padding(horizontal = 12.dp).padding(bottom = if (compactMode) 86.dp else 16.dp)
            .onSizeChanged { composerHeight = with(density) { it.height.toDp() } },
            horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
            if (agentMode) Row(Modifier.then(bubble).vetroClickable(CircleShape, hoverColor = colors.fillHover) { onAgentMode(false) }
                .semantics(mergeDescendants = true) { contentDescription = if (en) "Agent mode on, tap to turn off" else "Режим агента включён, нажмите, чтобы выключить" }
                .padding(start = 11.dp, end = 10.dp, top = 7.dp, bottom = 7.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(Icons.Outlined.SmartToy, null, Modifier.size(15.dp), tint = colors.accentText)
                Text(if (en) "Agent" else "Агент", color = colors.accentText, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)
                Icon(MindIcons.Close, null, Modifier.size(11.dp), tint = colors.textMuted)
            }
            Spacer(Modifier.weight(1f))
            if (speed != null || recording || busyVoice) {
                val value = when {
                    recording -> if (en) "Recording · tap to stop" else "Идёт запись · нажмите для остановки"
                    busyVoice -> if (en) "Whisper · processing…" else "Whisper · обработка…"
                    else -> (if (en) "≈ %.1f tok/s" else "≈ %.1f ток/с").format(java.util.Locale.ROOT, speed).let { if (en) it else it.replace('.', ',') }
                }
                Text(value, color = colors.textPrimary, fontSize = 12.sp,
                    modifier = Modifier.then(bubble).vetroClickable(shape = CircleShape, enabled = recording,
                        onClick = { finishRecording = true }).padding(horizontal = 13.dp, vertical = 7.dp))
            }
            }
            if (pending.isNotEmpty()) Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.End)) {
                pending.toList().forEach { item ->
                    AttachmentChip(item) { item.job?.cancel(); pending.remove(item) }
                }
            }
            Row(Modifier.fillMaxWidth().vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Dock, colors.isDark)
                .animateContentSize(MotionTokens.springSurface()).padding(7.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Box {
                    VetroIconAction(MindIcons.Add, strings.attachFiles, { plus = true },
                        modifier = Modifier.background(colors.card, CircleShape), size = 42.dp, iconSize = 23.dp)
                    ChatMenu(plus, { plus = false }) {
                        MenuAction(Icons.Outlined.SmartToy, if (en) "Agent: files and commands" else "Агент: файлы и команды", agentMode) { plus = false; onAgentMode(!agentMode) }
                        media.camera?.let { camera ->
                            MenuAction(Icons.Outlined.PhotoCamera, if (en) "Camera" else "Камера") { plus = false; camera() }
                        }
                        MenuAction(Icons.Outlined.Image, if (en) "Photo" else "Фото") { plus = false; media.photo() }
                        MenuAction(MindIcons.File, if (en) "Files" else "Файлы") { plus = false; media.pick() }
                        if (modulesSheet != null || toolsEnabled) HorizontalDivider(color = colors.separator)
                        if (modulesSheet != null && moduleItems.isNotEmpty()) MenuGroup(Icons.Outlined.Extension,
                            if (en) "Modules" else "Модули") {
                            moduleItems.forEach { (id, title) ->
                                SubMenuAction(title) { plus = false; modulesFocus = id; showModulesSheet = true }
                            }
                        } else if (modulesSheet != null) MenuAction(Icons.Outlined.Extension, if (en) "Modules" else "Модули") {
                            plus = false; modulesFocus = null; showModulesSheet = true
                        }
                        if (toolsEnabled) MenuGroup(MindIcons.Code, strings.quickTools) {
                            ToolKind.entries.forEach { kind ->
                                SubMenuAction(kind.label) { plus = false; activeTool = kind }
                            }
                        }
                    }
                }
                Box(Modifier.weight(1f).padding(horizontal = 4.dp, vertical = 7.dp), contentAlignment = Alignment.CenterStart) {
                    if (inputText.isEmpty()) Text(if (en) "Message" else "Сообщение", color = colors.textMuted,
                        fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    BasicTextField(inputText, { inputText = it }, maxLines = 5, cursorBrush = SolidColor(colors.accentText),
                        textStyle = TextStyle(color = colors.textPrimary, fontSize = 15.sp, lineHeight = 21.sp),
                        modifier = Modifier.fillMaxWidth().onPreviewKeyEvent {
                            if (!compactMode && it.type == KeyEventType.KeyDown && it.key == Key.Enter && !it.isShiftPressed) {
                                submitInput()
                                true
                            } else false
                        })
                }
                VetroIconAction(MindIcons.Models, activeModelLabel ?: strings.selectModel, { showModelPopover = true },
                    size = 42.dp, iconSize = 22.dp, enabled = !working,
                    tint = if (activeModelLabel != null) colors.accentText else colors.textPrimary)
                val stop = working || recording
                val send = !stop && (inputText.isNotBlank() || pending.any { it.ref != null })
                val fill by androidx.compose.animation.animateColorAsState(when {
                    stop -> colors.dangerActionFill
                    send -> colors.actionFill
                    else -> colors.card
                }, MotionTokens.springSurface(), label = "composerAction")
                Box(Modifier.size(44.dp).background(fill, CircleShape).vetroClickable(shape = CircleShape,
                    enabled = !busyVoice, onClick = {
                        when {
                            recording -> finishRecording = true
                            working -> onStopGeneration?.invoke()
                            send -> submitInput()
                            else -> requestVoice()
                        }
                    }), contentAlignment = Alignment.Center) {
                    androidx.compose.animation.Crossfade(when { stop -> 0; send -> 1; else -> 2 },
                        animationSpec = MotionTokens.tweenFast(), label = "microphone") { action ->
                        when (action) {
                            0 -> Icon(Icons.Rounded.Stop, strings.sendingStop, tint = Color.White)
                            1 -> Icon(MindIcons.Send, if (en) "Send" else "Отправить", tint = colors.onActionFill)
                            else -> Icon(Icons.Outlined.Mic, "Микрофон", tint = colors.textPrimary)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun VetroWelcomeCard(
    activeModelLabel: String?,
    onPickStarter: (String) -> Unit,
    onOpenModels: (() -> Unit)?,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()

    Column(
        Modifier.widthIn(max = 520.dp).fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(MindIcons.Spark, null, tint = colors.accentText, modifier = Modifier.size(38.dp))
        Text(strings.chatWelcomeHeadline, color = colors.textPrimary, fontSize = 31.sp,
            lineHeight = 36.sp, letterSpacing = (-.8).sp, fontWeight = FontWeight.SemiBold)
        if (activeModelLabel == null && onOpenModels != null) {
            Row(Modifier.fillMaxWidth().vetroClickable(CircleShape, onClick = onOpenModels)
                .padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(strings.openModelsHub, color = colors.accentText, fontSize = 15.sp)
                Icon(MindIcons.Right, null, tint = colors.accentText, modifier = Modifier.size(18.dp))
            }
        } else if (activeModelLabel != null) {
            Text(activeModelLabel, color = colors.textSecondary, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        Spacer(Modifier.height(4.dp))
        StarterPromptRow(MindIcons.Pipeline, strings.chatStarter1) { onPickStarter(strings.chatStarter1) }
        StarterPromptRow(MindIcons.Code, strings.chatStarter2) { onPickStarter(strings.chatStarter2) }
        StarterPromptRow(MindIcons.File, strings.chatStarter3) { onPickStarter(strings.chatStarter3) }
        Text(strings.chatWelcomeFooter, color = colors.textMuted, fontSize = 12.sp, lineHeight = 16.sp,
            modifier = Modifier.padding(start = 6.dp, top = 4.dp))
    }
}

@Composable
private fun StarterPromptRow(
    icon: ImageVector,
    text: String,
    onClick: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val shape = RoundedCornerShape(20.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.card, shape)
            .vetroClickable(
                shape = shape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.985f,
                onClick = onClick,
            )
            .heightIn(min = 62.dp).padding(horizontal = 16.dp, vertical = 13.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, tint = colors.textSecondary, modifier = Modifier.size(18.dp))
        Text(
            text = text,
            color = colors.textPrimary,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.weight(1f),
        )
        Icon(MindIcons.Right, null, tint = colors.textMuted, modifier = Modifier.size(16.dp))
    }
}

@Composable
private fun VetroUserBubble(text: String) {
    val colors = LocalVetroColors.current
    val bubbleShape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 6.dp, bottomStart = 18.dp)
    Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
        SelectionContainer {
            Box(
                modifier = Modifier
                    .widthIn(max = 520.dp)
                    .clip(bubbleShape)
                    .background(colors.bubbleUser, bubbleShape)
                    .padding(horizontal = 15.dp, vertical = 10.dp),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    splitMedia(text).forEach { part ->
                        when (part) {
                            is MessagePart.Text -> if (part.text.isNotBlank()) Text(
                                text = part.text.trim(),
                                color = colors.textPrimary,
                                fontSize = 14.sp,
                                lineHeight = 20.sp,
                            )
                            is MessagePart.Media -> Row(
                                Modifier.background(colors.inset, CircleShape).padding(horizontal = 11.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(7.dp),
                            ) {
                                Icon(Icons.Outlined.AttachFile, null, tint = colors.textSecondary, modifier = Modifier.size(15.dp))
                                Text(part.name, color = colors.textPrimary, fontSize = 12.sp, maxLines = 1,
                                    overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 220.dp))
                                if (part.size > 0) Text(formatFileSize(part.size), color = colors.textMuted, fontSize = 11.sp)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun VetroAssistantBubble(
    text: String,
    isStreaming: Boolean,
    onSpeak: ((String) -> Unit)?,
    wide: Boolean = false,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            kotlinx.coroutines.delay(1600)
            copied = false
        }
    }

    AssistantFrame(wide) {
            if (text.isNotEmpty()) {
                SelectionContainer {
                    VetroMessageRenderer(markdown = text)
                }
            }
            if (isStreaming) {
                ThinkingIndicator(strings.thinkingLabel, seed = text.length / 400)
            } else if (text.isNotEmpty()) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    VetroIconAction(
                        icon = if (copied) MindIcons.Check else MindIcons.Copy,
                        contentDescription = strings.copyMessage,
                        size = 28.dp,
                        iconSize = 15.dp,
                        tint = if (copied) colors.onSuccess else colors.textMuted,
                        onClick = {
                            copyToClipboard(readable(text))
                            copied = true
                        },
                    )
                    if (onSpeak != null) {
                        VetroIconAction(
                            icon = Icons.AutoMirrored.Outlined.VolumeUp,
                            contentDescription = "TTS",
                            size = 28.dp,
                            iconSize = 15.dp,
                            tint = colors.textMuted,
                            onClick = { onSpeak(readable(text)) },
                        )
                    }
                }
            }
    }
}

/** The quiet surface an answer sits on. A phone gives the whole width to the content. */
@Composable
private fun AssistantFrame(wide: Boolean, content: @Composable ColumnScope.() -> Unit) {
    val colors = LocalVetroColors.current
    val hairline = with(LocalDensity.current) { 1f.toDp() }
    val shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp, bottomEnd = 20.dp, bottomStart = 6.dp)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.Top) {
        if (!wide) Box(Modifier.size(30.dp).clip(CircleShape).background(colors.accent), contentAlignment = Alignment.Center) {
            Icon(MindIcons.Spark, null, tint = colors.textOnAccent, modifier = Modifier.size(15.dp))
        }
        Column(Modifier.widthIn(max = 720.dp).clip(shape).background(colors.bubbleAssistant, shape).border(hairline, colors.rim, shape)
            .padding(horizontal = if (wide) 13.dp else 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp), content = content)
    }
}

@Composable
private fun ChatMenu(open: Boolean, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    ai.vetro.ui.components.VetroMenu(open, close, Modifier.width(255.dp)) {
        Column(Modifier.padding(horizontal = 8.dp), content = content)
    }
}

internal class PendingAttachment(val name: String, val size: Long) {
    var ref by mutableStateOf<MediaRef?>(null)
    var error by mutableStateOf<String?>(null)
    var job: kotlinx.coroutines.Job? = null
}

internal fun formatFileSize(bytes: Long): String = when {
    bytes >= 1L shl 20 -> "%.1f МБ".format(bytes / 1048576.0)
    bytes >= 1L shl 10 -> "${bytes shr 10} КБ"
    else -> "$bytes Б"
}

@Composable
private fun AttachmentChip(item: PendingAttachment, remove: () -> Unit) {
    val c = LocalVetroColors.current
    val failed = item.error != null
    Row(
        Modifier.background(if (failed) c.dangerSurface else c.card, CircleShape).padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        if (item.ref == null && !failed) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.accentText)
        else Icon(if (failed) MindIcons.Close else MindIcons.Check, null, Modifier.size(14.dp),
            tint = if (failed) c.onDanger else c.onSuccess)
        Text(item.name, color = if (failed) c.onDanger else c.textPrimary, fontSize = 12.sp, maxLines = 1,
            overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 170.dp))
        Text(formatFileSize(item.size), color = c.textMuted, fontSize = 11.sp)
        VetroIconAction(MindIcons.Close, "Убрать", remove, size = 30.dp, iconSize = 14.dp, shape = CircleShape)
    }
}
