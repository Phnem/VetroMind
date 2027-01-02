package ai.vetro.ui.screens

import ai.vetro.ui.design.PaneShape
import ai.vetro.ui.design.pane
import ai.vetro.ui.design.inDesign
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.card
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.SwappingIcon
import ai.vetro.ui.design.dissolving
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.CircularProgressIndicator
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.*
import ai.vetro.ui.components.*
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.semantics.*
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.gestures.animateScrollBy
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import ai.vetro.AppMeta
import ai.vetro.ToolKind
import ai.vetro.copyToClipboard
import ai.vetro.model.ApiAccount
import ai.vetro.model.chatModels
import ai.vetro.model.chatModel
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
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.TextFieldValue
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
    shows: ShowDesk? = null,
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
    backdrop: VetroBackdropState = rememberVetroBackdrop(),
    compactMode: Boolean = false,
    onOpenModels: (() -> Unit)? = null,
    effortOf: (String) -> Int = { effort },
    onModelEffort: (String, Int) -> Unit = { _, level -> onEffort(level) },
    onOpenEngine: ((String) -> Unit)? = null,
    run: ai.vetro.model.AgentRun? = null,
    runText: String = "",
    runThink: String = "",
    usage: ai.vetro.model.AgentUsage? = null,
    agentMode: Boolean = false,
    onAgentMode: (Boolean) -> Unit = {},
    onRetry: () -> Unit = {},
    onEditMessage: (messageId: String, newText: String, temperature: Float, topP: Float, maxTokens: Int) -> Unit = { _, _, _, _, _ -> },
    onRegenerateMessage: (messageId: String, model: String, temperature: Float, topP: Float, maxTokens: Int) -> Unit = { _, _, _, _, _ -> },
    onBranch: (String, Int) -> Unit = { _, _ -> },
    promptQueue: ai.vetro.model.PromptQueue = ai.vetro.model.PromptQueue(),
    onQueueAction: (String?) -> Unit = {},
    onHistoryBranch: (ChatSession, String?) -> Unit = { _, _ -> },
    /** The host is not reached yet: the chat shown is the one saved at the last sync, and nothing can be sent. */
    syncing: Boolean = false,
    /** Messages that came in while this device was away. They slide in. */
    arrived: Set<String> = emptySet(),
    /** A search result being opened: the chat scrolls to its message instead of to the end. */
    searchMark: SearchMark? = null,
    onSearchShown: () -> Unit = {},
    switchingBranch: Boolean = false,
    onAnswer: (kotlinx.serialization.json.JsonObject) -> Unit = {},
    onCheck: (String, Int, Boolean) -> Unit = { _, _, _ -> },
    onRefreshMessages: () -> Unit = {},
    installedModels: List<ai.vetro.model.ModelRecord> = emptyList(),
    activeRuns: List<ai.vetro.model.AgentRunBrief> = emptyList(),
    /** Text of a message that could not be sent. It goes back into the field. */
    apiSources: List<ApiAccount> = emptyList(),
    unsent: String? = null,
    onOpenHistory: () -> Unit = {},
    onOpenMcp: (() -> Unit)? = null,
    initialAttachments: List<PendingAttachment> = emptyList(),
    initialQuote: PendingQuote? = null,
    projects: List<ai.vetro.model.ChatProject> = emptyList(),
    projectId: String? = null,
    onProjects: () -> Unit = {},
    onNewInProject: (String) -> Unit = {},
    drafts: ChatDrafts = remember(client.baseUrl) { ChatDrafts() },
    /** Messages whose files are still uploading; the owner sends each one when they arrive. */
    uploading: List<WaitingMessage> = emptyList(),
    onSendWhenUploaded: (WaitingMessage, Float, Float, Int) -> Unit = { _, _, _, _ -> },
    onCancelWaiting: (WaitingMessage) -> Unit = {},
    /** Outlives this screen, so that leaving the chat does not break an upload off. */
    uploadScope: kotlinx.coroutines.CoroutineScope? = null,
    pipelines: List<ai.vetro.model.PipelineRecord> = emptyList(),
    /** The pipeline this chat belongs to: it answers instead of a picked model. */
    activePipeline: String? = null,
    onOpenPipeline: (String) -> Unit = {},
) {
    val pipeline = activePipeline?.let { id -> pipelines.firstOrNull { it.id == id } }
    val pipelineName = pipeline?.name ?: activePipeline?.let { if (vetroStrings().langCode == "en") "deleted" else "удалён" }
    val working = isStreaming || run != null
    val busyChat = working || promptQueue.items.isNotEmpty()
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val next = isNext

    val cloudProvider = selectedModelId
        ?.substringBefore(':')
        ?.takeIf { it in listOf("vast", "runpod", "tpu", "colab") }
        ?.let(::cloudName)

    val project = projects.firstOrNull { it.id == projectId }
    val normal = drafts.forChat(selectedChatId, projectId)
    remember(drafts) {
        if (unsent != null && normal.text.value.isBlank()) normal.restore(unsent)
        normal.files.addAll(initialAttachments)
        if (initialQuote != null) normal.quote.value = initialQuote
        Unit
    }
    var editingMessage by remember(drafts, normal) { mutableStateOf<ChatMessageRecord?>(null) }
    val editDraft = remember(drafts, normal) { ChatDraft() }
    DisposableEffect(editDraft) { onDispose { editDraft.discard() } }
    val draft = if (editingMessage == null) normal else editDraft
    var inputText by draft.text
    var pendingQuote by draft.quote
    val pending = draft.files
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
    var canvas by remember(selectedChatId) { mutableStateOf(false) }
    val completedArtifacts = remember(messages) { artifacts(messages) }
    val liveArtifacts = remember(runText, streamingReply) { streamingArtifacts(runText.ifBlank { streamingReply }) }
    val artifacts = completedArtifacts + liveArtifacts
    var showContext by remember { mutableStateOf(false) }
    var plus by remember { mutableStateOf(false) }
    var composerHeight by remember { mutableStateOf(66.dp) }
    val external = remember(apiSources, selectedModelId) { apiSources.chatModel(selectedModelId) }
    val currentUsage = usage?.takeIf { messages.lastOrNull()?.modelId == selectedModelId }
    val capacity = external?.second?.context?.takeIf { it > 0 }
        ?: currentUsage?.context?.takeIf { it > 0 } ?: runningModels.firstOrNull { it.modelId == selectedModelId }?.contextLength?.takeIf { it > 0 }
    val historySize = remember(messages) { messages.filter { it.role != "tool" }.sumOf { estimateTokens(readable(it.content)) + 4 } }
    val measured = currentUsage?.used?.takeIf { it > 0 }
    var confirmRegenerate by remember(selectedChatId) { mutableStateOf<ChatMessageRecord?>(null) }
    val pendingTokens = pending.sumOf { it.inlineText?.let(::estimateTokens) ?: 0 } +
        (pendingQuote?.excerpt?.let(::estimateTokens) ?: 0)
    val used = (measured ?: (historySize + estimateTokens(streamingReply))) + estimateTokens(inputText) + pendingTokens
    val percent = contextPercent(used, capacity)
    val lang = if (en) "en" else "ru"
    val voiceScope = key(selectedChatId, lang, client.baseUrl) { rememberCoroutineScope() }
    var recording by remember(voiceScope) { mutableStateOf(false) }
    var finishRecording by remember(voiceScope) { mutableStateOf(false) }
    var busyVoice by remember(voiceScope) { mutableStateOf(false) }
    var processing by remember(voiceScope) { mutableStateOf(false) }
    var voiceJob by remember(voiceScope) { mutableStateOf<kotlinx.coroutines.Job?>(null) }
    var level by remember(voiceScope) { mutableFloatStateOf(0f) }
    var heard by remember(voiceScope) { mutableStateOf("") }
    var installVoice by remember(voiceScope) { mutableStateOf<ai.vetro.net.VetroHostClient.VoicePack?>(null) }
    fun insert(text: String) { inputText = if (inputText.isBlank()) text else "$inputText\n$text" }
    fun attachFile(file: PickedFile) {
        val item = PendingAttachment(
            name = file.name,
            size = file.size,
            mime = file.mime,
            isImage = file.isImage,
            inlineText = file.inlineText,
        )
        pending.add(item)
        if (file.inlineText != null) return
        item.job = (uploadScope ?: scope).launch {
            try {
                if (file.isImage) {
                    item.thumbnail = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                        runCatching { decodePicture(file.file.readBytes()) }.getOrNull()
                    }
                }
                item.ref = deliverAttachment(client, file, localHost)
            } catch (e: kotlinx.coroutines.CancellationException) {
                item.error = if (en) "Interrupted" else "Передача прервана"
                throw e
            } catch (e: Exception) {
                item.error = e.message ?: "Не удалось передать файл"
                notify(item.error.orEmpty())
            } finally {
                if (file.ownsFile) runCatching { file.file.delete() }
            }
        }
    }
    var conversation by remember(voiceScope) { mutableStateOf(false) }
    var micRequested by remember(voiceScope) { mutableStateOf(false) }
    var expectedSpeech by remember(voiceScope) { mutableStateOf<Pair<String?, String>?>(null) }
    var playback by remember(voiceScope) { mutableStateOf<kotlinx.coroutines.Job?>(null) }
    val mayConverse by rememberUpdatedState(!busyChat && inputText.isBlank() && pending.isEmpty() &&
        pendingQuote == null && editingMessage == null && !agentMode && session != null)
    val sendVoice by rememberUpdatedState(onSendMessage)
    fun endConversation() {
        conversation = false
        expectedSpeech = null
        micRequested = false
        playback?.cancel()
        finishRecording = true
        voiceJob?.cancel()
    }
    val media = rememberChatMedia(::insert, { conversation = false; notify(it) }, ::attachFile) {
        if (micRequested && !recording && !busyVoice) voiceJob = voiceScope.launch {
            micRequested = false
            finishRecording = false
            level = 0f
            recording = true
            try {
                val pause = SpeechPause()
                heard = ""
                // With the model on this device the words appear while the user speaks and the PC is not needed.
                val speech = if (ai.vetro.OnDeviceSpeech.ready(lang)) ai.vetro.speechFolder() else null
                if (speech != null) ai.vetro.speechStart(speech.path, lang)
                val audio = recordVoice({
                    level = it
                    if (conversation && pause.ended(it, System.nanoTime() / 1_000_000)) finishRecording = true
                }, { pcm -> if (speech != null) heard = ai.vetro.speechPush(pcm) }) { finishRecording }
                recording = false
                processing = true
                busyVoice = true
                val local = if (speech == null) null else kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { ai.vetro.speechFinish() }
                val text = local ?: client.transcribe(audio, lang)
                if (conversation && mayConverse && text.isNotBlank()) {
                    expectedSpeech = messages.lastOrNull()?.id to text
                    sendVoice(text, temperature, topP, maxTokens)
                } else {
                    conversation = false
                    if (text.isBlank()) notify(if (en) "No speech detected" else "Речь не распознана") else insert(text)
                }
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (_: Exception) { conversation = false; notify(if (en) "Dictation failed. Check the microphone and host." else "Ошибка диктовки. Проверьте микрофон и подключение к ПК.") }
            finally { recording = false; busyVoice = false; processing = false }
        }
    }
    LaunchedEffect(recording) { if (recording) shows?.player?.pause() }
    suspend fun enableDictation() { if (!voiceEnabled) enableVoice() }
    fun requestVoice() {
        if (busyVoice || recording) return
        busyVoice = true
        // Nothing to ask the PC: start listening at once.
        if (ai.vetro.OnDeviceSpeech.ready(lang)) {
            busyVoice = false
            micRequested = true
            media.microphone()
            return
        }
        voiceJob = voiceScope.launch {
            try {
                var status = client.voicePack(lang)
                if (status.needsOffer) {
                    conversation = false
                    installVoice = status
                    return@launch
                }
                enableDictation()
                if (status.status != "ready") {
                    status = client.startVoice(lang, download = false)
                    while (status.active) {
                        delay(350)
                        status = client.voicePack(lang)
                    }
                }
                if (status.status != "ready") {
                    conversation = false
                    installVoice = status
                    return@launch
                }
                busyVoice = false
                micRequested = true
                media.microphone()
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (_: Exception) { conversation = false; notify(if (en) "Could not prepare voice input on the host" else "Не удалось подготовить голосовой ввод на ПК") }
            finally { if (!processing) busyVoice = false }
        }
    }
    val nextListen by rememberUpdatedState({ requestVoice() })
    fun speak(text: String, resume: Boolean = false) {
        if (recording || busyVoice) return
        playback?.cancel()
        playback = voiceScope.launch {
            try {
                enableDictation()
                val parts = speechParts(readable(text))
                if (parts.isEmpty()) {
                    conversation = false
                    notify(if (en) "No prose to read" else "Нет текста для озвучивания")
                    return@launch
                }
                if (soundMuted()) {
                    conversation = false
                    notify(if (en) "Sound is off. Turn the volume up to hear replies." else "Звук выключен. Прибавьте громкость, чтобы слышать ответы.")
                    return@launch
                }
                // The next fragment is synthesized on the host while this one plays.
                narrate(parts, { part ->
                    val reply = client.speakText(part, lang = speechLang(part, lang))
                    java.util.Base64.getDecoder().decode(checkNotNull(reply.audioWavB64))
                }, { playSpeech(it) })
                if (resume && conversation) {
                    delay(350)
                    if (conversation && mayConverse) nextListen() else conversation = false
                }
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
            catch (_: Exception) {
                conversation = false
                notify(if (en) "Playback failed. Check the voice pack and audio output." else "Проверьте голосовой пакет и устройство вывода звука.")
            } finally {
                if (playback == coroutineContext[kotlinx.coroutines.Job]) playback = null
            }
        }
    }
    LaunchedEffect(expectedSpeech, messages.lastOrNull()?.id, busyChat) {
        val (before, prompt) = expectedSpeech ?: return@LaunchedEffect
        if (busyChat) return@LaunchedEffect
        val reply = messages.lastOrNull()
        if (conversation && reply?.role == "assistant" && reply.id != before &&
            messages.dropLast(1).lastOrNull()?.let { it.role == "user" && it.content == prompt } == true) {
            expectedSpeech = null
            speak(reply.content, resume = true)
        } else {
            delay(3000)
            endConversation()
        }
    }
    installVoice?.let { pack ->
        VoicePackSheet(client, pack, ::enableDictation, notify) { installVoice = null }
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
    val modelLabels = remember(apiSources, runningModels, installedModels, selectedModelId) {
        buildMap<String, String> {
            apiSources.chatModels().forEach { (account, model) ->
                put(account.route(model.id), account.title + " · " + model.name)
            }
            installedModels.forEach { put(it.id, it.displayName) }
            runningModels.forEach { put(it.modelId, it.modelName) }
            if (selectedModelId != null && selectedModelId !in this) put(selectedModelId, selectedModelId)
        }
    }
    confirmRegenerate?.let { target ->
        var retryModel by remember(target.id) {
            mutableStateOf(selectedModelId ?: target.modelId?.takeIf { it in modelLabels } ?: modelLabels.keys.firstOrNull())
        }
        val chosen = retryModel?.takeIf { it in modelLabels }
        CollectionSheet(
            title = if (en) "Regenerate response?" else "Перегенерировать ответ?",
            close = { confirmRegenerate = null },
        ) {
            Text(if (en) "The original answer and the rest of the conversation will stay on their own branch."
                else "Исходный ответ и продолжение диалога останутся в своей ветке.",
                color = colors.textSecondary, fontSize = 14.sp, lineHeight = 19.sp)
            Text(strings.selectModel, color = colors.textPrimary, fontWeight = FontWeight.SemiBold)
            modelLabels.forEach { (id, label) ->
                MenuAction(MindIcons.Models, label, chosen == id) { retryModel = id }
            }
            if (modelLabels.isEmpty()) Text(if (en) "Add a model first." else "Сначала добавьте модель.", color = colors.textMuted)
            if (chosen?.startsWith("api:") == true) Text(
                if (en) "This provider receives the conversation up to this prompt. API charges may apply."
                else "Сервис получит диалог до этого запроса включительно. Возможны расходы по тарифу API.",
                color = colors.textSecondary, fontSize = 13.sp)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ai.vetro.ui.motion.MotionOutlinedButton(onClick = { confirmRegenerate = null }) {
                    Text(if (en) "Cancel" else "Отмена")
                }
                VetroPrimaryButton(
                    text = if (en) "Regenerate" else "Повторить",
                    enabled = chosen != null && !busyChat && !switchingBranch && messages.any { it.id == target.id },
                    onClick = {
                        confirmRegenerate = null
                        editingMessage = null
                        editDraft.discard()
                        chosen?.let { onRegenerateMessage(target.id, it, temperature, topP, maxTokens) }
                    },
                )
            }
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
        val dismiss = LocalSheetDismiss.current
        // The model whose settings are open, one level below the list: its route and its name.
        var tuning by remember { mutableStateOf<Pair<String, String>?>(null) }
        ai.vetro.PageBack(tuning != null) { tuning = null }
        // A tap switches the model and closes the sheet; the gear beside the name opens its settings.
        @Composable fun model(id: String, name: String, detail: String? = null) {
            val checked = selectedModelId == id
            val shape = RoundedCornerShape(18.dp)
            Row(Modifier.fillMaxWidth().cardFill(shape, if (checked) colors.accentSoft else colors.card),
                verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.weight(1f).vetroClickable(shape, hoverColor = colors.fillHover) { onSelectModel(id); dismiss() }
                    .heightIn(min = 52.dp).padding(start = 14.dp, top = 8.dp, bottom = 8.dp, end = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
                    Icon(MindIcons.Models, null, Modifier.size(20.dp), tint = if (checked) colors.accentText else colors.textPrimary)
                    Column(Modifier.weight(1f)) {
                        Text(name, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium,
                            maxLines = 2, overflow = TextOverflow.Ellipsis)
                        detail?.let { Text(it, color = colors.textSecondary, fontSize = 12.sp) }
                    }
                    if (checked) Icon(MindIcons.Check, null, Modifier.size(17.dp), tint = colors.accentText)
                }
                VetroIconAction(Icons.Outlined.Settings, (if (en) "Settings of " else "Настройки ") + name,
                    { tuning = id to name }, Modifier.padding(end = 4.dp), size = 44.dp, iconSize = 20.dp,
                    tint = colors.textSecondary, shape = CircleShape)
            }
        }
        SheetLevels(tuning, depth = { if (it == null) 0 else 1 }) { open ->
            if (open == null) {
                val online = apiSources.chatModels()
                if (online.isNotEmpty()) {
                    Text(if (en) "On send, the selected API receives the conversation. Switching models may use extra tokens for a summary."
                        else "При отправке выбранный сервис получит переписку. Перенос контекста при смене модели может потратить дополнительные токены.",
                        color = colors.textSecondary, fontSize = 13.sp)
                    online.groupBy { it.first.id }.values.forEach { choices ->
                        val account = choices.first().first
                        Text(account.title, color = colors.accentText, fontSize = 13.sp)
                        choices.forEach { (_, option) -> model(account.route(option.id), option.name) }
                    }
                    if (runningModels.isNotEmpty() || installedModels.isNotEmpty())
                        Text(if (en) "Host" else "Хост", color = colors.textSecondary, fontSize = 13.sp)
                }
                runningModels.forEach { model(it.modelId, it.modelName, if (en) "Running" else "Запущена") }
                installedModels.filter { m -> runningModels.none { it.modelId == m.id } }.forEach { model(it.id, it.displayName) }
                if (onOpenModels != null) MenuAction(MindIcons.Add, if (en) "Model store" else "Магазин моделей") {
                    showModelPopover = false; onOpenModels()
                }
            } else {
                val (id, name) = open
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
                    VetroIconAction(MindIcons.Left, if (en) "Back" else "Назад", { tuning = null },
                        Modifier.background(colors.card.orNext { idle }, CircleShape), size = 40.dp, shape = CircleShape)
                    Text(name, color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                        maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                }
                val level = effortOf(id)
                ReaderSlider(level.toFloat(), { onModelEffort(id, it.toInt()) }, 0f..3f,
                    effort = listOf("Auto", "Low", "Medium", "High")[level], label = "Effort")
                Text(if (en) "For models supporting reasoning_effort. Auto uses model defaults."
                    else "Для моделей с поддержкой reasoning_effort. Auto оставляет выбор движку.",
                    color = colors.textMuted, fontSize = 12.sp)
                Text(if (en) "For every model in this chat" else "Общие для всех моделей", color = colors.textSecondary, fontSize = 13.sp)
                Text("Temperature   ·   %.2f".format(temperature), color = colors.textPrimary)
                ReaderSlider(temperature, { temperature = it }, 0f..1.5f, label = "Temperature")
                Text("Top-P   ·   %.2f".format(topP), color = colors.textPrimary)
                ReaderSlider(topP, { topP = it }, .1f..1f, label = "Top-P")
                Text("Max tokens   ·   " + if (maxTokens == 0) "Auto" else "$maxTokens", color = colors.textPrimary)
                ReaderSlider(maxTokens.toFloat(), { maxTokens = it.toInt().let { n -> if (n < 256) 0 else n / 64 * 64 } }, 0f..16384f, label = "Max tokens")
                if (onOpenEngine != null && (installedModels.any { it.id == id } || runningModels.any { it.modelId == id }))
                    MenuAction(MindIcons.System, if (en) "Engine and memory" else "Движок и память") {
                        showModelPopover = false; onOpenEngine(id)
                    }
            }
        }
    }
    var showHistorySheet by remember { mutableStateOf(false) }
    var showToolsChooser by remember { mutableStateOf(false) }
    var showModulesSheet by remember { mutableStateOf(false) }
    var modulesFocus by remember { mutableStateOf<String?>(null) }
    var activeTool by remember { mutableStateOf<ToolKind?>(null) }

    val listState = rememberLazyListState()
    // A sent message is shown at once and flies to its place; the host's copy then takes it over under the same key.
    var outgoing by remember { mutableStateOf<SendFlight?>(null) }
    var flight by remember { mutableStateOf<SendFlight?>(null) }
    val sentKeys = remember { HashMap<String, String>() }
    var sends by remember { mutableStateOf(0) }
    var inputAt by remember { mutableStateOf(Offset.Zero) }
    val echo = outgoing?.let { sent -> messages.lastOrNull { it.role == "user" && it.id !in sent.before } }
    val waiting = outgoing.takeIf { echo == null }
    if (echo != null) outgoing?.let { sentKeys[echo.id] = it.key }
    val timeline = if (waiting == null) messages
        else messages + ChatMessageRecord(waiting.key, selectedChatId.orEmpty(), "user", waiting.text)
    SideEffect { if (echo != null) outgoing = null }
    LaunchedEffect(isStreaming) {
        // A message that was not taken is back in the field by now.
        if (!isStreaming && outgoing != null) { delay(400); outgoing = null }
    }
    // The end stays in view until the reader scrolls up, and again once they come back to it.
    var stick by remember(selectedChatId) { mutableStateOf(true) }
    // A card was on screen: once it is answered the chat follows the work again.
    var hadCard by remember(selectedChatId) { mutableStateOf(false) }
    LaunchedEffect(listState, selectedChatId) {
        snapshotFlow { Triple(listState.isScrollInProgress, listState.canScrollForward, listState.lastScrolledBackward) }.collect { (moving, more, back) ->
            if (!more) stick = true else if (moving && back) stick = false
        }
    }
    // The message a search led to, kept while it is being shown.
    var shownMark by remember { mutableStateOf<SearchMark?>(null) }
    val seeking = searchMark != null && searchMark.chatId == selectedChatId
    // Declared before the effect that follows the end, so that it is not overtaken by it.
    LaunchedEffect(searchMark, selectedChatId, messages) {
        val mark = searchMark ?: return@LaunchedEffect
        if (mark.chatId != selectedChatId) return@LaunchedEffect
        val index = messages.indexOfFirst { it.id == mark.messageId }
        if (index < 0) return@LaunchedEffect
        stick = false
        shownMark = mark
        runCatching { listState.scrollToItem(index) }
        stick = false
        onSearchShown()
    }
    LaunchedEffect(shownMark) {
        if (shownMark == null) return@LaunchedEffect
        delay(3000)
        shownMark = null
    }
    val waitingHere = uploading.filter { it.chatId == selectedChatId && it.projectId == projectId }
    LaunchedEffect(timeline.size, streamingReply.length, runText.length, run?.steps, run?.pending, run?.status, run?.gens?.map { it.id to it.status }, selectedChatId, composerHeight, waitingHere.size) {
        val target = timeline.size + waitingHere.size + if (streamingReply.isNotEmpty() || working) 1 else 0
        if (run?.pending == null && hadCard) { stick = true; hadCard = false } else if (run?.pending != null) hadCard = true
        if (target > 0 && stick && !seeking) runCatching {
            // A message in flight moves the chat up with it instead of jumping.
            if (arrived.isEmpty() && flight == null) listState.scrollToItem(target - 1, 1_000_000)
            else {
                // What came in while away is scrolled to, not jumped to.
                listState.animateScrollToItem(target - 1)
                val info = listState.layoutInfo
                info.visibleItemsInfo.lastOrNull()?.let {
                    listState.animateScrollBy((it.offset + it.size + info.afterContentPadding - info.viewportEndOffset)
                        .coerceAtLeast(0).toFloat())
                }
            }
        }
    }

    val activeModelLabel = remember(selectedModelId, runningModels, installedModels, cloudProvider, external) {
        val running = runningModels.firstOrNull { it.modelId == selectedModelId }
        when {
            external != null -> external.first.title + " · " + external.second.name
            running != null -> running.modelName
            selectedModelId != null && installedModels.any { it.id == selectedModelId } -> installedModels.first { it.id == selectedModelId }.displayName
            cloudProvider != null -> "$cloudProvider · ${selectedModelId.substringAfter(':')}"
            selectedModelId != null -> selectedModelId
            else -> null
        }
    }

    fun beginEditMessage(msg: ChatMessageRecord) {
        editDraft.discard()
        editDraft.restore(msg.content)
        editingMessage = msg
    }

    var projectMiniApps by remember(projectId, client.baseUrl) {
        mutableStateOf<List<ai.vetro.model.PublishedMiniAppSummary>>(emptyList())
    }
    LaunchedEffect(projectId, client.baseUrl) {
        val activeProj = session?.projectId ?: projectId
        projectMiniApps = if (activeProj != null) {
            runCatching { client.listMiniApps(activeProj) }.getOrDefault(emptyList())
        } else {
            emptyList()
        }
    }

    val commands = if (editingMessage != null || pending.isNotEmpty() || pendingQuote != null ||
        busyVoice || recording || !inputText.startsWith('/')) emptyList()
    else slashCommands(inputText, en, onOpenMcp != null, !busyChat && !switchingBranch, projectMiniApps)
    fun command(name: String) {
        if (projectMiniApps.any { "/${it.slashCommand}" == name }) {
            inputText = "$name\n"
            return
        }
        inputText = ""
        when (name) {
            "/mcp" -> onOpenMcp?.invoke()
            "/history" -> if (compactMode) onOpenHistory() else showHistorySheet = true
            "/model" -> showModelPopover = true
            "/agent" -> onAgentMode(!agentMode)
            "/context" -> showContext = true
        }
    }

    fun submitInput() {
        val typed = inputText.trim()
        if (commands.any { it.first == typed }) { command(typed); return }
        val isMiniAppSlash = projectMiniApps.any { app ->
            app.enabled && (typed.startsWith("/${app.slashCommand} ") || typed.startsWith("/${app.slashCommand}\n") || typed.startsWith("/${app.slashCommand}\t"))
        }
        val ready = pending.filter { it.isReady }
        val quote = pendingQuote
        val editing = editingMessage
        if ((typed.isEmpty() && ready.isEmpty() && quote == null) || busyVoice || recording) return
        if (syncing) { notify(if (en) "Still syncing with the PC" else "Идёт синхронизация с ПК"); return }
        if (isStreaming || switchingBranch || editing != null && busyChat) return
        if (promptQueue.paused || run == null && promptQueue.items.isNotEmpty()) {
            notify(if (en) "Resume or clear the queue first" else "Сначала продолжите или очистите очередь")
            return
        }
        if (selectedModelId == null && activePipeline == null && !isMiniAppSlash) { showModelPopover = true; return }
        if (pending.any { it.error != null }) {
            notify(if (en) "Remove failed attachments before sending" else "Удалите вложения с ошибкой перед отправкой")
            return
        }
        // One at a time: a message sent after it must not overtake it.
        if (uploading.any { it.chatId == selectedChatId && it.projectId == projectId }) {
            notify(if (en) "The previous message is still uploading" else "Предыдущее сообщение ещё загружается")
            return
        }
        if (pending.any { it.isUploading }) {
            // An edit replaces a message in place, so it has nowhere to wait.
            if (editing != null) { notify(if (en) "Wait for the upload to finish" else "Дождитесь окончания загрузки"); return }
            val later = WaitingMessage(selectedChatId, projectId, typed, quote, pending.toList())
            inputText = ""
            pending.clear()
            pendingQuote = null
            stick = true
            onSendWhenUploaded(later, temperature, topP, maxTokens)
            return
        }
        val text = composeOutgoingMessage(typed, ready, quote)
        inputText = ""
        pending.clear()
        pendingQuote = null
        editingMessage = null
        stick = true
        if (editing != null) {
            onEditMessage(editing.id, text, temperature, topP, maxTokens)
        } else {
            // With a run going the message joins the queue and has no place in the chat yet.
            if (run == null) {
                sends++
                val sent = SendFlight("__sent_${sends}__", text, messages.mapTo(HashSet()) { it.id })
                // The bubble's own padding is taken off, so that its text starts where it was typed.
                sent.from = inputAt - with(density) { Offset(15.dp.toPx(), 10.dp.toPx()) }
                outgoing = sent
                flight = sent
            }
            onSendMessage(text, temperature, topP, maxTokens)
        }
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
    ChatWorkspaceLayout(compactMode, showHistorySheet, canvas && artifacts.isNotEmpty(),
        closeCanvas = { canvas = false }, panel = { ArtifactCanvas(artifacts, client, en) { canvas = false } },
        close = { showHistorySheet = false }, history = { inline ->
        ChatHistoryPage(chats, selectedChatId, activeRuns, close = { showHistorySheet = false },
            select = { if (!inline) showHistorySheet = false; onSelectChat(it) },
            create = { if (!inline) showHistorySheet = false; onCreateChat() }, settings = {},
            pin = { onEditChat(it.id, null, !it.pinned) }, delete = onDeleteChat, projects = projects,
            newInProject = { if (!inline) showHistorySheet = false; onNewInProject(it) },
            selectedBranch = messages.lastOrNull { it.branchIndex > 1 }?.id,
            selectBranch = { chat, branch ->
                if (!inline) showHistorySheet = false
                onHistoryBranch(chat, branch)
            },
            openMcp = onOpenMcp, desktop = true, activeProject = projectId,
            pipelines = pipelines, activePipeline = activePipeline,
            openPipeline = { if (!inline) showHistorySheet = false; onOpenPipeline(it) })
    }) {
        // 1) Conversation timeline or Vetro Fixik welcome empty state
        val bottomClearance = composerHeight + if (compactMode) 105.dp else 36.dp
        // In the new design the conversation runs up behind the header on a wide screen too.
        val topClearance = if (compactMode || next) 84.dp else 14.dp

        // The screen is built from three parts, each compiled into a method of its own. As a single method it was
        // one that the verifier of Android 17 rejects, and the app fell as soon as a chat was opened.
        val timelineArea: @Composable BoxScope.() -> Unit = {
            // Only record the timeline. A glass node must never sample its own ancestor.
            ConversationSurface(compactMode, Modifier.vetroBackdropSource(backdrop)) {
            if (timeline.isEmpty() && waitingHere.isEmpty() && streamingReply.isEmpty() && !working) {
                val pick = { prompt: String -> if (selectedModelId != null) onSendMessage(prompt, temperature, topP, maxTokens) else inputText = prompt }
                if (next) NextWelcome(topClearance, bottomClearance,
                    title = if (pipelineName != null) (if (en) "Pipeline " else "Пайплайн ") + "«$pipelineName»" else strings.chatWelcomeHeadline,
                    text = if (pipelineName != null) pipelineNote(en) else activeModelLabel) {
                    if (pipelineName == null) NextStarters(welcomeNote(external != null), onOpenModels.takeIf { activeModelLabel == null }, pick)
                } else Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(start = 20.dp, end = 20.dp, top = topClearance, bottom = bottomClearance),
                    contentAlignment = Alignment.Center,
                ) {
                    if (pipelineName != null) PipelineWelcome(pipelineName, en) else VetroWelcomeCard(
                        activeModelLabel = activeModelLabel,
                        external = external != null,
                        onPickStarter = pick,
                        onOpenModels = onOpenModels,
                    )
                }
            } else {
                val chatActions = remember(client, syncing, localHost, selectedChatId, selectedModelId, temperature, topP, maxTokens, working, draft) {
                    // Without a client the pictures wait; they load by themselves when it is back.
                    ChatActions(client.takeUnless { syncing }, localHost, notify,
                        send = { text -> if (!working && !syncing) onSendMessage(text, temperature, topP, maxTokens) },
                        retry = onRetry, answer = onAnswer, check = onCheck, quote = { draft.quote.value = it }, refresh = onRefreshMessages, shows = shows)
                }
                CompositionLocalProvider(LocalChatActions provides chatActions) {
                LazyColumn(
                    state = listState,
                    // Nothing is read behind the header and the field: the text dissolves before it gets there.
                    modifier = if (next) Modifier.fillMaxSize().dissolving({ with(density) { topClearance.toPx() } }, { with(density) { bottomClearance.toPx() } })
                        else Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(
                        start = if (compactMode) 14.dp else 28.dp,
                        end = if (compactMode) 14.dp else 28.dp,
                        top = topClearance,
                        bottom = bottomClearance,
                    ),
                    verticalArrangement = spacedBy(14.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    items(timeline, key = { sentKeys[it.id] ?: it.id }) { msg ->
                        // No fade-out: opening another chat left the old bubble drawn over a running answer for good.
                        Box(modifier = Modifier.animateItem(placementSpec = MotionTokens.springObject(), fadeOutSpec = null).arrival(msg.id, arrived)
                            .widthIn(max = 780.dp).fillMaxWidth()) {
                            CompositionLocalProvider(LocalSearchMark provides shownMark?.takeIf { it.messageId == msg.id }) {
                            if (msg.role == "user") {
                                VetroUserBubble(
                                    text = msg.content,
                                    en = en,
                                    isEditing = editingMessage?.id == msg.id,
                                    canEdit = !busyChat && !switchingBranch,
                                    branches = { BranchNavigation(msg, en, !busyChat && !switchingBranch && editingMessage == null, onBranch) },
                                    onEdit = { beginEditMessage(msg) },
                                    flight = flight?.takeIf { it.key == (sentKeys[msg.id] ?: msg.id) },
                                )
                            } else {
                                val place = remember(msg.id, selectedChatId, messages.size, working) {
                                    MessageScope(msg.id, selectedChatId.orEmpty(), last = !working && msg.id == messages.last().id)
                                }
                                CompositionLocalProvider(LocalMessage provides place) {
                                    VetroAssistantBubble(
                                        messageId = msg.id,
                                        branchModel = msg.modelId?.takeIf { msg.branchCount > 1 }?.let { modelLabels[it] ?: it.substringAfterLast(':') },
                                        text = msg.content,
                                        isStreaming = false,
                                        onSpeak = { shows?.player?.pause(); endConversation(); speak(it) },
                                        show = { if (shows != null && !busyChat) ShowButton(shows, msg.content, msg.modelId) },
                                        onRegenerate = if (!busyChat && !switchingBranch && msg.role == "assistant") ({
                                            // A pipeline has no model to choose: it just runs again.
                                            if (activePipeline != null) onRegenerateMessage(msg.id, "", temperature, topP, maxTokens)
                                            else confirmRegenerate = msg
                                        }) else null,
                                        branches = { BranchNavigation(msg, en, !busyChat && !switchingBranch && editingMessage == null, onBranch) },
                                        en = en,
                                        onCopiedSelection = { notify(if (en) "Copied" else "Скопировано") },
                                        onQuoteSelection = { pendingQuote = it },
                                    )
                                }
                            }
                            }
                        }
                    }
                    items(waitingHere, key = { "waiting-" + it.files.first().id }) { later ->
                        Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                            WaitingBubble(later, en) { onCancelWaiting(later) }
                        }
                    }
                    if (isStreaming || streamingReply.isNotEmpty()) {
                        item(key = "__streaming__") {
                            Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                                VetroAssistantBubble(
                                    messageId = "__streaming__",
                                    text = streamingReply,
                                    isStreaming = isStreaming,
                                    onSpeak = null,
                                    en = en,
                                    onCopiedSelection = { notify(if (en) "Copied" else "Скопировано") },
                                    onQuoteSelection = { pendingQuote = it },
                                )
                            }
                        }
                    }
                    if (run != null) item(key = "__run__") {
                        Box(modifier = Modifier.widthIn(max = 780.dp).fillMaxWidth()) {
                            val place = remember(run.chatId) { MessageScope(null, run.chatId, last = false) }
                            CompositionLocalProvider(LocalMessage provides place) {
                                AssistantFrame {
                                    ai.vetro.RunAlertButton(run, client.baseUrl, en, notify)
                                    LiveSteps(run, runThink, writing = runText.isNotBlank())
                                    for (gen in run.gens) key(gen.id) { GenMediaCard(gen.shot()) }
                                    if (runText.isNotBlank()) {
                                        ReportSelectionContainer(
                                            messageId = "__run__",
                                            fullMarkdown = runText,
                                            en = en,
                                            onCopied = { notify(if (en) "Copied" else "Скопировано") },
                                            onQuote = { pendingQuote = it },
                                        ) {
                                            VetroMessageRenderer(runText, streaming = true)
                                        }
                                    }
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
        }
        timelineArea()

        // Invisible scrim for size-morphed popovers (drawn inside screen, never separate window!)
        val shape = RoundedCornerShape(30.dp)
        val bubble = Modifier.vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, colors.isDark)
        val headerArea: @Composable BoxScope.() -> Unit = {
            Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                VetroIconAction(Icons.Rounded.Menu, strings.chatsHistory, { if (compactMode) onOpenHistory() else showHistorySheet = !showHistorySheet },
                    modifier = bubble, size = 48.dp, iconSize = 22.dp, enabled = !isStreaming)
                if (compactMode) {
                    Box(Modifier.weight(1f).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
                        ProjectButton(project, true, localHost, onProjects, Modifier.widthIn(max = 220.dp).then(bubble),
                            enabled = !isStreaming && !recording && !busyVoice)
                    }
                } else {
                    Text(session?.title ?: strings.newChat, color = colors.textPrimary,
                        fontWeight = FontWeight.SemiBold, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).padding(horizontal = 15.dp))
                }
                Row(horizontalArrangement = spacedBy(3.dp)) {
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
                            if (artifacts.isNotEmpty()) MenuAction(MindIcons.File, "Canvas · " + artifacts.size) {
                                showMenu = false; showHistorySheet = false; canvas = true
                            }
                            if (mayConverse && !recording && !busyVoice && !conversation) {
                                MenuAction(Icons.Outlined.Mic, if (en) "Conversation · auto-send" else "Разговор · автоотправка") {
                                    showMenu = false
                                    if (soundMuted()) {
                                        notify(if (en) "Sound is off. Turn the volume up to hear replies." else "Звук выключен. Прибавьте громкость, чтобы слышать ответы.")
                                    } else {
                                        playback?.cancel()
                                        conversation = true
                                        requestVoice()
                                    }
                                }
                            }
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
        }
        headerArea()

        val composerArea: @Composable BoxScope.() -> Unit = {
            Column(Modifier.align(Alignment.BottomCenter).widthIn(max = 780.dp).fillMaxWidth()
                .padding(horizontal = 12.dp).padding(bottom = if (compactMode) 86.dp else 16.dp)
                .onSizeChanged { composerHeight = with(density) { it.height.toDp() } },
                horizontalAlignment = Alignment.End, verticalArrangement = spacedBy(7.dp)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = spacedBy(7.dp), verticalAlignment = Alignment.CenterVertically) {
                if (pipelineName != null) Row(Modifier.then(bubble).padding(horizontal = 12.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(6.dp)) {
                    Icon(ai.vetro.NavSection.Pipelines.icon, null, Modifier.size(15.dp), tint = colors.accentText)
                    Text((if (working) if (en) "Running pipeline " else "Работает пайплайн " else if (en) "Pipeline " else "Пайплайн ") +
                        "«$pipelineName»", color = colors.accentText, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold,
                        maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 260.dp))
                }
                if (agentMode && activePipeline == null) Row(Modifier.then(bubble).vetroClickable(CircleShape, hoverColor = colors.fillHover) { onAgentMode(false) }
                    .semantics(mergeDescendants = true) { contentDescription = if (en) "Agent mode on, tap to turn off" else "Режим агента включён, нажмите, чтобы выключить" }
                    .padding(start = 11.dp, end = 10.dp, top = 7.dp, bottom = 7.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(6.dp)) {
                    Icon(Icons.Outlined.SmartToy, null, Modifier.size(15.dp), tint = colors.accentText)
                    Text(if (en) "Agent" else "Агент", color = colors.accentText, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold)
                    Icon(MindIcons.Close, null, Modifier.size(11.dp), tint = colors.textMuted)
                }
                if (external != null && activePipeline == null) {
                    Text(activeModelLabel.orEmpty(), maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        color = colors.accentText, fontSize = 12.sp,
                        modifier = Modifier.weight(1f).then(bubble).vetroClickable(CircleShape, enabled = !working) {
                            showModelPopover = true
                        }.padding(horizontal = 12.dp, vertical = 7.dp))
                } else Spacer(Modifier.weight(1f))
                if (speed != null && !recording && !busyVoice) {
                    val value = (if (en) "≈ %.1f tok/s" else "≈ %.1f ток/с").format(java.util.Locale.ROOT, speed).let { if (en) it else it.replace('.', ',') }
                    Text(value, color = colors.textPrimary, fontSize = 12.sp,
                        modifier = Modifier.then(bubble).padding(horizontal = 13.dp, vertical = 7.dp))
                }
                }
                if (conversation || playback != null) {
                    VetroSecondaryButton(if (conversation) {
                        if (en) "End conversation" else "Завершить разговор"
                    } else if (en) "Stop reading" else "Остановить озвучку", ::endConversation)
                }
                if (commands.isNotEmpty()) {
                    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = spacedBy(6.dp)) {
                        commands.forEach { (name, title) ->
                            VetroSecondaryButton("$name · $title", { command(name) })
                        }
                    }
                }
                if (promptQueue.items.isNotEmpty()) {
                    val queueShape = RoundedCornerShape(21.dp)
                    Column(Modifier.fillMaxWidth().then(if (next) Modifier.vetroFrostedGlass(backdrop, queueShape, GlassSurfaceKind.Dock, colors.isDark)
                        else Modifier.background(colors.card, queueShape))
                        .padding(horizontal = 12.dp, vertical = 5.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            val label = when {
                                promptQueue.paused -> if (en) "Paused" else "На паузе"
                                run?.pending != null -> if (en) "Waiting for card reply" else "Ждём ответа в карточке"
                                else -> if (en) "Up next" else "Далее"
                            }
                            Text(label + " · " + promptQueue.items.size, Modifier.weight(1f),
                                color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                            if (promptQueue.paused) Text(if (en) "Resume" else "Продолжить",
                                // The field below has the main button of this screen.
                                Modifier.background(if (next) colors.fillSelected else colors.actionFill, CircleShape)
                                    .vetroClickable(CircleShape) { onQueueAction(null) }
                                    .padding(horizontal = 14.dp, vertical = 9.dp),
                                color = if (next) colors.textPrimary else colors.onActionFill, fontSize = 13.sp)
                        }
                        Column(Modifier.heightIn(max = 112.dp).verticalScroll(rememberScrollState())) {
                            promptQueue.items.forEachIndexed { index, item ->
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text("${index + 1}   " + plainMessage(item.text).trim().ifEmpty { if (en) "Attachment or quote" else "Вложение или цитата" },
                                        Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                                        fontSize = 13.sp, color = colors.textMuted)
                                    VetroIconAction(MindIcons.Close, if (en) "Remove from queue" else "Убрать из очереди",
                                        { onQueueAction(item.id) }, size = 36.dp, iconSize = 15.dp)
                                }
                            }
                        }
                    }
                }
                editingMessage?.let { editing ->
                    EditMessageComposerBanner(
                        originalPreview = plainMessage(editing.content),
                        en = en,
                        onCancel = {
                            editingMessage = null
                            editDraft.discard()
                        },
                    )
                }
                val solid = !next && (pending.isNotEmpty() || pendingQuote != null)
                val shell = if (solid) Modifier.background(if (colors.isDark) Color(0xFF202020) else Color.White, shape)
                    .border(1.dp, colors.textPrimary.copy(alpha = .14f), shape)
                    else Modifier.vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Dock, colors.isDark)
                // Growing clips to the size of the moment. In the new design the glass is outside of it, or its shadow would be cut off.
                Column((if (next) Modifier.fillMaxWidth().then(shell).animateContentSize(MotionTokens.glide())
                    else Modifier.fillMaxWidth().animateContentSize(MotionTokens.springSurface()).then(shell)).clip(shape)) {
                AttachmentTray(
                    modifier = Modifier.padding(top = 11.dp),
                    items = pending.toList(),
                    en = en,
                    onRemove = { item ->
                        item.job?.cancel()
                        pending.remove(item)
                    },
                )
                pendingQuote?.let { quote ->
                    QuoteComposerBanner(
                        quote = quote,
                        modifier = Modifier.padding(start = 11.dp, end = 11.dp, top = 11.dp),
                        en = en,
                        onClear = { pendingQuote = null },
                    )
                }
                    if (recording || processing) {
                        VoiceRecordingPanel({ level }, processing, { finishRecording = true }, {
                            endConversation()
                        }, heard, lang, notify)
                    } else Row(Modifier.fillMaxWidth().padding(7.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(4.dp)) {
                        Box {
                            VetroIconAction(MindIcons.Add, strings.attachFiles, { plus = true },
                                modifier = Modifier.background(colors.card.orNext { idle }, CircleShape), size = 42.dp, iconSize = 23.dp)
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
                        Box(Modifier.weight(1f).padding(horizontal = 4.dp, vertical = 7.dp)
                            .onGloballyPositioned { inputAt = it.positionInRoot() }, contentAlignment = Alignment.CenterStart) {
                            if (inputText.isEmpty()) Text(when {
                                run != null -> if (en) "Add to queue" else "В очередь"
                                en -> "Message or /"
                                else -> "Сообщение или /"
                            }, color = colors.textMuted,
                                fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            // The field keeps its own cursor, so that cutting a huge paste out leaves it where the paste began.
                            var field by remember(draft) { mutableStateOf(TextFieldValue(inputText, TextRange(inputText.length))) }
                            val shown = if (field.text == inputText) field else TextFieldValue(inputText, TextRange(inputText.length))
                            BasicTextField(shown, { next ->
                                val cut = cutHugePaste(shown.text, next.text)
                                field = if (cut == null) next else TextFieldValue(cut.first, TextRange(cut.second))
                                if (cut != null) {
                                    val name = if (en) "Pasted text.txt" else "Вставленный текст.txt"
                                    pending.add(PendingAttachment(name, cut.third.encodeToByteArray().size.toLong(), "text/plain",
                                        inlineText = cut.third))
                                }
                                inputText = field.text
                            }, maxLines = 5, cursorBrush = SolidColor(colors.accentText),
                                textStyle = TextStyle(color = colors.textPrimary, fontSize = 15.sp, lineHeight = 21.sp).inDesign(),
                                modifier = Modifier.fillMaxWidth().onPreviewKeyEvent {
                                    if (!compactMode && it.type == KeyEventType.KeyDown && it.key == Key.Enter && !it.isShiftPressed) {
                                        submitInput()
                                        true
                                    } else false
                                })
                        }
                        if (activePipeline == null) VetroIconAction(MindIcons.Models, activeModelLabel ?: strings.selectModel, { showModelPopover = true },
                            size = 42.dp, iconSize = 22.dp, enabled = !working,
                            tint = if (activeModelLabel != null) colors.accentText else colors.textPrimary)
                        val stop = working
                        val hasDraft = inputText.isNotBlank() || pending.any { it.error == null } || pendingQuote != null
                        val send = !stop && hasDraft
                        androidx.compose.animation.AnimatedVisibility(visible = run != null && hasDraft && !isStreaming) {
                            VetroIconAction(MindIcons.Send, if (en) "Add to queue" else "В очередь",
                                { submitInput() }, size = 42.dp, iconSize = 21.dp, tint = colors.accentText)
                        }
                        // While the agent waits for an answer, the main button is the one on its card.
                        val asked = next && run?.status == "waiting"
                        val fill by androidx.compose.animation.animateColorAsState(when {
                            asked -> colors.fillSelected
                            stop -> colors.dangerActionFill
                            send -> colors.actionFill
                            // The new design has one main button here whatever it does at the moment: send, stop or listen.
                            next && !busyVoice -> colors.actionFill
                            else -> colors.card
                        }, MotionTokens.springSurface(), label = "composerAction")
                        Box(Modifier.size(44.dp).background(fill, CircleShape).vetroClickable(shape = CircleShape,
                            enabled = !busyVoice, onClick = {
                                when {
                                    working -> onStopGeneration?.invoke()
                                    send -> submitInput()
                                    else -> {
                                        // Tapping the microphone over a spoken reply interrupts it; a conversation goes on listening.
                                        val interrupt = conversation && playback != null
                                        playback?.cancel()
                                        if (!interrupt) conversation = false
                                        requestVoice()
                                    }
                                }
                            }), contentAlignment = Alignment.Center) {
                            if (next && !busyVoice) SwappingIcon(if (stop) Icons.Rounded.Stop else if (send) MindIcons.Send else Icons.Outlined.Mic,
                                if (stop) strings.sendingStop else if (send) (if (en) "Send" else "Отправить") else if (en) "Microphone" else "Микрофон",
                                if (asked) colors.textPrimary else colors.onActionFill, 24.dp)
                            else androidx.compose.animation.Crossfade(when { busyVoice -> 3; stop -> 0; send -> 1; else -> 2 },
                                animationSpec = MotionTokens.tweenFast(), label = "microphone") { action ->
                                when (action) {
                                    0 -> Icon(Icons.Rounded.Stop, strings.sendingStop, tint = Color.White)
                                    1 -> Icon(MindIcons.Send, if (en) "Send" else "Отправить", tint = colors.onActionFill)
                                    3 -> CircularProgressIndicator(Modifier.size(21.dp), color = colors.textPrimary, strokeWidth = 2.dp)
                                    else -> Icon(Icons.Outlined.Mic, if (en) "Microphone" else "Микрофон", tint = colors.textPrimary)
                                }
                            }
                        }
                    }
                }
                if (!compactMode) ProjectButton(project, false, localHost, onProjects,
                    Modifier.fillMaxWidth().padding(horizontal = 6.dp), enabled = !isStreaming && !recording && !busyVoice)
            }
        }
        composerArea()
        // Last, so that the message is seen leaving the composer and not hidden behind it.
        flight?.let { sent ->
            SendGhost(sent, landed = { flight = null }) { VetroUserBubble(text = sent.text, en = en, actions = false) }
        }
    }
}

@Composable
private fun ChatWorkspaceLayout(
    compact: Boolean, show: Boolean, canvas: Boolean, closeCanvas: () -> Unit,
    panel: @Composable () -> Unit, close: () -> Unit,
    history: @Composable (Boolean) -> Unit, content: @Composable BoxScope.() -> Unit,
) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val inline = !compact && maxWidth >= 840.dp
        if (!inline && canvas) {
            val colors = LocalVetroColors.current
            FullScreenDialog(if (isNext) LocalDesignTones.current.page else if (colors.isDark) Color(0xff111216) else Color.White, colors.isDark, closeCanvas) {
                Box(Modifier.fillMaxSize().safeDrawingPadding()) { panel() }
            }
        }
        if (compact) {
            Box(Modifier.fillMaxSize(), content = content)
            return@BoxWithConstraints
        }
        val next = isNext
        if (!inline && show && !next) {
            androidx.compose.ui.window.Dialog(onDismissRequest = close) {
                Box(Modifier.width(360.dp).fillMaxHeight(.86f)) { history(false) }
            }
        }
        Row(Modifier.fillMaxSize()) {
            androidx.compose.animation.AnimatedVisibility(inline && show,
                enter = if (next) androidx.compose.animation.expandHorizontally(MotionTokens.present()) + androidx.compose.animation.fadeIn(MotionTokens.tweenStandard())
                    else androidx.compose.animation.expandHorizontally() + androidx.compose.animation.fadeIn(),
                exit = if (next) androidx.compose.animation.shrinkHorizontally(MotionTokens.retire()) + androidx.compose.animation.fadeOut(MotionTokens.tweenFast())
                    else androidx.compose.animation.shrinkHorizontally() + androidx.compose.animation.fadeOut()) {
                Box(Modifier.width(328.dp).padding(end = 12.dp)) { history(true) }
            }
            Box(Modifier.weight(1f).fillMaxHeight(), content = content)
            androidx.compose.animation.AnimatedVisibility(inline && canvas,
                enter = if (next) androidx.compose.animation.expandHorizontally(MotionTokens.present()) + androidx.compose.animation.fadeIn(MotionTokens.tweenStandard())
                    else androidx.compose.animation.expandHorizontally() + androidx.compose.animation.fadeIn(),
                exit = if (next) androidx.compose.animation.shrinkHorizontally(MotionTokens.retire()) + androidx.compose.animation.fadeOut(MotionTokens.tweenFast())
                    else androidx.compose.animation.shrinkHorizontally() + androidx.compose.animation.fadeOut()) {
                Box(Modifier.width((this@BoxWithConstraints.maxWidth * .45f).coerceAtMost(750.dp)).fillMaxHeight()
                    .padding(start = 12.dp, top = 72.dp).then(if (next) Modifier.pane(PaneShape) else Modifier).clip(RoundedCornerShape(26.dp))) { panel() }
            }
        }
        // A window too narrow for a side panel: in the new design the history slides over the chat from the edge it belongs to.
        if (next) {
            val open = !inline && show
            ai.vetro.PageBack(open, close)
            androidx.compose.animation.AnimatedVisibility(open, enter = androidx.compose.animation.fadeIn(MotionTokens.easeEnter()),
                exit = androidx.compose.animation.fadeOut(MotionTokens.easeExit())) {
                Box(Modifier.fillMaxSize().background(LocalVetroColors.current.scrim, RoundedCornerShape(24.dp))
                    .clickable(remember { MutableInteractionSource() }, null, onClick = close))
            }
            androidx.compose.animation.AnimatedVisibility(open,
                enter = androidx.compose.animation.slideInHorizontally(MotionTokens.present()) { -it } + androidx.compose.animation.fadeIn(MotionTokens.easeEnter()),
                exit = androidx.compose.animation.slideOutHorizontally(MotionTokens.retire()) { -it } + androidx.compose.animation.fadeOut(MotionTokens.easeExit())) {
                Box(Modifier.width(360.dp).fillMaxHeight()) { history(false) }
            }
        }
    }
}

@Composable
private fun ConversationSurface(compact: Boolean, modifier: Modifier, content: @Composable BoxScope.() -> Unit) {
    if (compact) ai.vetro.ui.theme.VetroAtmosphericCanvas(modifier, content = content)
    else {
        val dark = LocalVetroColors.current.isDark
        // The new design has no panel here: the conversation lies on the landscape itself.
        Box(if (isNext) modifier.fillMaxSize() else modifier.fillMaxSize().padding(top = 72.dp).clip(RoundedCornerShape(28.dp))
            .background(if (dark) Color(0xFF13161B) else Color.White), content = content)
    }
}

private fun pipelineNote(en: Boolean) = if (en) "What you write here is the input of the pipeline. Its result comes back as the answer."
    else "Всё, что вы напишете, станет входом пайплайна. Его результат придёт ответом."

@Composable
private fun PipelineWelcome(name: String, en: Boolean) {
    val c = LocalVetroColors.current
    Column(Modifier.widthIn(max = 420.dp), horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = spacedBy(10.dp)) {
        Icon(ai.vetro.NavSection.Pipelines.icon, null, Modifier.size(34.dp), tint = c.accentText)
        Text((if (en) "Pipeline " else "Пайплайн ") + "«$name»", color = c.textPrimary, fontWeight = FontWeight.SemiBold,
            fontSize = 19.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Text(pipelineNote(en), color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
}

@Composable
private fun VetroWelcomeCard(
    activeModelLabel: String?,
    external: Boolean,
    onPickStarter: (String) -> Unit,
    onOpenModels: (() -> Unit)?,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()

    Column(
        Modifier.widthIn(max = 520.dp).fillMaxWidth(),
        verticalArrangement = spacedBy(12.dp),
    ) {
        Icon(MindIcons.Spark, null, tint = colors.accentText, modifier = Modifier.size(38.dp))
        Text(strings.chatWelcomeHeadline, color = colors.textPrimary, fontSize = 31.sp,
            lineHeight = 36.sp, letterSpacing = (-.8).sp, fontWeight = FontWeight.SemiBold)
        if (activeModelLabel == null && onOpenModels != null) {
            Row(Modifier.fillMaxWidth().vetroClickable(CircleShape, onClick = onOpenModels)
                .padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = spacedBy(6.dp)) {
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
        Text(welcomeNote(external), color = colors.textMuted, fontSize = 12.sp, lineHeight = 16.sp,
            modifier = Modifier.padding(start = 6.dp, top = 4.dp))
    }
}

@Composable
private fun welcomeNote(external: Boolean): String {
    val strings = vetroStrings()
    return when {
        !external -> strings.chatWelcomeFooter
        strings.langCode == "en" -> "Messages are sent to the selected API provider."
        else -> "Сообщения отправляются выбранному API-провайдеру."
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
        horizontalArrangement = spacedBy(12.dp),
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
private fun EditMessageComposerBanner(
    originalPreview: String,
    en: Boolean,
    onCancel: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val shape = RoundedCornerShape(16.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .card(shape, colors.menu)
            .outline(1.dp, colors.rim, shape)
            .padding(start = 10.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = spacedBy(10.dp),
    ) {
        Box(
            Modifier
                .width(3.dp)
                .height(34.dp)
                .clip(CircleShape)
                .background(colors.accentText),
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = spacedBy(2.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = spacedBy(5.dp),
            ) {
                Icon(MindIcons.Edit, null, tint = colors.accentText, modifier = Modifier.size(13.dp))
                Text(
                    text = if (en) "Editing creates a new branch" else "Правка создаст новую ветку",
                    color = colors.accentText,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (originalPreview.isNotBlank()) {
                Text(
                    text = originalPreview.replace('\n', ' '),
                    color = colors.textMuted,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        VetroIconAction(
            icon = MindIcons.Close,
            contentDescription = if (en) "Cancel editing" else "Отменить редактирование",
            onClick = onCancel,
            size = 30.dp,
            iconSize = 14.dp,
            tint = colors.textMuted,
            shape = CircleShape,
        )
    }
}

@Composable
private fun BranchNavigation(message: ChatMessageRecord, en: Boolean, enabled: Boolean, select: (String, Int) -> Unit) {
    val count = message.branchCount
    if (count < 2) return
    val index = message.branchIndex
    val c = LocalVetroColors.current
    Row(Modifier.cardFill(CircleShape, c.card), verticalAlignment = Alignment.CenterVertically) {
        VetroIconAction(MindIcons.Left, if (en) "Previous branch" else "Предыдущая ветка",
            { select(message.id, -1) }, enabled = enabled && index > 1, size = 32.dp, iconSize = 14.dp)
        androidx.compose.animation.AnimatedContent(index, label = "branchCounter") { position ->
            Text("$position/$count", fontSize = 12.sp, color = c.textSecondary, fontWeight = FontWeight.Medium)
        }
        VetroIconAction(MindIcons.Right, if (en) "Next branch" else "Следующая ветка",
            { select(message.id, 1) }, enabled = enabled && index < count, size = 32.dp, iconSize = 14.dp)
    }
}

@Composable
internal fun VetroUserBubble(
    text: String,
    en: Boolean = false,
    isEditing: Boolean = false,
    canEdit: Boolean = true,
    onEdit: (() -> Unit)? = null,
    branches: @Composable () -> Unit = {},
    /** Set while this message is still flying in. */
    flight: SendFlight? = null,
    actions: Boolean = true,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val bubbleShape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp, bottomEnd = 6.dp, bottomStart = 18.dp)
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            kotlinx.coroutines.delay(1600)
            copied = false
        }
    }
    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.End,
        verticalArrangement = spacedBy(3.dp),
    ) {
        SelectionContainer {
            Box(
                modifier = Modifier
                    .landing(flight)
                    .widthIn(max = 520.dp)
                    .clip(bubbleShape)
                    .background(colors.bubbleUser, bubbleShape)
                    .then(
                        if (isEditing) Modifier.border(1.dp, colors.accentText.copy(alpha = 0.7f), bubbleShape)
                        else Modifier
                    )
                    .padding(horizontal = 15.dp, vertical = 10.dp),
            ) {
                Column(verticalArrangement = spacedBy(6.dp)) {
                    splitMedia(text).forEach { part ->
                        when (part) {
                            is MessagePart.Quote -> UserQuoteCard(quote = part.quote, en = en)
                            is MessagePart.Text -> part.text.trim().let { said ->
                                if (isFileSized(said)) TextFileCard(if (en) "Message.txt" else "Сообщение.txt", said, en)
                                else if (said.isNotEmpty()) FoldedText(said, en)
                            }
                            is MessagePart.Document -> {
                                // The words were found inside an attached text: its card is the place.
                                val mark = LocalSearchMark.current
                                if (mark != null && mark.needle in part.body.lowercase())
                                    SearchSpot(mark) { TextFileCard(part.name, part.body, en) }
                                else TextFileCard(part.name, part.body, en)
                            }
                            is MessagePart.Media -> Row(
                                Modifier.background(colors.inset, CircleShape).padding(horizontal = 11.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = spacedBy(7.dp),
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
        if (actions) Row(
            modifier = Modifier.padding(end = 2.dp),
            horizontalArrangement = spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            branches()
            if (onEdit != null) {
                VetroIconAction(
                    icon = MindIcons.Edit,
                    contentDescription = if (en) "Edit message" else "Редактировать сообщение",
                    size = 28.dp,
                    iconSize = 14.dp,
                    enabled = canEdit,
                    tint = if (isEditing) colors.accentText else colors.textMuted,
                    onClick = onEdit,
                )
            }
            VetroIconAction(
                icon = if (copied) MindIcons.Check else MindIcons.Copy,
                contentDescription = strings.copyMessage,
                size = 28.dp,
                iconSize = 14.dp,
                tint = if (copied) colors.onSuccess else colors.textMuted,
                onClick = {
                    copyToClipboard(plainMessage(text))
                    copied = true
                },
            )
        }
    }
}

@Composable
private fun VetroAssistantBubble(
    messageId: String,
    text: String,
    isStreaming: Boolean,
    onSpeak: ((String) -> Unit)?,
    branchModel: String? = null,
    onRegenerate: (() -> Unit)? = null,
    branches: @Composable () -> Unit = {},
    show: @Composable () -> Unit = {},
    en: Boolean = false,
    onCopiedSelection: () -> Unit = {},
    onQuoteSelection: (PendingQuote) -> Unit = {},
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

    AssistantFrame {
            if (text.isNotEmpty()) {
                ReportSelectionContainer(
                    messageId = messageId,
                    fullMarkdown = text,
                    en = en,
                    onCopied = onCopiedSelection,
                    onQuote = onQuoteSelection,
                ) {
                    VetroMessageRenderer(markdown = text)
                }
            }
            if (isStreaming) {
                ThinkingIndicator(strings.thinkingLabel, seed = text.length / 400)
            } else if (text.isNotEmpty()) {
                Row(
                    horizontalArrangement = spacedBy(4.dp),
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
                    show()
                    branches()
                    if (onRegenerate != null) {
                        VetroIconAction(
                            icon = Icons.Rounded.Refresh,
                            contentDescription = if (en) "Regenerate response" else "Перегенерировать ответ",
                            size = 28.dp,
                            iconSize = 16.dp,
                            tint = colors.textMuted,
                            onClick = onRegenerate,
                        )
                    }
                    if (onSpeak != null) {
                        VetroIconAction(
                            icon = Icons.AutoMirrored.Outlined.VolumeUp,
                            contentDescription = "TTS",
                            size = 28.dp,
                            iconSize = 15.dp,
                            tint = colors.textMuted,
                            onClick = { onSpeak(text) },
                        )
                    }
                }
                branchModel?.let { label ->
                    Text(label, color = colors.textSecondary, fontSize = 12.sp,
                        modifier = Modifier.padding(start = 6.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
    }
}

/** An answer is plain text on the page: only what the user said is set apart as a message. */
@Composable
private fun AssistantFrame(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 2.dp),
        verticalArrangement = spacedBy(10.dp), content = content)
}

@Composable
private fun ChatMenu(open: Boolean, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    ai.vetro.ui.components.VetroMenu(open, close, Modifier.width(if (isNext) 280.dp else 255.dp)) {
        Column(Modifier.padding(horizontal = if (isNext) 0.dp else 8.dp), content = content)
    }
}

/** A message that came in while the device was away rises into place, one after another. */
@Composable
private fun Modifier.arrival(id: String, arrived: Set<String>): Modifier {
    val next = isNext
    val enter = remember(id) { Animatable(if (id in arrived) 0f else 1f) }
    LaunchedEffect(id) {
        if (enter.value < 1f) {
            delay(arrived.indexOf(id).coerceIn(0, 5) * 90L)
            enter.animateTo(1f, if (next) MotionTokens.present() else tween(380, easing = FastOutSlowInEasing))
        }
    }
    return graphicsLayer {
        alpha = enter.value
        translationY = (1f - enter.value) * 28.dp.toPx()
    }
}

