package ai.vetro.ui.design

import ai.vetro.*
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.*
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.io.File

/** The width of the phone and the size of its system font; VETRO_GALLERY_PHONE and VETRO_GALLERY_FONT try others. */
internal val PhoneWidth = System.getenv("VETRO_GALLERY_PHONE")?.toIntOrNull() ?: 390
private val fontScale = System.getenv("VETRO_GALLERY_FONT")?.toFloatOrNull() ?: 1f

/** One screen of the gallery: a phone is 390x844, a computer window 1280x820 unless given. */
internal class GalleryCase(
    val id: String,
    val width: Int,
    val height: Int,
    val frames: Int = 60,
    /** Real milliseconds per frame, for screens that wait for an answer from a host. */
    val pace: Long = 0,
    /** The only design that has this screen; null when both do. */
    val design: VetroDesign? = null,
    /** What a finger taps, by the name of the control, and in which frame. */
    val taps: Map<Int, String> = emptyMap(),
    val content: @Composable () -> Unit,
)

/** Every key screen with fixed data: the same list is drawn in the classic and in the new design. */
internal object DesignGallery {
    /** Nothing answers there: the gallery never talks to the real host of this computer. */
    private const val NOWHERE = "http://127.0.0.1:1"

    private val reply = """
## Местный запуск или облако
Для повседневных задач хватит **RTX 3060 Ti**: сеть не нужна, ответ начинается сразу.

| Движок | Скорость | Память |
|---|---:|---|
| PolyStrata | 14,2 ток/с | 7,4 ГБ |
| llama.cpp | 6,1 ток/с | 7,9 ГБ |

- Модель до 8B помещается целиком
- Для 32B нужна часть слоёв в `RAM`

```kotlin
fun fits(vram: Int, model: Int) = model <= vram - 1
```
""".trim()
    private val messages = listOf(
        ChatMessageRecord("m1", "c1", "user", "Сравни запуск Qwen3 у меня на компьютере и в облаке.", null, 1L),
        ChatMessageRecord("m2", "c1", "assistant", reply, "qwen3", 2L),
        ChatMessageRecord("m3", "c1", "user", "А если контекст 32 тысячи?", null, 3L),
        ChatMessageRecord("m4", "c1", "assistant", "Тогда под кэш уйдёт ещё около 1,8 ГБ. Возьмите `Q4_K_M` и включите сжатие кэша.", "qwen3", 4L),
    )
    private val projects = listOf(
        ChatProject("mind", "Vetro Mind", "D:/Projects/Vetro Mind", "main"),
        ChatProject("collection", "Vetro Collection", "D:/Projects/Vetro Collection"),
    )
    private val chats = listOf(
        ChatSession(id = "c1", title = "Местный запуск или облако", projectId = "mind",
            branches = listOf(HistoryBranch("u1", null, "Вариант с 32B"), HistoryBranch("u2", "u1", "Сжатый кэш"))),
        ChatSession(id = "c2", title = "Настройки моделей", projectId = "mind", pinned = true),
        ChatSession(id = "c3", title = "Библиотека книг", projectId = "collection"),
        ChatSession(id = "c4", title = "План поездки на Алтай"),
        ChatSession(id = "c5", title = "Разбор отчёта за квартал"),
    )
    private val running = listOf(
        RunningModelInfo("qwen3", "Qwen3 8B Instruct", "llama_cpp", 8081, "http://127.0.0.1:8081", "running", 33, 32768),
    )
    private val hardware = HardwareSnapshot(
        os = "Windows 11", arch = "x86_64", cpu = CpuInfo("AMD Ryzen 7 5700X", 8, 16, 21f),
        ramTotalMb = 32_768, ramUsedMb = 14_200, ramAvailableMb = 18_568,
        gpus = listOf(GpuInfo(0, "NVIDIA GeForce RTX 3060 Ti", "nvidia", 8192, 5900, 2292, 56f, 38f, "566.36", listOf("cuda", "vulkan"))),
        storage = DiskInfo("D:", 1_000_000_000_000, 412_000_000_000), availableAccelerators = listOf("cuda", "vulkan"), sampledAtMs = 1L,
    )
    private val backends = listOf(
        BackendStatus("llama_cpp", "llama.cpp", true, "b6512", "C:/engines/llama-server.exe", listOf("gguf", "cuda")),
        BackendStatus("whisper", "whisper.cpp", true, "1.8.0", "C:/engines/whisper.exe", listOf("asr")),
        BackendStatus("polystrata", "PolyStrata", false),
    )
    private fun advice(level: String, label: String) = HardwareAdvice(
        level, label, "Помещается в видеопамять целиком", "llama.cpp", "cuda", "Q4_K_M", 33, 32768, 8,
        4_900, 1_100, 400, 6_400, 7_200, 24_000, "38–46 ток/с", "high", true, false,
    )
    private val records = listOf(
        ModelRecord("qwen3", "Qwen3 8B Instruct", "Qwen/Qwen3-8B-GGUF", null, "text-generation", "gguf", "qwen3", "Q4_K_M", 8.2f, 32768,
            5_030_000_000, "a1", "D:/models/qwen3.gguf", true, "huggingface", "apache-2.0", null, "llama.cpp"),
        ModelRecord("gemma", "Gemma 3 12B", "google/gemma-3-12b-gguf", null, "text-generation", "gguf", "gemma3", "Q4_K_M", 12f, 8192,
            7_300_000_000, "b2", "D:/models/gemma.gguf", true, "huggingface", "gemma", null, "llama.cpp"),
    )
    private val found = listOf(
        HfModelSummary("Qwen/Qwen3-8B-GGUF", "Qwen", "Qwen3-8B-GGUF", "text-generation", 1_240_000, 3_120, false, listOf("gguf"), 8.2f, null,
            listOf("Q4_K_M", "Q5_K_M", "Q8_0"), advice("full_gpu", "Целиком в GPU")),
        HfModelSummary("bartowski/Llama-3.3-70B-GGUF", "bartowski", "Llama-3.3-70B-GGUF", "text-generation", 410_000, 880, true, listOf("gguf"), 70f, null,
            listOf("Q4_K_M"), advice("cloud", "Лучше в облаке")),
    )
    private val downloads = listOf(
        DownloadRecord("d1", "Gemma 3 12B", "google/gemma-3-12b-gguf", "gemma-3-12b-Q4_K_M.gguf", "https://example.invalid", 7_300_000_000, 2_900_000_000, 41_000_000, "downloading"),
    )
    private val qr = PairingQrPayload(1, "vetro-host-PC", "DESKTOP-VETRO", "http://192.168.1.42:11435", "9f4c2e8a1b7d3e6f0a5c8d2e", "demo_token",
        4_102_444_800_000L, "vetromind://pair?v=1&host=vetro-host-PC&fp=9f4c2e8a1b7d3e6f0a5c8d2e&lan=http://192.168.1.42:11435&token=demo_token")
    private val settings = AppSettings(doNotDisturb = true, lanRemoteEnabled = true, autoStartHost = true)

    /** The app's own shell: the workspace behind, the section, and the rail or the dock on top. */
    @Composable
    fun Shell(phone: Boolean, section: NavSection, talking: Boolean = false, content: @Composable () -> Unit) {
        val backdrop = rememberVetroBackdrop()
        // Where the app's camera would stand in this section.
        val scenery = LocalSceneryControl.current
        SideEffect { scenery.sight = { place(section, if (talking) 1f else 0f) } }
        // In the app the glass looks through to the page and the landscape below it.
        WorkspaceBackground(!phone, if (isNext) Modifier.vetroBackdropSource(backdrop) else Modifier) {
            Box(Modifier.fillMaxSize().then(if (isNext) Modifier else Modifier.vetroBackdropSource(backdrop)).padding(start = if (phone) 0.dp else if (isNext) 96.dp else 78.dp)) {
                SectionSurface(!phone, section == NavSection.Chat, flush = section.flush) { content() }
            }
            if (!isNext) Navigation(phone, section, backdrop)
        }
        if (isNext) Box(Modifier.fillMaxSize()) { Navigation(phone, section, backdrop) }
    }

    @Composable
    private fun BoxScope.Navigation(phone: Boolean, section: NavSection, backdrop: ai.vetro.ui.glass.VetroBackdropState) {
            if (phone) MobileNavigation(section, {}, {}, backdrop, Modifier.fillMaxSize())
            else DesktopBubbles(Modifier.align(Alignment.CenterStart).padding(if (isNext) 16.dp else 14.dp), section, {}, {}, {}, {}, backdrop = backdrop)
    }

    @Composable
    private fun client(): VetroHostClient {
        val client = remember { VetroHostClient(NOWHERE) }
        DisposableEffect(client) { onDispose { client.close() } }
        return client
    }

    @Composable
    fun Chat(phone: Boolean, list: List<ChatMessageRecord> = messages, run: AgentRun? = null, think: String = "", queue: PromptQueue = PromptQueue()) {
        ChatScreen(
            client = client(), voiceEnabled = true, enableVoice = {}, notify = {}, speed = 38.4, effort = 0, onEffort = {},
            onEditChat = { _, _, _ -> }, toolsEnabled = true, onPlanTool = null, onSaveTool = {}, chats = chats, selectedChatId = "c1",
            messages = list, streamingReply = "", isStreaming = false, onStopGeneration = null, runningModels = running,
            selectedModelId = "qwen3", onSelectModel = {}, onCreateChat = {}, onSelectChat = {}, onDeleteChat = {},
            onSendMessage = { _, _, _, _ -> }, onInsertRendererDemo = {}, compactMode = phone, localHost = !phone,
            onOpenModels = {}, run = run, runThink = think, agentMode = true, promptQueue = queue, onOpenHistory = {},
        )
    }

    @Composable
    fun Settings(page: Int, onNewDesign: (Boolean) -> Unit = {}) {
        // These pages ask the host themselves.
        val client = if (page >= 5) MoreGallery.client() else client()
        val scope = rememberCoroutineScope()
        val library = remember(client) { ProviderLibrary(client, scope) }
        if (page == 5) LaunchedEffect(library) { library.load() }
        SettingsScreen(
            page = page, onPage = {}, settings = settings,
            secretStatuses = listOf(SecretStatus("hf_access_token", true, "keychain")), pairingQr = qr,
            pairedClients = listOf(PairedClientRecord("p1", "Vetro Mind", "Pixel 9", listOf("chat", "models"))),
            networkDiagnostics = NetworkDiagnosticsReport("lan", true, listOf(NetworkDiagnosticItem("lan", "Локальная сеть", "ok", "192.168.1.42:11435"))),
            updates = listOf(ComponentUpdateStatus("llama", "engine", "llama.cpp", "b6512", "auto", kotlinx.serialization.json.JsonNull)),
            onUpdateSettings = {}, onSaveSecret = { _, _ -> }, onDeleteSecret = {}, onGenerateQr = {}, onRevokeClient = {}, onResetRole = {},
            currentChatModel = "qwen3" to "Qwen3 8B Instruct", agentSection = { if (page == 7) AgentKeySettings(client, true) {} },
            providerSection = { ProviderSettings(library) }, localMcpSection = { LocalMcpSettings(client) {} },
            modulesSection = { NativeModulesSettingsSection(client, settings, true, {}, {}) },
            currentLanguage = "ru", onChangeLanguage = {}, onOpenQrModal = {},
            newDesign = isNext, onNewDesign = onNewDesign, hostConnected = true,
        )
    }

    @Composable
    private fun Models() = ModelsHubScreen(found, false, records, running, downloads, StorageSummary(12_330_000_000, 14_000_000_000, 1_670_000_000, 2, 2), null, false,
        { _, _ -> }, {}, {}, { _, _, _, _ -> }, {}, {}, {}, {}, {}, { _, _ -> }, {})

    private val PW = PhoneWidth
    private const val PH = 844
    private const val WW = 1280
    private const val WH = 820

    private fun both(id: String, content: @Composable (phone: Boolean) -> Unit) = listOf(
        GalleryCase("$id-phone", PW, PH) { content(true) },
        GalleryCase("$id-wide", WW, WH) { content(false) },
    )

    /** A screen after a tap: on its way, a fifth of a second later and in real time, and when everything has come to rest. */
    private fun MutableList<GalleryCase>.tap(id: String, label: String, width: Int = PW, height: Int = PH, content: @Composable () -> Unit) {
        add(GalleryCase("$id-way", width, height, 27, pace = 33, taps = mapOf(20 to label), content = content))
        add(GalleryCase(id, width, height, 80, taps = mapOf(20 to label), content = content))
    }

    private val steps = listOf(AgentStep(1, "read", "notes.csv", "", "ok", 400), AgentStep(2, "search", "итого", "", "ok", 200), AgentStep(3, "write", "report.md", "", "run"))

    val cases: List<GalleryCase> = buildList {
        addAll(MoreGallery.cases)
        addAll(both("chat-empty") { phone -> Shell(phone, NavSection.Chat) { Chat(phone, emptyList()) } })
        addAll(both("chat") { phone -> Shell(phone, NavSection.Chat, true) { Chat(phone, messages) } })
        add(GalleryCase("chat-run-phone", PW, PH) {
            Shell(true, NavSection.Chat, true) {
                Chat(true, messages.take(1), AgentRun(id = "r", chatId = "c1", agent = true, status = "thinking", steps = steps,
                    usage = AgentUsage(32768, 9100, 220, 14.2)), "Сначала проверю, какие файлы есть.")
            }
        })
        add(GalleryCase("chat-queue-phone", PW, PH) {
            Shell(true, NavSection.Chat, true) {
                Chat(true, messages.take(2), queue = PromptQueue(true, listOf(QueuedPrompt("one", "Проверь обновление на старой базе", "qwen3"))))
            }
        })
        add(GalleryCase("history-phone", PW, PH) {
            val scenery = LocalSceneryControl.current
            SideEffect { scenery.sight = { place(null) } }
            ChatHistoryPage(chats, "c1", emptyList(), {}, {}, {}, {}, {}, {}, projects = projects, activeProject = "mind",
                openMcp = {}, openCloud = {}, openPipelines = {})
        })
        addAll(both("settings-root") { phone -> Shell(phone, NavSection.Settings) { Settings(0) } })
        for (page in 1..4) add(GalleryCase("settings-$page-phone", PW, 1400) { Shell(true, NavSection.Settings) { Settings(page) } })
        for (page in 5..7) add(GalleryCase("settings-$page-phone", PW, 1400, pace = 12) { Shell(true, NavSection.Settings) { Settings(page) } })
        add(GalleryCase("chat-narrow-wide", 760, WH) { Shell(false, NavSection.Chat, true) { Chat(false, messages) } })
        tap("chat-drawer-wide", RuStrings.chatsHistory, 760, WH) { Shell(false, NavSection.Chat, true) { Chat(false, messages) } }
        for ((name, label) in listOf("menu" to "Меню чата", "plus" to RuStrings.attachFiles, "model" to "Qwen3 8B Instruct", "project" to "Без проекта", "language" to "Kotlin"))
            tap("tap-$name-phone", label) { Shell(true, NavSection.Chat, true) { Chat(true, messages) } }
        for ((name, label) in listOf("menu" to "Меню чата", "plus" to RuStrings.attachFiles, "model" to "Qwen3 8B Instruct"))
            tap("tap-$name-wide", label, WW, WH) { Shell(false, NavSection.Chat, true) { Chat(false, messages) } }
        tap("tap-switch-phone", "Не беспокоить") { Shell(true, NavSection.Settings) { Settings(2) } }
        tap("tap-mine-phone", "Мои модели · 2") { Shell(true, NavSection.Models) { Models() } }
        tap("tap-file-phone", "Действия с файлом report.md") { MoreGallery.Files() }
        add(GalleryCase("settings-3-wide", WW, WH) { Shell(false, NavSection.Settings) { Settings(3) } })
        addAll(both("system") { phone ->
            Shell(phone, NavSection.System) {
                SystemAndCloudScreen(false, hardware, backends, running,
                    InferenceQueue(listOf(InferenceJob("j1", "qwen3", "chat", "running", 4096)), true, false), {}, {}, {})
            }
        })
        addAll(both("models") { phone ->
            Shell(phone, NavSection.Models) {
                Models()
            }
        })
        addAll(both("pipelines") { phone ->
            Shell(phone, NavSection.Pipelines) { PipelinesScreen(records, emptyList(), null, null, false, {}, {}, { _, _ -> }) }
        })
        for ((name, step) in listOf("language" to OnboardingStep.Language, "theme" to OnboardingStep.Theme, "connect" to OnboardingStep.Connect))
            addAll(both("onboarding-$name") { _ ->
                // The classic steps have always been drawn in the dark here; the new ones follow the theme of the picture.
                VetroOnboardingFlow(step, "ru", !isNext || LocalVetroColors.current.isDark, onLanguagePicked = {}, onThemePicked = {}, onSelectInferenceHost = {}, onConnectRemoteClient = { _, _, _ -> }, onEnterAlone = {})
            })
        addAll(both("sheet") { phone ->
            Shell(phone, NavSection.System) {
                VetroAlertDialog({}, { VetroPrimaryButton("Удалить", {}) }, { VetroSecondaryButton("Отмена", {}) },
                    { Text("Удалить модель?") }, { Text("Файл на 5 ГБ исчезнет с диска. Чаты останутся.") })
            }
        })
        add(GalleryCase("chat-card-phone", PW, PH) {
            Shell(true, NavSection.Chat, true) {
                Chat(true, messages.take(1), AgentRun(id = "r", chatId = "c1", agent = true, status = "waiting", steps = steps, pending = MoreGallery.command))
            }
        })
        add(GalleryCase("connect-phone", PW, PH, design = VetroDesign.Next) {
            NextOnboardingStage(OnboardingStep.Connect, LocalVetroColors.current.isDark, false, {}) {
                NextConnectStep(false, false, false, {}, null, true, {}, {}, "192.168.1.42:11435", {}, false, "Компьютер не отвечает. Проверьте, что Vetro Mind на нём открыт.", {}, {}, {}, {}, {})
            }
        })
        add(GalleryCase("hub-phone", PW, 1100, design = VetroDesign.Next) {
            Shell(true, NavSection.Models) {
                Column(Modifier.padding(16.dp), Arrangement.spacedBy(16.dp)) { found.forEach { NextFoundModel(it, {}, {}) }; NextDownloads(downloads) {} }
            }
        })
        add(GalleryCase("tools-phone", PW, PH) { VetroAtmosphericCanvas { CollectionSheet("Инструменты", {}) { ToolChoices {} } } })
        add(GalleryCase("menu-phone", PW, PH) {
            VetroAtmosphericCanvas {
                Box(Modifier.padding(start = 24.dp, top = 120.dp)) {
                    VetroIconAction(Icons.Outlined.Share, "Меню", {}, size = 46.dp)
                    VetroMenu(true, {}) {
                        VetroMenuItem(FileMenuItem("Поделиться", Icons.Outlined.Share) {}) {}
                        VetroMenuItem(FileMenuItem("Копировать", MindIcons.Copy) {}) {}
                    }
                }
            }
        })
        add(GalleryCase("qr-wide", 960, 720) {
            VetroAtmosphericCanvas { PairingQrDialog(qr, false, true, rememberVetroBackdrop(), onRegenerate = {}, onDismiss = {}) }
        })
        add(GalleryCase("search-phone", PW, PH) {
            VetroAtmosphericCanvas { GlobalSearchSheet(chats, { emptyList() }, {}, {}) }
        })
        add(GalleryCase("cloud-phone", PW, 1400) {
            Shell(true, NavSection.Cloud) {
                SystemAndCloudScreen(true, hardware, backends, running, null, {}, {
                    CloudPanel(client(), "Qwen/Qwen3-8B-GGUF" to "qwen3.gguf", CloudSessionsResponse(), true, true, false, {}, {}, {}, true)
                }, {})
            }
        })
        add(GalleryCase("controls-phone", PW, 1100) { VetroAtmosphericCanvas { Controls() } })
    }

    /** The shared controls side by side, in every state. */
    @Composable
    private fun Controls() {
        val colors = LocalVetroColors.current
        Column(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            ScreenTitle("Элементы", "Общие части экранов")
            VetroSurfaceCard {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    VetroSectionLabel("Кнопки")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        VetroPrimaryButton("Запустить", {})
                        VetroPrimaryButton("Недоступно", {}, enabled = false)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        VetroSecondaryButton("Подробнее", {})
                        VetroIconAction(MindIcons.Copy, "Копировать", {})
                        VetroStatusPill("Готово", colors.onSuccess, colors.successSurface, leadingDot = true)
                    }
                    VetroSegmentedControl(listOf(1 to "Чат", 2 to "Агент", 3 to "Код"), 2, {})
                    Segments(listOf("Вручную", "С моделью"), 0, true) {}
                    VetroSwitchRow("Не беспокоить", "Без уведомлений во время работы", true, {})
                    VetroSwitchRow("Запуск вместе с системой", "Хост стартует сам", false, {})
                    ReaderSlider(70f, {}, 30f..95f, label = "VRAM")
                    SpringyOutlinedField("Qwen3 8B", {}, label = { Text("Название") }, modifier = Modifier.fillMaxWidth())
                    SpringyOutlinedField("", {}, placeholder = { Text("Токен доступа") }, modifier = Modifier.fillMaxWidth())
                }
            }
        }
    }

    /** Draws one case until its springs have settled and returns the last frame as PNG; [read] is told its texts. */
    fun render(
        case: GalleryCase, scale: Float = 1f, read: (List<Reading>) -> Unit = {}, theme: @Composable (@Composable () -> Unit) -> Unit,
    ): ByteArray = Film(case.width, case.height, scale, fontScale, case.pace) {
        CompositionLocalProvider(LocalStrings provides RuStrings) { theme(case.content) }
    }.use { film ->
        var shown = 0
        for ((frame, label) in case.taps) { film.roll(frame - shown); film.tap(label); shown = frame + 2 }
        film.roll(case.frames - shown)
        film.picture(read)
    }

    fun save(dir: File, name: String, png: ByteArray) = File(dir, "$name.png").apply { parentFile.mkdirs(); writeBytes(png) }
}
