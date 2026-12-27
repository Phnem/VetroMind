package ai.vetro

import androidx.compose.material.icons.outlined.Cloud
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.model.*
import kotlinx.coroutines.sync.withLock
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
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.SizeTransform
import kotlinx.coroutines.withTimeoutOrNull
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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.withContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal enum class NavSection(val title: String, val icon: ImageVector) {
    Chat("Chats", MindIcons.Chat),
    Models("Models", MindIcons.Models),
    Pipelines("Pipelines", MindIcons.Pipeline),
    System("System", MindIcons.System),
    Cloud("Cloud GPU", androidx.compose.material.icons.Icons.Outlined.Cloud),
    Settings("Settings", MindIcons.Tune),
}

internal fun NavSection.localizedTitle(s: VetroStrings): String = when (this) {
    NavSection.Chat -> s.navChat
    NavSection.Models -> s.navModels
    NavSection.Pipelines -> s.navPipelines
    NavSection.System -> if (s.langCode == "en") "System" else "Система"
    NavSection.Cloud -> "Cloud GPU"
    NavSection.Settings -> s.navSettings
}

@Composable
internal fun VetroApp(host: LocalHost? = null) {
    var profile by remember {
        mutableStateOf(readDeviceConnection().takeIf { it.validForDevice(host != null) } ?: DeviceConnection())
    }
    LaunchedEffect(Unit) {
        // The app can stay open for days, in the tray or in recents.
        while (true) {
            AppUpdateManager.checkAuto()
            delay(5 * 60_000L)
        }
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
                WithUpdateBanner { VetroOnboardingFlow(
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
                    onConnectRemoteClient = { address, token, tunnel ->
                        startNow = false
                        select(profile.copy(role = "remote_client", address = address, token = token, tunnel = tunnel, themeChosen = true))
                    },
                ) }
            }
        } else {
            key(profile.role, profile.address, profile.tunnel) {
                HostSession(
                    profile = profile,
                    host = host.takeIf { profile.local },
                    startNow = startNow,
                    saveError = saveError,
                    onAutoStart = { select(profile.copy(autoStart = it)) },
                    onLanguageChange = { select(profile.copy(language = it)) },
                    onThemeCached = { select(profile.copy(darkTheme = it)) },
                    onAgentMode = { select(profile.copy(agentMode = it)) },
                    onReset = {
                        startNow = false
                        select(profile.copy(role = "unset", address = LOCAL_HOST, token = "", tunnel = ""))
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
    onAgentMode: (Boolean) -> Unit,
    onReset: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val strings = LocalStrings.current
    val client = remember { VetroHostClient(profile.liveEndpoint(), profile.token.takeIf { !profile.local }) }
    val library = remember(client) { ProviderLibrary(client, scope) }
    var remoteSettings by remember { mutableStateOf(AppSettings(darkTheme = profile.darkTheme)) }
    var connecting by remember { mutableStateOf(true) }
    // The host does not open before LAN, iroh and Cloudflare all work. VETRO_SKIP_REMOTE_GATE=1 is for development only.
    var remoteReady by remember { mutableStateOf(!profile.local || System.getenv("VETRO_SKIP_REMOTE_GATE") == "1") }
    val currentAutoStart by rememberUpdatedState(profile.autoStart)

    DisposableEffect(client) { onDispose { client.close() } }

    var hostConnected by remember { mutableStateOf(false) }
    val cache = remember(client) { historyCache(profile) }
    var offlineChat by remember(client) { mutableStateOf<String?>(null) }
    val resetConnection: () -> Unit = {
        stopRunAlerts()
        notificationTarget.value = null
        scope.launch {
            if (cache != null) kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                runCatching { cache.erase() }
            }
            onReset()
        }
    }
    var hostError by remember { mutableStateOf<String?>(null) }
    var statusToast by remember { mutableStateOf<String?>(null) }
    var cloudflare by remember { mutableStateOf<CloudflareStatus?>(null) }
    var showCloudflare by remember { mutableStateOf(false) }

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
    // Discard late history responses when the user has already opened another path.
    var switchingBranch by remember(client) { mutableStateOf(false) }
    var selectionVersion by remember(client) { mutableStateOf(0) }
    var projects by remember { mutableStateOf<List<ChatProject>>(emptyList()) }
    var selectedProjectId by remember { mutableStateOf<String?>(null) }
    var showProjects by remember { mutableStateOf(false) }
    var messages by remember { mutableStateOf<List<ChatMessageRecord>>(emptyList()) }
    // Where a search result leads: the chat scrolls there once its messages are in.
    var searchMark by remember(client) { mutableStateOf<SearchMark?>(null) }
    var selectedModelId by remember { mutableStateOf<String?>(null) }
    val efforts = remember { mutableStateMapOf<String, Int>() }
    val promptGate = remember(client) { kotlinx.coroutines.sync.Mutex() }
    var queueRevision by remember(client) { mutableIntStateOf(0) }
    var promptQueue by remember(client, selectedChatId) { mutableStateOf(PromptQueue()) }
    var queue by remember { mutableStateOf<InferenceQueue?>(null) }
    var isStreaming by remember { mutableStateOf(false) }
    val runs = remember { RunSession(client, scope) }
    var activeRuns by remember { mutableStateOf<List<AgentRunBrief>>(emptyList()) }
    val drafts = remember(client.baseUrl) { ai.vetro.ui.screens.ChatDrafts() }
    var engines by remember { mutableStateOf<Map<String, EngineChoice>>(emptyMap()) }
    var engineInstall by remember { mutableStateOf<EngineInstallStatus?>(null) }
    var engineSheet by remember { mutableStateOf<String?>(null) }
    // The model to start as soon as its engine is in place.
    var startAfterInstall by remember { mutableStateOf<String?>(null) }

    var savedPipelines by remember { mutableStateOf<List<PipelineRecord>>(emptyList()) }
    // The pipeline of a chat that does not exist yet: it is created by the first message.
    var pipelineDraft by remember { mutableStateOf<String?>(null) }
    /** `pipeline:<id>` while the chat on screen belongs to a pipeline. It answers instead of the picked model. */
    fun pipelineRoute(): String? =
        if (selectedChatId == null) pipelineDraft?.let { PIPELINE_ROUTE + it }
        else chats.firstOrNull { it.id == selectedChatId }?.modelId?.takeIf { it.startsWith(PIPELINE_ROUTE) }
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
    var showMcpManager by remember { mutableStateOf(false) }
    var showVca by remember { mutableStateOf(false) }
    var historyVisible by remember { mutableStateOf(false) }
    var showSearch by remember { mutableStateOf(false) }
    var settingsPage by remember { mutableIntStateOf(0) }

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

    // A slow model catalogue or an unavailable provider must not take the chat offline.
    suspend fun optional(load: suspend () -> Unit) {
        try {
            withTimeoutOrNull(7_000) { load() }
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            // Retain the last good value and retry on the next refresh.
        }
    }

    suspend fun refreshModels() {
        myModels = client.listModels()
        storage = client.storageSummary()
        engines = myModels.filter { it.format == "gguf" && it.task != "text-to-image" }.mapNotNull { m -> runCatching { m.id to client.engineChoice(m.id) }.getOrNull() }.toMap()
    }

    suspend fun runFinished(chatId: String) {
        runs.live?.takeIf { it.chatId == chatId && it.message == null }?.error?.let { statusToast = it }
        chats = client.listChats()
        runningModels = client.listRunningModels()
        if (selectedChatId == chatId) messages = client.listMessages(chatId)
    }

    fun revise(target: String, edit: String?, temp: Float, topP: Float, max: Int, overrideModel: String? = null) {
        val chat = selectedChatId ?: return
        val original = messages
        val last = original.lastOrNull()?.id ?: return
        val model = pipelineRoute() ?: overrideModel ?: selectedModelId ?: original.lastOrNull()?.modelId ?: return
        if (runs.live != null || isStreaming) return
        val reasoning = listOf(null, "low", "medium", "high")[efforts[model] ?: 0]
        isStreaming = true
        scope.launch {
            try {
                val started = client.startRun(chat, edit.orEmpty(), model, profile.agentMode,
                    true, temp, topP, max.takeIf { it > 0 }, reasoning, target, last)
                if (selectedChatId == chat) runs.follow(started.runId, chat, ::runFinished)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                statusToast = e.message ?: "Не удалось перегенерировать ответ"
            } finally { isStreaming = false }
        }
    }

    LaunchedEffect(client, selectedChatId, hostConnected, runs.following, queueRevision) {
        val chat = selectedChatId ?: return@LaunchedEffect
        if (!hostConnected) return@LaunchedEffect
        do {
            try {
                val next = client.promptQueue(chat)
                if (selectedChatId == chat) promptQueue = next
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { /* Older hosts do not have this endpoint. */ }
            delay(3000)
        } while (runs.following != null || promptQueue.items.isNotEmpty())
    }

    // Work started on another device shows up here by itself, and the other way round.
    suspend fun syncRuns() {
        val selection = selectionVersion
        val now = client.activeRuns()
        val before = activeRuns
        activeRuns = now
        val open = selectedChatId
        val mine = now.firstOrNull { it.chatId == open }
        if (mine != null && runs.following != mine.id) {
            val rows = client.listMessages(mine.chatId)
            if (selectedChatId != open || selectionVersion != selection || switchingBranch) return
            messages = rows
            runs.follow(mine.id, mine.chatId, ::runFinished)
        }
        val known = chats.associate { it.id to it.updatedAtMs }
        val fresh = client.listChats()
        if (selectionVersion != selection || switchingBranch) return
        if (fresh != chats) {
            chats = fresh
            if (fresh.any { chat -> chat.projectId != null && projects.none { it.id == chat.projectId } }) {
                runCatching { client.listProjects() }.onSuccess { projects = it }
            }
            val changed = open != null && fresh.firstOrNull { it.id == open }?.updatedAtMs != known[open]
            if (open != null && changed && mine == null && runs.live == null && !isStreaming) {
                val rows = client.listMessages(open)
                if (selectedChatId == open && selectionVersion == selection && !switchingBranch) messages = rows
            }
        }
        now.firstOrNull { run -> run.waiting && run.chatId != open && before.none { it.id == run.id && it.waiting } }?.let { run ->
            statusToast = "Модель ждёт вашего ответа: " + (fresh.firstOrNull { it.id == run.chatId }?.title ?: "другой чат")
        }
    }

    LaunchedEffect(hostConnected, runs.following, selectedChatId) {
        if (hostConnected && runs.following == null && selectedChatId != null) optional { syncRuns() }
    }

    // A phone that was away comes back to the chat it left, not to a different screen: the link is restored
    // behind it, and what happened meanwhile slides in.
    var hasScreen by remember(client) { mutableStateOf(false) }
    var restoring by remember(client) { mutableStateOf(cache != null) }
    var showSaved by remember(client) { mutableStateOf(false) }
    var arrived by remember(client) { mutableStateOf(emptySet<String>()) }
    var linkLost by remember(client) { mutableStateOf(false) }
    var linkStale by remember(client) { mutableStateOf(false) }
    var justSynced by remember(client) { mutableStateOf(false) }
    LaunchedEffect(hostConnected) {
        justSynced = false
        linkStale = false
        if (!hostConnected) {
            linkLost = true
            delay(8_000)
            linkStale = true
        } else {
            showSaved = false
            if (linkLost) {
                linkLost = false
                justSynced = true
                delay(1_400)
                justSynced = false
            }
        }
    }
    LaunchedEffect(arrived) {
        if (arrived.isNotEmpty()) {
            delay(2_500)
            arrived = emptySet()
        }
    }
    LaunchedEffect(cache, hostConnected) {
        val store = cache ?: return@LaunchedEffect
        if (!hostConnected) return@LaunchedEffect
        snapshotFlow {
            LastScreen(selectedChatId, selectedProjectId, pipelineDraft, selectedModelId, messages, chats, projects,
                savedPipelines, runningModels, myModels, settings)
        }.collectLatest { screen ->
            delay(400)
            withContext(Dispatchers.IO) { runCatching { store.saveScreen(screen.encode()) } }
        }
    }

    suspend fun restoreScreen(store: HistoryCache) {
        val last = withContext(Dispatchers.IO) { runCatching { store.screen()?.let(::decodeScreen) }.getOrNull() } ?: return
        selectedChatId = last.chat
        selectedProjectId = last.project
        pipelineDraft = last.pipelineDraft
        selectedModelId = last.model
        messages = last.messages
        chats = last.chats
        projects = last.projects
        savedPipelines = last.pipelines
        runningModels = last.running
        myModels = last.models
        // Shown only. They may be old, so nothing is saved to the host before its own have arrived.
        settings = last.settings.copy(deviceRole = profile.role, darkTheme = profile.darkTheme)
        hasScreen = true
    }

    val stillSyncing = if (strings.langCode == "en") "Still syncing with the PC" else "Идёт синхронизация с ПК"

    /** Brings the open chat up to date before the screen says that it is. */
    suspend fun catchUp() = optional {
        val fresh = client.listChats()
        val open = selectedChatId
        chats = fresh
        if (open != null && fresh.none { it.id == open }) {
            // Deleted on the PC while this device was away.
            selectedChatId = null
            messages = emptyList()
        } else if (open != null && !isStreaming && runs.live == null) {
            val rows = client.listMessages(open)
            if (selectedChatId == open) {
                arrived = arrivals(messages, rows)
                messages = rows
            }
        }
    }

    LaunchedEffect(hostConnected, cache) {
        if (!hostConnected || cache == null) return@LaunchedEffect
        while (true) {
            try { cache.refresh(client) }
            catch (e: CancellationException) { throw e }
            catch (_: Exception) { delay(20_000) }
            delay(10_000)
        }
    }

    suspend fun refreshDownloads() {
        val moving = setOf("downloading", "queued", "verifying")
        val previous = downloads
        downloads = client.listDownloads()
        // An MCP download may both start and finish between polls.
        var changed = downloads.any { now -> now.status == "completed" && previous.none { it.id == now.id } }
        for (old in previous.filter { it.status in moving }) {
            val now = downloads.firstOrNull { it.id == old.id }
            if (now != null && now.status in moving) continue
            if (now?.status == "failed") statusToast = now.errorMessage ?: "Не удалось получить ${old.filename}"
            else if (now?.status != "cancelled") statusToast = "Готово: ${old.filename.substringAfterLast('/').substringAfterLast('\\')}"
            changed = true
        }
        if (changed) refreshModels()
    }

    suspend fun pollLiveData() = kotlinx.coroutines.supervisorScope {
        launch { optional { syncRuns() } }
        launch { optional { engineInstall = client.engineInstall().takeIf { it.status != "idle" } } }
        launch { optional { hardware = client.hardware() } }
        launch { optional { refreshDownloads() } }
        launch { optional { runningModels = client.listRunningModels() } }
        launch { optional { cloudSessions = client.cloudSessions() } }
    }

    suspend fun refreshCoreData() {
        client.health()
        remoteSettings = client.getSettings()
        settings = remoteSettings.copy(
            deviceRole = profile.role, autoStartHost = currentAutoStart, darkTheme = profile.darkTheme,
        )
        if (cache != null && !hostConnected) {
            catchUp()
            hasScreen = true
        }
        connecting = false
        hostConnected = true
        hostError = null
        scope.launch { optional { backends = client.backends() } }
        scope.launch { optional { refreshModels() } }
        scope.launch { optional { chats = client.listChats() } }
        scope.launch { optional { projects = client.listProjects() } }
        scope.launch { optional { savedPipelines = client.listPipelines() } }
        scope.launch { optional { secretStatuses = client.secretsStatus() } }
        scope.launch {
            optional { cloudflare = client.cloudflareStatus() }
            // Credentials typed on the start screen: deploy now that a host is answering, then forget them.
            if (PendingCloudflare.isSet && profile.local) {
                val (id, tok) = PendingCloudflare.accountId to PendingCloudflare.token
                PendingCloudflare.clear()
                runCatching { client.cloudflareDeploy(id, tok, rememberToken = false) }
                    .onSuccess { statusToast = "Cloudflare relay: $it"; optional { cloudflare = client.cloudflareStatus() } }
                    .onFailure { statusToast = it.message }
            }
        }
        scope.launch { optional { pairedClients = client.listPairedClients() } }
        scope.launch { optional { netDiagnostics = client.networkDiagnostics() } }
        scope.launch { optional { updates = client.updatesStatus() } }
        pollLiveData()
        if (selectedModelId == null) {
            selectedModelId = runningModels.firstOrNull { !it.isRemoteGpu }?.modelId
        }
    }

    fun startLocalModel(id: String) {
        scope.launch {
            statusToast = "Запускаю модель. Большая загружается несколько минут"
            runCatching { client.startModel(id) }
                .onSuccess { rm ->
                    statusToast = "${rm.modelName} готова"
                    runningModels = client.listRunningModels()
                    selectedModelId = rm.modelId
                    backends = client.backends()
                }
                .onFailure { statusToast = it.message }
        }
    }

    fun installEngine(variant: String, modelId: String) {
        scope.launch {
            runCatching { client.installEngine(variant, modelId) }
                .onSuccess {
                    engineInstall = it
                    if (it.status == "ready") refreshModels()
                }
                .onFailure { statusToast = it.message }
        }
    }

    LaunchedEffect(engineInstall?.status, engineInstall?.variant) {
        if (engineInstall?.status == "downloading") {
            while (engineInstall?.status == "downloading") {
                delay(1_000)
                optional { engineInstall = client.engineInstall() }
            }
        }
        val done = engineInstall ?: return@LaunchedEffect
        if (done.status == "ready") optional { refreshModels() }
        else if (done.status == "failed") statusToast = done.error ?: "Движок не установлен"
        startAfterInstall?.let { id ->
            startAfterInstall = null
            if (done.status == "ready" && done.modelId == id) startLocalModel(id)
        }
    }

    var lastVoiceLanguage by remember { mutableStateOf(strings.langCode) }
    LaunchedEffect(strings.langCode, hostConnected, client.baseUrl) {
        if (hostConnected && lastVoiceLanguage != strings.langCode) {
            val en = strings.langCode == "en"
            val pack = runCatching { client.voicePack(if (en) "en" else "ru") }.getOrNull()
            if (pack != null) {
                lastVoiceLanguage = strings.langCode
                if (settings.moduleVoiceEnabled && !pack.installed && !pack.active)
                    statusToast = if (en) "Tap the microphone to download the English language pack."
                        else "Нажмите микрофон, чтобы скачать русский языковой пакет."
            }
        }
    }
    LaunchedEffect(activeSection, hostConnected) {
        if (hostConnected && activeSection in listOf(NavSection.Models, NavSection.Settings, NavSection.Chat)) library.load()
    }

    LaunchedEffect(library.sources, library.loaded) {
        if (library.loaded && selectedModelId?.startsWith("api:") == true && library.sources.chatModel(selectedModelId) == null) {
            selectedModelId = null
        }
    }

    suspend fun connect(start: Boolean) {
        connecting = true
        hostError = null
        try {
            if (start) host?.start()
            refreshCoreData()
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (e: Exception) {
            hostConnected = false
            hostError = hostFailureHint(profile.endpoint, strings.langCode, e)
        } finally {
            connecting = false
        }
    }

    LaunchedEffect(Unit) {
        cache?.let { restoreScreen(it) }
        restoring = false
        connect(startNow || currentAutoStart)
        var recoveries = 0
        while (true) {
            delay(if (hostConnected) 4_000 else 1_500)
            if (connecting) continue
            if (!hostConnected) {
                if (host?.crashed == true && currentAutoStart && recoveries < 3) {
                    recoveries++
                    connect(true)
                } else if (runCatching { client.health() }.isSuccess) {
                    connect(false)
                }
                continue
            }
            // A stale HTTP keep-alive can fail once when Android wakes up.
            // Do not discard the working session on that single failure.
            val reachable = runCatching { client.health() }.isSuccess || run {
                delay(600)
                runCatching { client.health() }.isSuccess
            }
            if (reachable) pollLiveData() else {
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

    fun openConversation(id: String, history: ChatSession? = null, branch: String? = null) {
        if (isStreaming || switchingBranch) return
        val request = ++selectionVersion
        if (history != null) switchingBranch = true
        scope.launch {
            try {
                val rows = if (history == null) client.listMessages(id) else {
                    val pending = runCatching { client.promptQueue(id) }.getOrNull()
                    if (pending?.items?.isNotEmpty() == true) {
                        statusToast = if (strings.langCode == "en") "Opened the branch with queued messages"
                            else "Открыта ветка с очередью сообщений"
                        client.listMessages(id)
                    } else client.openHistoryBranch(history, branch)
                }
                if (!isStreaming && request == selectionVersion && chats.any { it.id == id }) {
                    if (runs.live?.chatId != id) runs.detach()
                    if (history != null) runs.usage.remove(id)
                    selectedChatId = id
                    pipelineDraft = null
                    selectedProjectId = chats.find { it.id == id }?.projectId
                    messages = rows
                    activeRuns.firstOrNull { it.chatId == id }?.let { runs.follow(it.id, id, ::runFinished) }
                    val model = rows.lastOrNull()?.modelId ?: chats.find { it.id == id }?.modelId
                    selectedModelId = when {
                        // A pipeline chat leaves the picked model alone.
                        model?.startsWith(PIPELINE_ROUTE) == true -> selectedModelId
                        model?.startsWith("api:") == true -> model.takeIf { library.sources.chatModel(it) != null }
                        runningModels.any { it.modelId == model } || myModels.any { it.id == model } -> model
                        selectedModelId?.startsWith("api:") == true -> null
                        else -> selectedModelId
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                statusToast = e.message
            } finally {
                if (history != null) {
                    try { chats = client.listChats() }
                    catch (e: CancellationException) { throw e }
                    catch (_: Exception) { /* syncRuns refreshes the list on reconnect. */ }
                    finally { switchingBranch = false }
                }
            }
        }
    }
    val openChat: (String) -> Unit = { openConversation(it) }
    fun openPipeline(id: String) {
        if (isStreaming || switchingBranch) {
            statusToast = if (strings.langCode == "en") "Stop the generation first" else "Сначала остановите генерацию"
            return
        }
        historyVisible = false
        activeSection = NavSection.Chat
        val latest = chats.filter { it.modelId == PIPELINE_ROUTE + id }.maxByOrNull { it.updatedAtMs }
        if (latest != null) openChat(latest.id) else {
            selectionVersion++
            runs.detach()
            selectedProjectId = null
            selectedChatId = null
            messages = emptyList()
            pipelineDraft = id
        }
    }
    val openHistory: (ChatSession, String?) -> Unit = { chat, branch ->
        openConversation(chat.id, chat, branch)
    }

    val target = notificationTarget.value
    LaunchedEffect(target, chats, hostConnected, isStreaming, switchingBranch) {
        if (target != null && hostConnected && !isStreaming && !switchingBranch) {
            val chat = chats.firstOrNull { it.id == target.chat } ?: return@LaunchedEffect
            notificationTarget.value = null
            offlineChat = null
            activeSection = NavSection.Chat
            historyVisible = false
            openConversation(chat.id, chat.takeIf { target.saved && activeRuns.none { r -> r.chatId == chat.id } },
                target.branch)
        }
    }

    VetroTheme(darkTheme = settings.darkTheme) {
        val colors = LocalVetroColors.current
        val backdrop = rememberVetroBackdrop()

        // HostSession is reached only after onboarding. Never gate access to a paired
        // phone's private history on an HTTP request or on having cached rows already.
        if (cache != null && !hostConnected && restoring) {
            VetroAtmosphericCanvas { Box(Modifier.fillMaxSize()) }
            return@VetroTheme
        }
        // The saved copy takes the whole screen only when there is no chat to keep on it, or when asked for.
        if (cache != null && !hostConnected && (!hasScreen || showSaved)) {
            PageBack(hasScreen) { showSaved = false }
            OfflineHistoryPage(cache, strings.langCode == "en", connecting,
                initialChat = offlineChat ?: selectedChatId,
                onSelect = { offlineChat = it },
                reconnect = { if (!connecting) scope.launch { connect(false) } },
                reset = resetConnection)
            return@VetroTheme
        }
        LaunchedEffect(hostConnected, offlineChat, target, chats, isStreaming, switchingBranch) {
            val id = offlineChat ?: return@LaunchedEffect
            if (hostConnected && target == null && !isStreaming && !switchingBranch && chats.any { it.id == id }) {
                offlineChat = null
                activeSection = NavSection.Chat
                historyVisible = false
                openConversation(id)
            }
        }

        // Connecting / unreachable recovery screen
        if (settings.deviceRole == "unset") {
            WithUpdateBanner { VetroAtmosphericCanvas {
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
                                modifier = Modifier.size(38.dp).clip(androidx.compose.foundation.shape.CircleShape).background(colors.accent),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(MindIcons.Spark, null, tint = colors.textOnAccent, modifier = Modifier.size(20.dp))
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
                                    onClick = resetConnection,
                                )
                            }
                        }
                    }
                }
            } }
            return@VetroTheme
        }

        if (hostConnected && profile.local) {
            // A phone that pairs from Vetro Collection turns narration mode on, whichever of the QR codes it scanned.
            LaunchedEffect(client) {
                var known: Set<String>? = null
                while (true) {
                    runCatching { client.listPairedClients() }.getOrNull()?.let { clients ->
                        val phones = clients.filter { !it.revoked && "vca" in it.scopes }.map { it.id }.toSet()
                        if (known?.let { seen -> (phones - seen).isNotEmpty() } == true) {
                            showQrModal = false
                            showVca = true
                        }
                        known = phones
                    }
                    delay(3_000)
                }
            }
        }

        if (hostConnected && showVca) {
            WithUpdateBanner { VcaScreen(client, strings.langCode == "en") { showVca = false } }
            return@VetroTheme
        }

        if (hostConnected && !remoteReady) {
            WithUpdateBanner {
                RemoteSetupGate(client, strings.langCode == "en", onNarration = { showVca = true }) { remoteReady = true }
            }
            return@VetroTheme
        }

        if (showMcpManager) {
            McpManager(client, profile.local, settings.moduleMcpEnabled, strings.langCode == "en",
                enable = {
                    val latest = client.getSettings()
                    val saved = client.saveSettings(latest.copy(moduleMcpEnabled = true))
                    settings = settings.copy(moduleMcpEnabled = saved.moduleMcpEnabled)
                }, close = { showMcpManager = false })
        }

        fun switchProject(id: String?, forceNew: Boolean = false) {
            if (!isStreaming && (forceNew || id != selectedProjectId)) {
                selectionVersion++
                runs.detach()
                selectedProjectId = id
                selectedChatId = null
                pipelineDraft = null
                messages = emptyList()
                historyVisible = false
                activeSection = NavSection.Chat
            }
        }
        if (showProjects) ProjectSheet(client, profile.local, projects, selectedProjectId,
            refresh = { projects = it }, choose = { switchProject(it?.id) }, close = { showProjects = false })
        LaunchedEffect(historyVisible, selectedProjectId) {
            if (historyVisible || selectedProjectId != null) runCatching { client.listProjects() }.onSuccess { projects = it }
            // A pipeline saved on another device appears in the history too.
            if (historyVisible) runCatching { client.listPipelines() }.onSuccess { savedPipelines = it }
        }
        // Main Application Shell (Vetro Fixik Desktop Sidebar Dock / Vetro Collection Mobile Frosted Capsule Dock)
        VetroAtmosphericCanvas {
            // The shell reaches under the system bars: every page draws to the screen edges and pads its own
            // content, so that a page being moved takes the space under the status bar with it.
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val isWideDesktop = isInferenceHostSupported()
                val sectionPager = rememberSectionPagerState(activeSection, historyVisible)
                val sectionPeel = remember { androidx.compose.animation.core.Animatable(0f) }
                // What floats over the pages keeps clear of the system bars by itself.
                val clearOfBars = if (isWideDesktop) Modifier else Modifier.safeDrawingPadding()
                val warning = cloudSessions?.alerts?.firstOrNull { it.warning3mActive }
                // A warning strip takes the status bar's space itself, so the page below must not take it again.
                val strip = !isWideDesktop && ((warning != null && activeSection != NavSection.Cloud) ||
                    (cache == null && !hostConnected && hostError != null) || saveError)

                // The backdrop must include the opaque background, otherwise sharp text
                // shows through the translucent parts of the recorded layer.
                WorkspaceBackground(isWideDesktop, Modifier.vetroBackdropSource(backdrop)) {
                Row(Modifier.fillMaxSize()) {
                    if (isWideDesktop) {
                            Spacer(Modifier.width(78.dp))
                    }

                    Box(modifier = Modifier.weight(1f).fillMaxHeight()) {
                        if (cache != null) SyncPill(
                            when {
                                !hostConnected -> if (linkStale && !connecting) LinkState.Offline else LinkState.Syncing
                                justSynced -> LinkState.Done
                                else -> null
                            },
                            strings.langCode == "en",
                            retry = { if (!connecting) scope.launch { connect(false) } },
                            openSaved = { showSaved = true },
                            modifier = Modifier.align(Alignment.TopCenter).then(clearOfBars).padding(top = 66.dp).zIndex(2f),
                        )
                        Column(modifier = Modifier.fillMaxSize()) {
                            Column(if (strip) Modifier.statusBarsPadding() else Modifier) {
                            // Subtle connection warning strip when offline
                            if (warning != null && activeSection != NavSection.Cloud) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(8.dp).clip(CircleShape).background(colors.warningSurface)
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
                                    MotionTextButton(onClick = { activeSection = NavSection.Cloud }) {
                                        Text(strings.navCompute, color = colors.onWarning, fontSize = 12.sp)
                                    }
                                }
                            }
                            AnimatedVisibility(cache == null && !hostConnected && hostError != null,
                                enter = slideInVertically(MotionTokens.barReveal()) { -it },
                                exit = slideOutVertically(MotionTokens.springExit()) { -it }) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(8.dp).clip(CircleShape).background(colors.dangerSurface)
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
                                    MotionTextButton(onClick = { scope.launch { connect(true) } }) {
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
                            }

                            Box(modifier = Modifier.weight(1f).fillMaxWidth()
                                .then(if (strip) Modifier.consumeWindowInsets(WindowInsets.statusBars) else Modifier)) {
                                val editSession: (String, String?, Boolean?) -> Unit = { id, title, pin ->
                                    scope.launch {
                                        runCatching {
                                            client.editChat(id, title, pin)
                                            chats = client.listChats()
                                        }.onFailure { statusToast = it.message }
                                    }
                                }
                                val createSession: () -> Unit = { switchProject(selectedProjectId, forceNew = true) }
                                val deleteSession: (String) -> Unit = { id ->
                                    scope.launch {
                                        runCatching { client.deleteChat(id) }.onFailure {
                                            statusToast = it.message
                                            return@launch
                                        }
                                        chats = chats.filterNot { it.id == id }
                                        if (selectedChatId == id) {
                                            selectedChatId = null
                                            pipelineDraft = null
                                            messages = emptyList()
                                        }
                                    }
                                }
                                val sectionContent: @Composable (NavSection) -> Unit = { section ->
                                    // Settings has pages of its own that slide, so each of them pads itself.
                                    SectionSurface(isWideDesktop, section == NavSection.Chat, padded = section != NavSection.Settings) {
                                    when (section) {
                                        NavSection.Chat -> ChatScreen(
                                            apiSources = library.sources,
                                            projectId = selectedProjectId, projects = projects,
                                            onProjects = { showProjects = true },
                                            onNewInProject = { switchProject(it, forceNew = true) },
                                            client = client,
                                            voiceEnabled = settings.moduleVoiceEnabled,
                                            enableVoice = {
                                                val next = client.saveSettings(client.getSettings().copy(moduleVoiceEnabled = true))
                                                remoteSettings = next
                                                settings = settings.copy(moduleVoiceEnabled = next.moduleVoiceEnabled)
                                            },
                                            notify = { statusToast = it },
                                            speed = runs.live?.usage?.tps ?: runs.usage[selectedChatId.orEmpty()]?.tps,
                                            effort = efforts[selectedModelId] ?: 0,
                                            onEffort = { level -> selectedModelId?.let { efforts[it] = level } },
                                            effortOf = { efforts[it] ?: 0 },
                                            onModelEffort = { id, level -> efforts[id] = level },
                                            onOpenEngine = { engineSheet = it },
                                            onEditChat = editSession,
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
                                                val request = ++selectionVersion
                                                val chatId = selectedChatId ?: client.createChat(
                                                    output.lineSequence().first().take(36),
                                                    selectedModelId, selectedProjectId,
                                                ).also {
                                                    chats = listOf(it) + chats
                                                    if (request == selectionVersion) selectedChatId = it.id
                                                }.id
                                                val item = client.appendMessage(chatId, "tool", output, selectedModelId)
                                                if (selectedChatId == chatId) messages = messages + item
                                            },
                                            chats = chats,
                                            selectedChatId = selectedChatId,
                                            pipelines = savedPipelines,
                                            activePipeline = pipelineRoute()?.removePrefix(PIPELINE_ROUTE),
                                            onOpenPipeline = ::openPipeline,
                                            messages = messages,
                                            syncing = cache != null && !hostConnected,
                                            arrived = arrived,
                                            searchMark = searchMark,
                                            onSearchShown = { searchMark = null },
                                            streamingReply = "",
                                            promptQueue = promptQueue,
                                            onQueueAction = { id ->
                                                selectedChatId?.let { chat ->
                                                    scope.launch {
                                                        try {
                                                            if (id == null) client.resumePrompts(chat) else client.removePrompt(chat, id)
                                                            syncRuns()
                                                        } catch (e: CancellationException) { throw e }
                                                        catch (e: Exception) { statusToast = e.message }
                                                        finally { queueRevision++ }
                                                    }
                                                }
                                            },
                                            isStreaming = isStreaming,
                                            onStopGeneration = runs.live?.let { run ->
                                                { scope.launch { runCatching { client.stopRun(run.id) }.onFailure { statusToast = it.message } } }
                                            },
                                            run = runs.live?.takeIf { it.chatId == selectedChatId },
                                            runText = runs.text,
                                            runThink = runs.think,
                                            usage = runs.usage[selectedChatId.orEmpty()],
                                            agentMode = profile.agentMode,
                                            onAgentMode = onAgentMode,
                                            onRetry = {
                                                val chat = selectedChatId
                                                val model = pipelineRoute() ?: selectedModelId ?: messages.lastOrNull()?.modelId
                                                if (chat != null && runs.live == null) scope.launch {
                                                    runCatching { client.startRun(chat, "", model ?: "auto", profile.agentMode, true, .7f, .9f, null, null) }
                                                        .onSuccess { started ->
                                                            messages = client.listMessages(chat)
                                                            runs.follow(started.runId, chat, ::runFinished)
                                                        }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onEditMessage = { id, text, temp, topP, max -> revise(id, text, temp, topP, max) },
                                            onRegenerateMessage = { id, model, temp, topP, max -> revise(id, null, temp, topP, max, model) },
                                            switchingBranch = switchingBranch,
                                            onBranch = choose@{ at, direction ->
                                                val chat = selectedChatId ?: return@choose
                                                val last = messages.lastOrNull()?.id ?: return@choose
                                                if (isStreaming || switchingBranch || runs.live != null) return@choose
                                                val request = ++selectionVersion
                                                switchingBranch = true
                                                scope.launch {
                                                    try {
                                                        val rows = client.switchBranch(chat, at, direction, last)
                                                        if (selectedChatId == chat && request == selectionVersion) {
                                                            messages = rows
                                                            runs.usage.remove(chat)
                                                            chats = client.listChats()
                                                        }
                                                    } catch (e: CancellationException) {
                                                        throw e
                                                    } catch (e: Exception) {
                                                        statusToast = e.message
                                                    } finally {
                                                        switchingBranch = false
                                                    }
                                                }
                                            },
                                            onAnswer = { answer ->
                                                runs.live?.id?.let { id ->
                                                    scope.launch { runCatching { client.answerCard(id, answer) }.onFailure { statusToast = it.message } }
                                                }
                                            },
                                            onCheck = { id, index, checked ->
                                                scope.launch {
                                                    runCatching { client.checkItem(id, index, checked) }
                                                        .onSuccess { text -> messages = messages.map { if (it.id == id) it.copy(content = text) else it } }
                                                        .onFailure { statusToast = it.message }
                                                }
                                            },
                                            onRefreshMessages = {
                                                selectedChatId?.let { chat -> scope.launch { runCatching { client.listMessages(chat) }.onSuccess { rows -> if (selectedChatId == chat) messages = rows } } }
                                            },
                                            installedModels = myModels.filter { it.task == "text-generation" || it.task == "image-text-to-text" },
                                            activeRuns = activeRuns,
                                            drafts = drafts,
                                            runningModels = runningModels,
                                            selectedModelId = selectedModelId,
                                            // Picking a model only picks it; the engine sheet is behind the gear and on start.
                                            onSelectModel = { id -> if (!isStreaming) selectedModelId = id },
                                            onCreateChat = createSession,
                                            onSelectChat = openChat,
                                            onHistoryBranch = openHistory,
                                            onDeleteChat = deleteSession,
                                            onSendMessage = { text, temp, topP, maxTok ->
                                                val request = ++selectionVersion
                                                val model = pipelineRoute() ?: selectedModelId
                                                val project = selectedProjectId
                                                val reasoning = listOf(null, "low", "medium", "high")[efforts[model] ?: 0]
                                                val chat = selectedChatId
                                                val after = runs.live?.takeIf { it.chatId == chat }?.id
                                                if (after == null) isStreaming = true
                                                scope.launch {
                                                    try {
                                                        if (after != null && chat != null) {
                                                            promptGate.withLock {
                                                                client.enqueue(chat, project, after, text, model ?: "auto",
                                                                    profile.agentMode, temp, topP, maxTok.takeIf { it > 0 }, reasoning)
                                                            }
                                                            queueRevision++
                                                        } else {
                                                            val started = client.startRun(chat, text, model ?: "auto", profile.agentMode,
                                                                false, temp, topP, maxTok.takeIf { it > 0 }, reasoning, projectId = project)
                                                            if (chats.none { it.id == started.chat.id }) chats = listOf(started.chat) + chats
                                                            if (request == selectionVersion && selectedChatId == chat && selectedProjectId == project) {
                                                                selectedChatId = started.chat.id
                                                                pipelineDraft = null
                                                                started.message?.let { msg -> if (messages.none { it.id == msg.id }) messages = messages + msg }
                                                                runs.follow(started.runId, started.chat.id, ::runFinished)
                                                            }
                                                        }
                                                    } catch (e: CancellationException) {
                                                        throw e
                                                    } catch (e: Exception) {
                                                        statusToast = e.message ?: "Сообщение не отправлено"
                                                        drafts.forChat(chat, project).let { draft ->
                                                            if (draft.text.value.isBlank() && draft.files.isEmpty() && draft.quote.value == null) draft.restore(text)
                                                            else draft.text.value = text + "\n" + draft.text.value
                                                        }
                                                    } finally {
                                                        if (after == null) isStreaming = false
                                                    }
                                                }
                                            },
                                            onInsertRendererDemo = {},
                                            localHost = profile.local,
                                            moduleItems = buildList {
                                                val ru = strings.langCode != "en"
                                                if (settings.moduleRagEnabled) add("rag" to if (ru) "Поиск по файлам (RAG)" else "File search (RAG)")
                                                if (settings.moduleGraftEnabled) add("graft" to if (ru) "Граф кода Graft" else "Graft code graph")
                                                if (settings.moduleWebSearchEnabled) add("web" to if (ru) "Веб-поиск и страницы" else "Web search and fetch")
                                                if (settings.moduleKvCacheEnabled && selectedModelId?.startsWith("api:") == false) add("kv" to if (ru) "KV-снимок контекста" else "KV snapshot")
                                            },
                                            modulesSheet = if (hostConnected) { only, close, insert ->
                                                NativeModulesChatSheet(
                                                    client = client,
                                                    settings = settings,
                                                    activeModelId = selectedModelId?.takeUnless { it.startsWith("api:") },
                                                    activeChatId = selectedChatId,
                                                    only = only,
                                                    onClose = close,
                                                    onInsertToDraft = insert,
                                                    onToast = { statusToast = it },
                                                )
                                            } else null,
                                            compactMode = !isWideDesktop,
                                            onOpenMcp = { showMcpManager = true },
                                            onOpenHistory = { historyVisible = true },
                                            onOpenModels = { activeSection = NavSection.Models },
                                        )

                                        NavSection.Models -> ProviderLibraryScreen(library, keys = {
                                            settingsPage = 5
                                            activeSection = NavSection.Settings
                                        }) { back ->
                                            ModelsHubScreen(
                                                onBackToSources = back,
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
                                                                statusToast = "Скачиваю: $name"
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
                                                            .onSuccess {
                                                                statusToast = "Проверяю файл модели"
                                                                downloads = client.listDownloads()
                                                            }
                                                            .onFailure { statusToast = it.message }
                                                    }
                                                },
                                                onStartModel = { id ->
                                                    if (engines[id]?.decisionNeeded == true) engineSheet = id else startLocalModel(id)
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
                                                    activeSection = NavSection.Cloud
                                                },
                                                onOpenChatWithModel = { id ->
                                                    selectedModelId = id
                                                    activeSection = NavSection.Chat
                                                },
                                                engines = engines,
                                                engineInstall = engineInstall,
                                                onInstallEngine = { variant, id -> startAfterInstall = id; installEngine(variant, id) },
                                                onEngineDetails = { engineSheet = it },
                                                browseHost = if (profile.local) null else client::browseHost,
                                                listDisks = client::downloadDisks,
                                                chooseDisk = client::chooseDownloadDisk,
                                            )
                                        }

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

                                        NavSection.Cloud, NavSection.System -> SystemAndCloudScreen(
                                            cloudOnly = section == NavSection.Cloud,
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
                                                    onKeysChanged = { secretStatuses = client.secretsStatus() },
                                                    onModels = { activeSection = NavSection.Models },
                                                    onRefresh = {
                                                        cloudSessions = client.cloudSessions()
                                                        runningModels = client.listRunningModels()
                                                    },
                                                    onChat = { session ->
                                                        selectedModelId = session.chatModelId
                                                        selectedChatId = null
                                                        pipelineDraft = null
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
                                            currentChatModel = selectedModelId?.let { id ->
                                                val name = library.sources.chatModel(id)?.second?.name
                                                    ?: myModels.find { it.id == id }?.displayName
                                                    ?: runningModels.find { it.modelId == id }?.modelName
                                                id to (name ?: id.substringAfterLast(':'))
                                            },
                                            providerSection = { ProviderSettings(library) },
                                            localMcpSection = if (profile.local) {
                                                { LocalMcpSettings(client, onToast = { statusToast = it }) }
                                            } else null,
                                            agentSection = {
                                                ai.vetro.ui.screens.AgentKeySettings(client, profile.local, onToast = { statusToast = it })
                                            },
                                            trustSection = {
                                                TrustSettingsSection(
                                                    client = client,
                                                    isLocalHost = profile.local,
                                                    onToast = { statusToast = it },
                                                )
                                            },
                                            page = settingsPage,
                                            onPage = { settingsPage = it },
                                            settings = settings,
                                            secretStatuses = secretStatuses,
                                            pairingQr = pairingQr,
                                            pairedClients = pairedClients,
                                            networkDiagnostics = netDiagnostics,
                                            updates = updates,
                                            onUpdateSettings = update@{ next ->
                                                val changedAutoStart = settings.autoStartHost != next.autoStartHost
                                                val changedTheme = settings.darkTheme != next.darkTheme
                                                // The theme is this device's own; everything else belongs to the host.
                                                if (cache != null && !hostConnected && !changedTheme) {
                                                    statusToast = stillSyncing
                                                    return@update
                                                }
                                                settings = next
                                                if (changedTheme) onThemeCached(next.darkTheme)
                                                if (changedTheme && !profile.local) {
                                                    // A phone's theme is local to this device.
                                                } else if (changedAutoStart) {
                                                    onAutoStart(next.autoStartHost)
                                                } else {
                                                    val payload = next.copy(
                                                        deviceRole = remoteSettings.deviceRole,
                                                        autoStartHost = remoteSettings.autoStartHost,
                                                    )
                                                    scope.launch {
                                                        runCatching { client.saveSettings(payload) }
                                                            .onSuccess { remoteSettings = it }
                                                            .onFailure {
                                                                settings = settings.copy(lanRemoteEnabled = remoteSettings.lanRemoteEnabled)
                                                                statusToast = it.message
                                                            }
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
                                                if (!isStreaming && !pipelineRunning) resetConnection()
                                            },
                                            modulesSection = {
                                                NativeModulesSettingsSection(
                                                    client = client,
                                                    settings = settings,
                                                    local = profile.local,
                                                    onUpdateSettings = modules@{ next ->
                                                        if (cache != null && !hostConnected) {
                                                            statusToast = stillSyncing
                                                            return@modules
                                                        }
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
                                            usbConnection = !profile.local && profile.endpoint == LOCAL_HOST,
                                            currentLanguage = profile.language,
                                            onChangeLanguage = onLanguageChange,
                                            onOpenQrModal = { openPairingQr() },
                                            cloudflare = cloudflare,
                                            onOpenCloudflare = if (profile.local) ({ showCloudflare = true }) else null,
                                        )
                                    }
                                    }
                                }
                                if (isWideDesktop) {
                                    AnimatedContent(
                                        targetState = activeSection,
                                        transitionSpec = { collectionTransition(targetState.ordinal > initialState.ordinal) },
                                        label = "sectionSwitch",
                                    ) { section -> sectionContent(section) }
                                } else {
                                    SectionPager(
                                        activeSection, { activeSection = it }, historyVisible, { historyVisible = it },
                                        history = {
                                            ChatHistoryPage(chats, selectedChatId, activeRuns,
                                                openMcp = { showMcpManager = true },
                                                close = { historyVisible = false },
                                                select = { historyVisible = false; openChat(it) },
                                                selectedBranch = messages.lastOrNull { it.branchIndex > 1 }?.id,
                                                selectBranch = { chat, branch -> historyVisible = false; openHistory(chat, branch) },
                                                create = { historyVisible = false; createSession() },
                                                settings = { historyVisible = false; settingsPage = 0; activeSection = NavSection.Settings },
                                                pin = { editSession(it.id, null, !it.pinned) },
                                                projects = projects, activeProject = selectedProjectId,
                                                newInProject = { switchProject(it, forceNew = true) },
                                                pipelines = savedPipelines, openPipeline = ::openPipeline,
                                                activePipeline = pipelineRoute()?.removePrefix(PIPELINE_ROUTE),
                                                openCloud = { activeSection = NavSection.Cloud },
                                                openPipelines = { activeSection = NavSection.Pipelines },
                                                delete = deleteSession, visible = historyVisible)
                                        },
                                        pager = sectionPager,
                                        peel = sectionPeel,
                                        content = sectionContent,
                                    )
                                }
                            }
                        }
                    }
                }

                }

                val newChat = {
                    if (!isStreaming) {
                        runs.detach()
                        selectedChatId = null
                        pipelineDraft = null
                        messages = emptyList()
                        activeSection = NavSection.Chat
                    } else statusToast = "Сначала остановите генерацию"
                }
                if (isWideDesktop) {
                    // Room above and below the rail for the update button: a short window scrolls the rail instead.
                    DesktopBubbles(
                        modifier = Modifier.align(Alignment.CenterStart).padding(horizontal = 14.dp, vertical = 72.dp)
                            .zIndex(VetroStack.Dock),
                        active = activeSection, select = { activeSection = it }, newChat = newChat,
                        search = { showSearch = true },
                        pair = if (profile.local) ({ openPairingQr() }) else null,
                    )
                    val update by AppUpdateManager.state.collectAsState()
                    AppUpdateRailButton(
                        update,
                        Modifier.align(Alignment.BottomStart).padding(14.dp).zIndex(VetroStack.Dock),
                    )
                } else {
                    MobileNavigation(
                        activeSection, { historyVisible = false; activeSection = it }, { showSearch = true }, backdrop,
                        Modifier.fillMaxSize().zIndex(VetroStack.Dock).underHistory {
                            if (activeSection in PhoneOverlays) 0f else historyCover(sectionPager) * (1f - sectionPeel.value)
                        },
                        position = {
                            val page = sectionPager.currentPage + sectionPager.currentPageOffsetFraction - 1f
                            page.coerceIn(0f, PhoneSections.lastIndex.toFloat()) * (1f - sectionPeel.value)
                        },
                    )
                }

                engineSheet?.let { id ->
                    EngineSheet(client, id, engineInstall, running = runningModels.any { it.modelId == id },
                        onInstall = { installEngine(it, id) }, onStart = { startLocalModel(id) }, onClose = { engineSheet = null })
                }

                if (showCloudflare) CloudflareRelaySheet(
                    en = profile.language == "en",
                    status = cloudflare,
                    deploy = { id, tok, keep -> client.cloudflareDeploy(id, tok, keep).also { cloudflare = runCatching { client.cloudflareStatus() }.getOrNull() } },
                    remove = { client.cloudflareRemove(); cloudflare = runCatching { client.cloudflareStatus() }.getOrNull() },
                    onDone = { statusToast = it },
                    onDismiss = { showCloudflare = false },
                )

                // 3) Floating Frosted Toast Plate (top-center)
                AppUpdateFloatingBanner(
                    backdrop = backdrop,
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .then(clearOfBars)
                        .padding(top = if (isWideDesktop) 16.dp else 64.dp, start = 20.dp, end = 20.dp)
                        .zIndex(VetroStack.Toast + 1f),
                )

                AnimatedVisibility(
                    visible = statusToast != null,
                    enter = slideInVertically(MotionTokens.notificationArrive()) { -it } + fadeIn(MotionTokens.easeEnter()),
                    exit = slideOutVertically(MotionTokens.springExit()) { -it } + fadeOut(MotionTokens.easeExit()),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .then(clearOfBars)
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
                            icon = MindIcons.Close,
                            contentDescription = strings.close,
                            size = 26.dp,
                            iconSize = 15.dp,
                            onClick = { statusToast = null },
                        )
                    }
                }

                if (showSearch) GlobalSearchSheet(
                    chats = chats,
                    projects = projects,
                    search = { client.search(it) },
                    onClose = { showSearch = false },
                    onOpen = { target ->
                        when (target) {
                            is SearchTarget.Chat -> {
                                searchMark = target.messageId?.let { SearchMark(target.id, it, target.needle) }
                                openChat(target.id); activeSection = NavSection.Chat
                            }
                            is SearchTarget.Setting -> { settingsPage = target.page; activeSection = NavSection.Settings }
                            is SearchTarget.Section -> activeSection = target.section
                        }
                    },
                )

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
                                        .onSuccess { remoteSettings = it; openPairingQr() }
                                        .onFailure {
                                            settings = settings.copy(lanRemoteEnabled = false)
                                            statusToast = it.message
                                        }
                                }
                            }
                        } else null,
                        onNarration = if (profile.local) {
                            {
                                showQrModal = false
                                showVca = true
                            }
                        } else null,
                        onDismiss = { showQrModal = false },
                    )
                }
            }
        }
    }
}

@Composable
internal fun SectionSurface(desktop: Boolean, chat: Boolean, padded: Boolean = true, content: @Composable () -> Unit) {
    if (!desktop) {
        VetroAtmosphericCanvas(Modifier.fillMaxSize()) {
            if (padded) Box(Modifier.fillMaxSize().safeDrawingPadding()) { content() } else content()
        }
        return
    }
    val base = if (LocalVetroColors.current.isDark) Color(0xFF13161B) else Color.White
    // The chat draws its own message surface below the header, so the header stays on the workspace background.
    Box(Modifier.fillMaxSize().padding(top = 10.dp, end = 14.dp, bottom = 14.dp)
        .clip(RoundedCornerShape(28.dp)).background(if (chat) Color.Transparent else base)) { content() }
}

@Composable
internal fun WorkspaceBackground(desktop: Boolean, modifier: Modifier = Modifier, content: @Composable BoxScope.() -> Unit) {
    if (!desktop) return VetroAtmosphericCanvas(modifier, content)
    val tones = ai.vetro.ui.theme.workspaceTones(LocalVetroColors.current.isDark)
    Box(modifier.fillMaxSize().background(androidx.compose.ui.graphics.Brush.verticalGradient(tones)), content = content)
}
