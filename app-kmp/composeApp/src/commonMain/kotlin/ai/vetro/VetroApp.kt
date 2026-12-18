package ai.vetro

import ai.vetro.model.*
import ai.vetro.net.GenerationCancelled
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.VetroStrings
import ai.vetro.ui.i18n.stringsFor
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.screens.*
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroRadii
import ai.vetro.ui.theme.VetroStack
import ai.vetro.ui.theme.VetroTheme
import ai.vetro.update.AppUpdateManager
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal enum class NavSection(val title: String, val icon: ImageVector) {
    Chat("Chats", Icons.Outlined.ChatBubbleOutline),
    Models("Models", Icons.Outlined.Hub),
    Pipelines("Pipelines", Icons.Outlined.AccountTree),
    System("Compute", Icons.Outlined.Speed),
    Settings("Settings", Icons.Outlined.Tune),
}

internal fun NavSection.localizedTitle(s: VetroStrings): String = when (this) {
    NavSection.Chat -> s.navChat
    NavSection.Models -> s.navModels
    NavSection.Pipelines -> s.navPipelines
    NavSection.System -> s.navCompute
    NavSection.Settings -> s.navSettings
}

@Composable
internal fun VetroApp(host: LocalHost? = null) {
    var profile by remember {
        mutableStateOf(readDeviceConnection().takeIf { it.validForDevice(host != null) } ?: DeviceConnection())
    }
    LaunchedEffect(Unit) {
        AppUpdateManager.checkOnStartup()
    }
    var startNow by remember { mutableStateOf(false) }
    var saveError by remember { mutableStateOf(false) }

    fun select(next: DeviceConnection) {
        saveError = runCatching { writeDeviceConnection(next) }.isFailure
        profile = next
    }

    val activeStrings = remember(profile.language) { stringsFor(profile.language) }

    CompositionLocalProvider(LocalStrings provides activeStrings) {
        if (!profile.hasLanguage || !profile.themeChosen || profile.role == "unset") {
            val initialStep = when {
                !profile.hasLanguage -> OnboardingStep.Language
                !profile.themeChosen -> OnboardingStep.Theme
                else -> OnboardingStep.Connect
            }
            VetroTheme(darkTheme = profile.darkTheme) {
                VetroOnboardingFlow(
                    initialStep = initialStep,
                    initialLanguage = profile.language.ifEmpty { "ru" },
                    initialDarkTheme = profile.darkTheme,
                    hardware = null,
                    currentHostUrl = if (profile.address == LOCAL_HOST) "" else profile.address,
                    onLanguagePicked = { lang ->
                        select(profile.copy(language = lang))
                    },
                    onThemePicked = { dark ->
                        select(profile.copy(darkTheme = dark, themeChosen = true))
                    },
                    onSelectInferenceHost = { auto ->
                        startNow = true
                        select(profile.copy(role = "inference_host", address = LOCAL_HOST, autoStart = auto, themeChosen = true))
                    },
                    onConnectRemoteClient = { address ->
                        startNow = false
                        select(profile.copy(role = "remote_client", address = address, themeChosen = true))
                    },
                )
            }
        } else {
            key(profile.role, profile.address) {
                HostSession(
                    profile = profile,
                    host = host.takeIf { profile.local },
                    startNow = startNow,
                    saveError = saveError,
                    onAutoStart = { select(profile.copy(autoStart = it)) },
                    onLanguageChange = { select(profile.copy(language = it)) },
                    onThemeCached = { select(profile.copy(darkTheme = it)) },
                    onReset = {
                        startNow = false
                        select(profile.copy(role = "unset", address = LOCAL_HOST))
                    },
                )
            }
        }
    }
}

@Composable
private fun HostSession(
    profile: DeviceConnection,
    host: LocalHost?,
    startNow: Boolean,
    saveError: Boolean,
    onAutoStart: (Boolean) -> Unit,
    onLanguageChange: (String) -> Unit,
    onThemeCached: (Boolean) -> Unit,
    onReset: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val strings = LocalStrings.current
    val client = remember { VetroHostClient(profile.endpoint) }
    var remoteSettings by remember { mutableStateOf(AppSettings(darkTheme = profile.darkTheme)) }
    var connecting by remember { mutableStateOf(true) }
    val currentAutoStart by rememberUpdatedState(profile.autoStart)

    DisposableEffect(client) { onDispose { client.close() } }

    var hostConnected by remember { mutableStateOf(false) }
    var hostError by remember { mutableStateOf<String?>(null) }
    var statusToast by remember { mutableStateOf<String?>(null) }

    var settings by remember { mutableStateOf(AppSettings(darkTheme = profile.darkTheme)) }
    var hardware by remember { mutableStateOf<HardwareSnapshot?>(null) }
    var backends by remember { mutableStateOf<List<BackendStatus>>(emptyList()) }
    var secretStatuses by remember { mutableStateOf<List<SecretStatus>>(emptyList()) }
    var hfResults by remember { mutableStateOf<List<HfModelSummary>>(emptyList()) }
    var hfLoading by remember { mutableStateOf(false) }
    var selectedHfDetail by remember { mutableStateOf<HfModelDetail?>(null) }
    var detailLoading by remember { mutableStateOf(false) }

    var myModels by remember { mutableStateOf<List<ModelRecord>>(emptyList()) }
    var runningModels by remember { mutableStateOf<List<RunningModelInfo>>(emptyList()) }
    var downloads by remember { mutableStateOf<List<DownloadRecord>>(emptyList()) }
    var storage by remember { mutableStateOf<StorageSummary?>(null) }

    var chats by remember { mutableStateOf<List<ChatSession>>(emptyList()) }
    var selectedChatId by remember { mutableStateOf<String?>(null) }
    var messages by remember { mutableStateOf<List<ChatMessageRecord>>(emptyList()) }
    var selectedModelId by remember { mutableStateOf<String?>(null) }
    var streamingReply by remember { mutableStateOf("") }
    var generation by remember { mutableStateOf<Job?>(null) }
    var queue by remember { mutableStateOf<InferenceQueue?>(null) }
    var isStreaming by remember { mutableStateOf(false) }

    var savedPipelines by remember { mutableStateOf<List<PipelineRecord>>(emptyList()) }
    var pipelinePlan by remember { mutableStateOf<CompiledExecutionPlan?>(null) }
    var pipelineRunReport by remember { mutableStateOf<PipelineRunReport?>(null) }
    var pipelineRunning by remember { mutableStateOf(false) }

    var cloudTarget by remember { mutableStateOf<Pair<String, String>?>(null) }
    var cloudSessions by remember { mutableStateOf<CloudSessionsResponse?>(null) }

    var pairingQr by remember { mutableStateOf<PairingQrPayload?>(null) }
    var showQrModal by remember { mutableStateOf(false) }
    var qrLoading by remember { mutableStateOf(false) }
    var pairedClients by remember { mutableStateOf<List<PairedClientRecord>>(emptyList()) }
    var netDiagnostics by remember { mutableStateOf<NetworkDiagnosticsReport?>(null) }
    var updates by remember { mutableStateOf<List<ComponentUpdateStatus>>(emptyList()) }

    var activeSection by remember { mutableStateOf(NavSection.Chat) }

    // Auto-dismiss toasts smoothly after 4 seconds
    LaunchedEffect(statusToast) {
        if (statusToast != null) {
            delay(4_200)
            statusToast = null
        }
    }

    fun openPairingQr() {
        showQrModal = true
        qrLoading = true
        scope.launch {
            pairingQr = runCatching { client.createPairingQr() }.getOrNull()
            qrLoading = false
        }
    }

    suspend fun refreshCoreData() {
        runCatching {
            client.health()
            hostConnected = true
            hostError = null
            remoteSettings = client.getSettings()
            settings = remoteSettings.copy(
                deviceRole = profile.role,
                autoStartHost = currentAutoStart,
                darkTheme = profile.darkTheme,
            )
            connecting = false
            hardware = client.hardware()
            backends = client.backends()
            myModels = client.listModels()
            runningModels = client.listRunningModels()
            downloads = client.listDownloads()
            storage = client.storageSummary()
            chats = client.listChats()
            savedPipelines = client.listPipelines()
            secretStatuses = client.secretsStatus()
            pairedClients = client.listPairedClients()
            netDiagnostics = client.networkDiagnostics()
            updates = client.updatesStatus()
            cloudSessions = client.cloudSessions()
            if (hfResults.isEmpty() && !hfLoading) {
                hfLoading = true
                hfResults = runCatching { client.searchHf("GGUF", "all") }.getOrDefault(emptyList())
                hfLoading = false
            }
            if (selectedModelId == null && runningModels.isNotEmpty()) {
                selectedModelId = runningModels.firstOrNull { !it.isRemoteGpu }?.modelId
            }
        }.onFailure { err ->
            hostConnected = false
            hostError = err.message ?: "${strings.hostUnavailable} (${client.baseUrl})"
        }
    }

    suspend fun connect(start: Boolean) {
        connecting = true
        hostError = null
        try {
            if (start) host?.start()
            refreshCoreData()
        } catch (e: Exception) {
            hostConnected = false
            hostError = e.message
        } finally {
            connecting = false
        }
    }

    LaunchedEffect(Unit) {
        connect(startNow || currentAutoStart)
        var recoveries = 0
        while (true) {
            delay(4_000)
            if (connecting) continue
            if (!hostConnected) {
                if (host?.crashed == true && currentAutoStart && recoveries < 3) {
                    recoveries++
                    connect(true)
                } else if (runCatching { client.health() }.isSuccess) {
                    refreshCoreData()
                }
                continue
            }
            runCatching {
                client.health()
                hardware = client.hardware()
                downloads = client.listDownloads()
                runningModels = client.listRunningModels()
                cloudSessions = client.cloudSessions()
            }.onFailure {
                hostConnected = false
                hostError = strings.hostUnavailable
            }
        }
    }

    LaunchedEffect(activeSection, hostConnected, client.baseUrl) {
        queue = null
        if (activeSection == NavSection.System && hostConnected) {
            while (true) {
                queue = runCatching { client.jobs() }.getOrNull()
                delay(1_000)
            }
        }
    }

    VetroTheme(darkTheme = settings.darkTheme) {
        val colors = LocalVetroColors.current
        val backdrop = rememberVetroBackdrop()

        // Connecting / unreachable recovery screen
        if (settings.deviceRole == "unset") {
            VetroAtmosphericCanvas {
                Box(Modifier.fillMaxSize().vetroBackdropSource(backdrop))
                Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                    val shape = RoundedCornerShape(VetroRadii.CardOuter)
                    Column(
                        modifier = Modifier
                            .widthIn(max = 460.dp)
                            .fillMaxWidth()
                            .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Thick, colors.isDark)
                            .padding(28.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier.size(38.dp).clip(RoundedCornerShape(12.dp)).background(colors.accent),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(Icons.Rounded.AutoAwesome, null, tint = colors.textOnAccent, modifier = Modifier.size(20.dp))
                            }
                            Column {
                                Text(
                                    if (connecting) strings.connectingToHost else strings.hostUnavailable,
                                    color = colors.textPrimary,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 18.sp,
                                )
                                Text(client.baseUrl, color = colors.textMuted, fontSize = 12.sp)
                            }
                        }

                        if (connecting) {
                            LinearProgressIndicator(
                                modifier = Modifier.fillMaxWidth().clip(CircleShape),
                                color = colors.accentText,
                            )
                        } else {
                            Text(
                                text = if (host != null && !profile.autoStart && !startNow) {
                                    strings.autoStartDisabledHint
                                } else {
                                    hostError ?: strings.hostUnavailable
                                },
                                color = colors.textSecondary,
                                fontSize = 13.sp,
                            )
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                VetroPrimaryButton(
                                    text = if (host == null) strings.retryConnection else strings.startLocalHost,
                                    onClick = { scope.launch { connect(true) } },
                                    modifier = Modifier.weight(1f),
                                )
                                VetroSecondaryButton(
                                    text = strings.changeRoleOrHost,
                                    onClick = onReset,
                                )
                            }
                        }
                    }
                }
            }
            return@VetroTheme
        }

        // Main Application Shell (Vetro Fixik Desktop Sidebar Dock / Vetro Collection Mobile Frosted Capsule Dock)
        VetroAtmosphericCanvas {
            BoxWithConstraints(
                modifier = Modifier
                    .fillMaxSize()
                    .safeDrawingPadding()
                    .imePadding(),
            ) {
                val isWideDesktop = maxWidth >= 840.dp

                // 1) Content plane recorded into the live backdrop (for real Android 12+ glass diffusion)
                Row(
                    modifier = Modifier
                        .fillMaxSize()
                        .vetroBackdropSource(backdrop),
                ) {
                    if (isWideDesktop) {
                        Spacer(Modifier.width(280.dp))
                    }

                    Box(modifier = Modifier.weight(1f).fillMaxHeight()) {
                        Column(modifier = Modifier.fillMaxSize()) {
                            // Subtle connection warning strip when offline
                            val warning = cloudSessions?.alerts?.firstOrNull { it.warning3mActive }
                            if (warning != null && activeSection != NavSection.System) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(colors.warningSurface)
                                        .padding(horizontal = 16.dp, vertical = 6.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        "Cloud GPU · ${warning.minutesRemaining}m left",
                                        color = colors.onWarning,
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.Medium,
                                    )
                                    TextButton(onClick = { activeSection = NavSection.System }) {
                                        Text(strings.navCompute, color = colors.onWarning, fontSize = 12.sp)
                                    }
                                }
                            }
                            if (!hostConnected && hostError != null) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(colors.dangerSurface)
                                        .padding(horizontal = 16.dp, vertical = 7.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        hostError ?: strings.hostUnavailable,
                                        modifier = Modifier.weight(1f),
                                        color = colors.onDanger,
                                        fontSize = 12.sp,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    TextButton(onClick = { scope.launch { connect(true) } }) {
                                        Text(strings.refresh, color = colors.onDanger, fontSize = 12.sp)
                                    }
                                }
                            }
                            if (saveError) {
                                Text(
                                    text = if (strings.langCode == "en") "Could not persist local device settings."
                                    else "Не удалось сохранить локальные настройки на устройстве.",
                                    color = colors.onDanger,
                                    fontSize = 12.sp,
                                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                                )
                            }

                            Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                                AnimatedContent(
                                    targetState = activeSection,
                                    transitionSpec = {
                                        fadeIn(MotionTokens.easeEnter()) togetherWith fadeOut(MotionTokens.easeExit())
                                    },
                                    label = "sectionSwitch",
                                ) { section ->
                                    when (section) {
                                        NavSection.Chat -> ChatScreen(
                                            toolsEnabled = profile.local && hostConnected,
                                            onPlanTool = selectedModelId?.takeIf { id ->
                                                runningModels.any { it.modelId == id && !it.isRemoteGpu }
                                            }?.let { id ->
                                                { prompt ->
                                                    val answer = StringBuilder()
                                                    val request = VetroHostClient.OpenAiChatReq(
                                                        model = id,
                                                        messages = listOf(VetroHostClient.OpenAiMsg("user", prompt)),
                                                        temperature = 0.1f,
                                                        maxTokens = 1536,
                                                    )
                                                    client.streamChatCompletion(request).collect { chunk ->
                                                        answer.append(chunk)
                                                        require(answer.length <= 32000)
                                                    }
                                                    answer.toString()
                                                }
                                            },
                                            onSaveTool = { output ->
                                                val chatId = selectedChatId ?: client.createChat(
                                                    output.lineSequence().first().take(36),
                                                    selectedModelId,
                                                ).also {
                                                    chats = listOf(it) + chats
                                                    selectedChatId = it.id
                                                }.id
                                                val item = client.appendMessage(chatId, "tool", output, selectedModelId)
                                                if (selectedChatId == chatId) messages = messages + item
                                            },
                                            chats = chats,
                                            selectedChatId = selectedChatId,
                                            messages = messages,
                                            streamingReply = streamingReply,
                                            isStreaming = isStreaming,
                                            onStopGeneration = generation?.let { job -> { job.cancel() } },
                                            runningModels = runningModels,
                                            selectedModelId = selectedModelId,
                                            onSelectModel = { if (!isStreaming) selectedModelId = it },
                                            onCreateChat = {
                                                scope.launch {
                                                    val c = runCatching {
                                                        client.createChat(strings.newChat, selectedModelId)
                                                    }.getOrNull()
                                                    if (c != null) {
                                                        chats = listOf(c) + chats
                                                        selectedChatId = c.id
                                                        messages = emptyList()
                                                    }
                                                }
                                            },
                                            onSelectChat = { id ->
                                                selectedChatId = id
                                                scope.launch {
                                                    messages = runCatching { client.listMessages(id) }.getOrDefault(emptyList())
                                                }
                                            },
                                            onDeleteChat = { id ->
                                                scope.launch {
                                                    runCatching { client.deleteChat(id) }
                                                    chats = chats.filterNot { it.id == id }
                                                    if (selectedChatId == id) {
                                                        selectedChatId = null
                                                        messages = emptyList()
                                                    }
                                                }
                                            },
                                            onSendMessage = { text, temp, topP, maxTok ->
                                                val model = selectedModelId
                                                isStreaming = true
                                                streamingReply = ""
                                                scope.launch {
                                                    try {
                                                        val chatId = selectedChatId ?: client.createChat(text.take(40), model).also {
                                                            chats = listOf(it) + chats
                                                            selectedChatId = it.id
                                                        }.id
                                                        val userMessage = client.appendMessage(chatId, "user", text, model)
                                                        messages = messages + userMessage
                                                        val req = VetroHostClient.OpenAiChatReq(
                                                            model = model ?: "auto",
                                                            messages = messages.filter { it.role != "tool" }
                                                                .map { VetroHostClient.OpenAiMsg(it.role, it.content) },
                                                            temperature = temp,
                                                            topP = topP,
                                                            maxTokens = maxTok,
                                                        )
                                                        val acc = StringBuilder()
                                                        val stream = launch {
                                                            try {
                                                                client.streamChatCompletion(req).collect { chunk ->
                                                                    acc.append(chunk)
                                                                    streamingReply = acc.toString()
                                                                }
                                                            } catch (_: GenerationCancelled) {
                                                                statusToast = strings.interruptedLabel
                                                            } catch (e: CancellationException) {
                                                                throw e
                                                            } catch (e: Exception) {
                                                                statusToast = e.message ?: "Generation error"
                                                            }
                                                        }
                                                        generation = stream
                                                        stream.join()
                                                        generation = null
                                                        if (stream.isCancelled) statusToast = strings.interruptedLabel
                                                        if (acc.isNotEmpty()) {
                                                            val answer = acc.toString()
                                                            val saved = runCatching {
                                                                client.appendMessage(chatId, "assistant", answer, model)
                                                            }.getOrElse {
                                                                ChatMessageRecord(
                                                                    id = "a-${System.currentTimeMillis()}",
                                                                    chatId = chatId,
                                                                    role = "assistant",
                                                                    content = answer,
                                                                    modelId = model,
                                                                )
                                                            }
                                                            messages = messages + saved
                                                        }
                                                    } catch (e: CancellationException) {
                                                        throw e
                                                    } catch (e: Exception) {
                                                        statusToast = e.message ?: "Send failed"
                                                    } finally {
                                                        generation = null
                                                        streamingReply = ""
                                                        isStreaming = false
                                                    }
                                                }
                                            },
                                            onInsertRendererDemo = {},
                                            modulesSheet = if (hostConnected) { close, insert ->
                                                NativeModulesChatSheet(
                                                    client = client,
                                                    settings = settings,
                                                    activeModelId = selectedModelId,
                                                    activeChatId = selectedChatId,
                                                    onClose = close,
                                                    onInsertToDraft = insert,
                                                    onToast = { statusToast = it },
                                                )
                                            } else null,
                                            onSpeakMessage = if (hostConnected && settings.moduleVoiceEnabled) { text ->
                                                scope.launch {
                                                    runCatching { client.speakText(text, playLocally = true) }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            } else null,
                                            backdrop = backdrop,
                                            compactMode = !isWideDesktop,
                                            onOpenModels = { activeSection = NavSection.Models },
                                        )

                                        NavSection.Models -> ModelsHubScreen(
                                            hfResults = hfResults,
                                            hfLoading = hfLoading,
                                            myModels = myModels,
                                            runningModels = runningModels,
                                            downloads = downloads,
                                            storage = storage,
                                            selectedHfDetail = selectedHfDetail,
                                            detailLoading = detailLoading,
                                            onSearchHf = { q, task ->
                                                scope.launch {
                                                    hfLoading = true
                                                    hfResults = runCatching { client.searchHf(q, task) }.getOrDefault(emptyList())
                                                    hfLoading = false
                                                }
                                            },
                                            onOpenHfDetail = { repoId ->
                                                scope.launch {
                                                    detailLoading = true
                                                    selectedHfDetail = runCatching { client.hfModelDetail(repoId) }
                                                        .onFailure { statusToast = "Hugging Face: $repoId" }
                                                        .getOrNull()
                                                    detailLoading = false
                                                }
                                            },
                                            onDismissHfDetail = { selectedHfDetail = null; detailLoading = false },
                                            onStartDownload = { name, repo, file, task ->
                                                scope.launch {
                                                    runCatching { client.startDownload(name, repo, file, task) }
                                                        .onSuccess {
                                                            statusToast = "SHA-256 download queued: $name"
                                                            downloads = client.listDownloads()
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onCancelDownload = { id ->
                                                scope.launch {
                                                    runCatching { client.cancelDownload(id) }
                                                    downloads = runCatching { client.listDownloads() }.getOrDefault(downloads)
                                                }
                                            },
                                            onImportLocalModel = { path ->
                                                scope.launch {
                                                    runCatching { client.importLocalModel(path) }
                                                        .onSuccess { m ->
                                                            statusToast = "${m.displayName} (${m.format.uppercase()})"
                                                            myModels = client.listModels()
                                                            storage = client.storageSummary()
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onStartModel = { id ->
                                                scope.launch {
                                                    statusToast = if (backends.none { it.id == "llama_cpp" && it.available } &&
                                                        myModels.any { it.id == id && it.format == "gguf" }
                                                    ) {
                                                        "Installing llama.cpp engine…"
                                                    } else "${strings.start}…"
                                                    runCatching { client.startModel(id) }
                                                        .onSuccess { rm ->
                                                            statusToast = "${rm.modelName} · :${rm.port} (ngl=${rm.gpuLayers})"
                                                            runningModels = client.listRunningModels()
                                                            selectedModelId = rm.modelId
                                                            backends = client.backends()
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onStopModel = { id ->
                                                scope.launch {
                                                    runCatching { client.stopModel(id) }.onFailure { statusToast = it.message }
                                                    runningModels = runCatching { client.listRunningModels() }.getOrDefault(emptyList())
                                                }
                                            },
                                            onDeleteModel = { id ->
                                                scope.launch {
                                                    runCatching { client.deleteModel(id) }.onFailure { statusToast = it.message }
                                                    myModels = runCatching { client.listModels() }.getOrDefault(emptyList())
                                                    storage = runCatching { client.storageSummary() }.getOrNull()
                                                }
                                            },
                                            onOpenCloudForModel = { repo, file ->
                                                cloudTarget = repo to file
                                                activeSection = NavSection.System
                                            },
                                            onOpenChatWithModel = { id ->
                                                selectedModelId = id
                                                activeSection = NavSection.Chat
                                            },
                                        )

                                        NavSection.Pipelines -> PipelinesScreen(
                                            availableModels = myModels,
                                            savedPipelines = savedPipelines,
                                            validationPlan = pipelinePlan,
                                            runReport = pipelineRunReport,
                                            isRunning = pipelineRunning,
                                            onSavePipeline = { graph ->
                                                scope.launch {
                                                    runCatching { client.savePipeline(graph) }
                                                        .onSuccess {
                                                            statusToast = "${strings.save}: ${graph.name}"
                                                            savedPipelines = client.listPipelines()
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onValidatePipeline = { graph ->
                                                scope.launch {
                                                    pipelinePlan = runCatching { client.validatePipeline(graph) }.getOrNull()
                                                }
                                            },
                                            onRunPipeline = { graph, inputs ->
                                                scope.launch {
                                                    pipelineRunning = true
                                                    pipelineRunReport = runCatching { client.runPipeline(graph, inputs) }.getOrNull()
                                                    pipelineRunning = false
                                                }
                                            },
                                        )

                                        NavSection.System -> SystemAndCloudScreen(
                                            queue = queue,
                                            onCancelJob = { id ->
                                                scope.launch {
                                                    runCatching { client.cancelJob(id) }.onFailure { statusToast = it.message }
                                                }
                                            },
                                            hardware = hardware,
                                            backends = backends,
                                            runningModels = runningModels,
                                            cloudPanel = {
                                                CloudPanel(
                                                    client,
                                                    cloudTarget,
                                                    cloudSessions,
                                                    profile.local,
                                                    tpuConfigured = secretStatuses.any { it.key == "gcp_tpu_token" && it.configured },
                                                    colabConfigured = secretStatuses.any { it.key == "colab_oauth_token" && it.configured },
                                                    vastConfigured = secretStatuses.any { it.key == "vast_api_key" && it.configured },
                                                    runpodConfigured = secretStatuses.any { it.key == "runpod_api_key" && it.configured },
                                                    onSettings = { activeSection = NavSection.Settings },
                                                    onModels = { activeSection = NavSection.Models },
                                                    onRefresh = {
                                                        cloudSessions = client.cloudSessions()
                                                        runningModels = client.listRunningModels()
                                                    },
                                                    onChat = { session ->
                                                        selectedModelId = session.chatModelId
                                                        selectedChatId = null
                                                        messages = emptyList()
                                                        activeSection = NavSection.Chat
                                                    },
                                                    canChat = !isStreaming,
                                                )
                                            },
                                            onStopLocalModel = { id ->
                                                scope.launch {
                                                    runCatching { client.stopModel(id) }.onFailure { statusToast = it.message }
                                                    runningModels = runCatching { client.listRunningModels() }.getOrDefault(emptyList())
                                                }
                                            },
                                        )

                                        NavSection.Settings -> SettingsScreen(
                                            settings = settings,
                                            secretStatuses = secretStatuses,
                                            pairingQr = pairingQr,
                                            pairedClients = pairedClients,
                                            networkDiagnostics = netDiagnostics,
                                            updates = updates,
                                            onUpdateSettings = { next ->
                                                val changedAutoStart = settings.autoStartHost != next.autoStartHost
                                                val changedTheme = settings.darkTheme != next.darkTheme
                                                settings = next
                                                if (changedTheme) onThemeCached(next.darkTheme)
                                                if (changedAutoStart) {
                                                    onAutoStart(next.autoStartHost)
                                                } else {
                                                    val payload = next.copy(
                                                        deviceRole = remoteSettings.deviceRole,
                                                        autoStartHost = remoteSettings.autoStartHost,
                                                    )
                                                    scope.launch {
                                                        runCatching { client.saveSettings(payload) }
                                                            .onFailure { statusToast = it.message }
                                                    }
                                                }
                                            },
                                            onSaveSecret = { key, value ->
                                                scope.launch {
                                                    runCatching { client.setSecret(key, value) }
                                                        .onSuccess {
                                                            statusToast = "Keychain: $key"
                                                            secretStatuses = client.secretsStatus()
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onDeleteSecret = { key ->
                                                scope.launch {
                                                    runCatching { client.deleteSecret(key) }.onFailure { statusToast = it.message }
                                                    secretStatuses = runCatching { client.secretsStatus() }.getOrDefault(secretStatuses)
                                                }
                                            },
                                            onGenerateQr = {
                                                scope.launch {
                                                    pairingQr = runCatching { client.createPairingQr() }.getOrNull()
                                                }
                                            },
                                            onRevokeClient = { id ->
                                                scope.launch {
                                                    runCatching { client.revokePairedClient(id) }
                                                    pairedClients = runCatching { client.listPairedClients() }.getOrDefault(pairedClients)
                                                }
                                            },
                                            onResetRole = {
                                                if (!isStreaming && !pipelineRunning) onReset()
                                            },
                                            modulesSection = {
                                                NativeModulesSettingsSection(
                                                    client = client,
                                                    settings = settings,
                                                    local = profile.local,
                                                    onUpdateSettings = { next ->
                                                        settings = next
                                                        val payload = next.copy(
                                                            deviceRole = remoteSettings.deviceRole,
                                                            autoStartHost = remoteSettings.autoStartHost,
                                                        )
                                                        scope.launch {
                                                            runCatching { client.saveSettings(payload) }
                                                                .onFailure { statusToast = it.message }
                                                        }
                                                    },
                                                    onToast = { statusToast = it },
                                                )
                                            },
                                            currentLanguage = profile.language,
                                            onChangeLanguage = onLanguageChange,
                                            onOpenQrModal = { openPairingQr() },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                // 2) SIBLING frosted glass chrome (drawn AFTER backdrop source for true Android 12+ blur!)
                if (isWideDesktop) {
                    VetroDesktopSidebarDock(
                        modifier = Modifier
                            .align(Alignment.CenterStart)
                            .padding(12.dp)
                            .width(256.dp)
                            .fillMaxHeight()
                            .zIndex(VetroStack.Dock),
                        backdrop = backdrop,
                        activeSection = activeSection,
                        hostConnected = hostConnected,
                        isLocalHost = profile.local,
                        chats = chats,
                        selectedChatId = selectedChatId,
                        onSelectSection = { activeSection = it },
                        onNewChat = {
                            activeSection = NavSection.Chat
                            selectedChatId = null
                            messages = emptyList()
                        },
                        onSelectChat = { id ->
                            activeSection = NavSection.Chat
                            selectedChatId = id
                            scope.launch {
                                messages = runCatching { client.listMessages(id) }.getOrDefault(emptyList())
                            }
                        },
                        onDeleteChat = { id ->
                            scope.launch {
                                runCatching { client.deleteChat(id) }
                                chats = chats.filterNot { it.id == id }
                                if (selectedChatId == id) {
                                    selectedChatId = null
                                    messages = emptyList()
                                }
                            }
                        },
                        onOpenQr = { openPairingQr() },
                    )
                } else {
                    // Compact / Mobile floating frosted top bar
                    Row(
                        modifier = Modifier
                            .align(Alignment.TopCenter)
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 10.dp)
                            .zIndex(VetroStack.Dock),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val pillShape = RoundedCornerShape(VetroRadii.Pill)
                        Row(
                            modifier = Modifier
                                .vetroFrostedGlass(backdrop, pillShape, GlassSurfaceKind.Dock, colors.isDark)
                                .padding(horizontal = 14.dp, vertical = 9.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(7.dp)
                                    .clip(CircleShape)
                                    .background(if (hostConnected) colors.onSuccess else colors.danger)
                            )
                            Text(
                                text = AppMeta.NAME,
                                color = colors.textPrimary,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                text = activeSection.localizedTitle(strings),
                                color = colors.textMuted,
                                fontSize = 12.sp,
                            )
                        }

                        if (profile.local) {
                            Box(
                                modifier = Modifier
                                    .size(40.dp)
                                    .vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, colors.isDark)
                                    .vetroClickable(shape = CircleShape, onClick = { openPairingQr() }),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(Icons.Rounded.QrCode2, strings.pairDevice, tint = colors.accentText, modifier = Modifier.size(20.dp))
                            }
                        }
                    }

                    // Compact / Mobile Floating 8-Layer Frosted Glass Capsule Dock + Detached Action CTA
                    VetroFloatingCapsuleDock(
                        items = NavSection.entries.map { it to it.icon },
                        selected = activeSection,
                        onSelect = { activeSection = it },
                        backdrop = backdrop,
                        actionIcon = Icons.Rounded.EditNote,
                        actionDescription = strings.newChat,
                        onActionClick = {
                            activeSection = NavSection.Chat
                            selectedChatId = null
                            messages = emptyList()
                        },
                        modifier = Modifier
                            .align(Alignment.BottomCenter)
                            .padding(bottom = 14.dp)
                            .zIndex(VetroStack.Dock),
                    )
                }

                // 3) Floating Frosted Toast Plate (top-center)
                AppUpdateFloatingBanner(
                    backdrop = backdrop,
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(top = if (isWideDesktop) 16.dp else 64.dp, start = 20.dp, end = 20.dp)
                        .zIndex(VetroStack.Toast + 1f),
                )

                AnimatedVisibility(
                    visible = statusToast != null,
                    enter = slideInVertically(MotionTokens.notificationArrive()) { -it } + fadeIn(MotionTokens.easeEnter()),
                    exit = slideOutVertically(MotionTokens.springExit()) { -it } + fadeOut(MotionTokens.easeExit()),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(top = if (isWideDesktop) 16.dp else 64.dp, start = 20.dp, end = 20.dp)
                        .zIndex(VetroStack.Toast),
                ) {
                    val toastShape = RoundedCornerShape(VetroRadii.Menu)
                    Row(
                        modifier = Modifier
                            .widthIn(max = 480.dp)
                            .vetroFrostedGlass(backdrop, toastShape, GlassSurfaceKind.Notification, colors.isDark)
                            .padding(horizontal = 16.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = statusToast.orEmpty(),
                            color = colors.textPrimary,
                            fontSize = 13.sp,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        VetroIconAction(
                            icon = Icons.Rounded.Close,
                            contentDescription = strings.close,
                            size = 26.dp,
                            iconSize = 15.dp,
                            onClick = { statusToast = null },
                        )
                    }
                }

                // 4) Pairing QR Code Modal
                if (showQrModal) {
                    PairingQrDialog(
                        payload = pairingQr,
                        loading = qrLoading,
                        lanEnabled = settings.lanRemoteEnabled,
                        backdrop = backdrop,
                        onRegenerate = { openPairingQr() },
                        onEnableLan = if (profile.local && !settings.lanRemoteEnabled) {
                            {
                                val next = settings.copy(lanRemoteEnabled = true)
                                settings = next
                                scope.launch {
                                    runCatching { client.saveSettings(next) }
                                    openPairingQr()
                                }
                            }
                        } else null,
                        onDismiss = { showQrModal = false },
                    )
                }
            }
        }
    }
}

/**
 * Vetro Fixik Floating Frosted Sidebar Dock (256dp wide, 20dp corners, leading selection bar).
 */
@Composable
private fun VetroDesktopSidebarDock(
    modifier: Modifier,
    backdrop: VetroBackdropState,
    activeSection: NavSection,
    hostConnected: Boolean,
    isLocalHost: Boolean,
    chats: List<ChatSession>,
    selectedChatId: String?,
    onSelectSection: (NavSection) -> Unit,
    onNewChat: () -> Unit,
    onSelectChat: (String) -> Unit,
    onDeleteChat: (String) -> Unit,
    onOpenQr: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val strings = LocalStrings.current
    val shape = RoundedCornerShape(VetroRadii.Sidebar)

    Column(
        modifier = modifier
            .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Sidebar, colors.isDark)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        // Brand Header + New Chat button (Vetro Fixik §9.1)
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                    Box(
                        modifier = Modifier
                            .size(28.dp)
                            .clip(RoundedCornerShape(8.dp))
                            .background(colors.accent),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.AutoAwesome, null, tint = colors.textOnAccent, modifier = Modifier.size(16.dp))
                    }
                Column {
                    Text(
                        text = AppMeta.NAME,
                        color = colors.textPrimary,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(6.dp)
                                .clip(CircleShape)
                                .background(if (hostConnected) colors.onSuccess else colors.danger)
                        )
                        Text(
                            text = AppMeta.VERSION,
                            color = colors.textMuted,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
            VetroIconAction(
                icon = Icons.Outlined.EditNote,
                contentDescription = strings.newChat,
                tint = colors.textPrimary,
                size = 34.dp,
                iconSize = 19.dp,
                onClick = onNewChat,
            )
        }

        // Primary workspace navigation
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            listOf(NavSection.Chat, NavSection.Models, NavSection.Pipelines, NavSection.System).forEach { sec ->
                SidebarNavRow(
                    icon = sec.icon,
                    label = sec.localizedTitle(strings),
                    selected = activeSection == sec,
                    onClick = { onSelectSection(sec) },
                )
            }
        }

        HorizontalDivider(color = colors.separator, modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp))

        // Conversation history list (Vetro Fixik sidebar timeline)
        VetroSectionLabel(
            text = strings.chatsHistory,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 2.dp),
        )

        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            if (chats.isEmpty()) {
                item {
                    Text(
                        text = strings.noChatsYet,
                        color = colors.textMuted,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                    )
                }
            } else {
                items(chats, key = { it.id }) { session ->
                    val isPicked = activeSection == NavSection.Chat && session.id == selectedChatId
                    val rowShape = RoundedCornerShape(VetroRadii.Row)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(36.dp)
                            .clip(rowShape)
                            .background(if (isPicked) colors.fillSelected else Color.Transparent, rowShape)
                            .vetroClickable(
                                shape = rowShape,
                                hoverColor = colors.fillHover,
                                pressColor = colors.fillPressed,
                                pressedScale = 0.985f,
                                onClick = { onSelectChat(session.id) },
                            )
                            .padding(start = 10.dp, end = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = session.title.ifBlank { strings.newChat },
                            color = if (isPicked) colors.textPrimary else colors.textSecondary,
                            fontSize = 13.sp,
                            fontWeight = if (isPicked) FontWeight.Medium else FontWeight.Normal,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        VetroIconAction(
                            icon = Icons.Outlined.Close,
                            contentDescription = strings.deleteChat,
                            tint = colors.textMuted,
                            size = 26.dp,
                            iconSize = 14.dp,
                            onClick = { onDeleteChat(session.id) },
                        )
                    }
                }
            }
        }

        // Footer actions (Pair Phone QR + Settings)
        HorizontalDivider(color = colors.separator, modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp))
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (isLocalHost) {
                SidebarNavRow(
                    icon = Icons.Rounded.QrCode2,
                    label = strings.pairDevice,
                    selected = false,
                    accentIcon = true,
                    onClick = onOpenQr,
                )
            }
            SidebarNavRow(
                icon = NavSection.Settings.icon,
                label = strings.navSettings,
                selected = activeSection == NavSection.Settings,
                onClick = { onSelectSection(NavSection.Settings) },
            )
        }
    }
}

@Composable
private fun SidebarNavRow(
    icon: ImageVector,
    label: String,
    selected: Boolean,
    accentIcon: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val rowShape = RoundedCornerShape(VetroRadii.Row)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(38.dp)
            .clip(rowShape)
            .background(if (selected) colors.fillSelected else Color.Transparent, rowShape)
            .vetroClickable(
                shape = rowShape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.98f,
                onClick = onClick,
            ),
    ) {
        // Leading selection indicator bar (Vetro Fixik pattern)
        if (selected) {
            Box(
                modifier = Modifier
                    .align(Alignment.CenterStart)
                    .padding(start = 3.dp)
                    .width(3.dp)
                    .height(18.dp)
                    .clip(CircleShape)
                    .background(colors.accentText)
            )
        }
        Row(
            modifier = Modifier.fillMaxSize().padding(horizontal = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = when {
                    selected || accentIcon -> colors.accentText
                    else -> colors.textSecondary
                },
                modifier = Modifier.size(19.dp),
            )
            Text(
                text = label,
                color = if (selected) colors.textPrimary else colors.textSecondary,
                fontSize = 13.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
