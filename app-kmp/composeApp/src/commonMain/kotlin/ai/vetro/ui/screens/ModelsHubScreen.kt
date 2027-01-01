@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package ai.vetro.ui.screens

import ai.vetro.ui.design.card
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.CircularProgressIndicator
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.motion.MotionIconButton
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.*

import ai.vetro.ui.components.*
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import ai.vetro.isInferenceHostSupported
import ai.vetro.model.*
import ai.vetro.pickLocalModelFile
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * Главный экран Inference Host (док. 02, раздел 2):
 * Две основные вкладки: «Обзор» (каталог Hugging Face с Hardware Advisor) и «Мои модели»
 * (скачанные/импортированные модели, единое дедуплицированное хранилище и очередь загрузок).
 */
@Composable
fun ModelsHubScreen(
    hfResults: List<HfModelSummary>,
    hfLoading: Boolean,
    myModels: List<ModelRecord>,
    runningModels: List<RunningModelInfo>,
    downloads: List<DownloadRecord>,
    storage: StorageSummary?,
    selectedHfDetail: HfModelDetail?,
    detailLoading: Boolean,
    onSearchHf: (query: String, task: String) -> Unit,
    onOpenHfDetail: (repoId: String) -> Unit,
    onDismissHfDetail: () -> Unit,
    onStartDownload: (modelName: String, repoId: String, file: HfModelFile, task: String) -> Unit,
    onCancelDownload: (id: String) -> Unit,
    onImportLocalModel: (path: String) -> Unit,
    onStartModel: (id: String) -> Unit,
    onStopModel: (id: String) -> Unit,
    onDeleteModel: (id: String) -> Unit,
    onOpenCloudForModel: (repo: String, filename: String) -> Unit,
    onOpenChatWithModel: (modelId: String) -> Unit,
    engines: Map<String, ai.vetro.model.EngineChoice> = emptyMap(),
    engineInstall: ai.vetro.model.EngineInstallStatus? = null,
    onInstallEngine: (variant: String, modelId: String) -> Unit = { _, _ -> },
    onEngineDetails: (modelId: String) -> Unit = {},
    /** Set on a phone: the model is picked among the files of the host. */
    onBackToSources: (() -> Unit)? = null,
    browseHost: (suspend (String) -> ai.vetro.model.HostFolder)? = null,
    listDisks: (suspend () -> List<HostDisk>)? = null,
    chooseDisk: (suspend (String) -> List<HostDisk>)? = null,
) {
    val colors = LocalVetroColors.current
    // The host's disks, and whether the choice between them is open. A host that does not list them offers no choice.
    var disks by remember { mutableStateOf<List<HostDisk>>(emptyList()) }
    var pickingDisk by remember { mutableStateOf(false) }
    var diskError by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(selectedHfDetail?.repoId) {
        if (selectedHfDetail != null) disks = runCatching { listDisks?.invoke() }.getOrNull().orEmpty()
    }
    if (pickingDisk && selectedHfDetail != null) CollectionSheet("Диск для моделей", { pickingDisk = false }) {
        val dismiss = LocalSheetDismiss.current
        disks.forEach { disk ->
            val shape = RoundedCornerShape(18.dp)
            Row(Modifier.fillMaxWidth().cardFill(shape, if (disk.chosen) colors.accentSoft else colors.card)
                .vetroClickable(shape, hoverColor = colors.fillHover) {
                    scope.launch {
                        runCatching { chooseDisk?.invoke(disk.mount) }
                            .onSuccess { chosen -> chosen?.let { disks = it }; diskError = null; dismiss() }
                            .onFailure { diskError = it.message }
                    }
                }.heightIn(min = 52.dp).padding(horizontal = 14.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
                Icon(Icons.Outlined.FolderOpen, null, Modifier.size(20.dp), tint = if (disk.chosen) colors.accentText else colors.textPrimary)
                Column(Modifier.weight(1f)) {
                    Text(disk.mount, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                    Text("свободно ${formatBytes(disk.free)} из ${formatBytes(disk.total)}", color = colors.textSecondary, fontSize = 12.sp)
                }
                if (disk.chosen) Icon(MindIcons.Check, null, Modifier.size(17.dp), tint = colors.accentText)
            }
        }
        Text("Выбор действует для следующих загрузок. Уже скачанные модели остаются на месте.",
            color = colors.textSecondary, fontSize = 13.sp)
        diskError?.let { Text(it, color = colors.onDanger, fontSize = 13.sp) }
    }
    val next = isNext
    var picking by remember { mutableStateOf(false) }
    if (picking && browseHost != null) HostPickerSheet(browseHost, { onImportLocalModel(it.path) }) { picking = false }
    var activeTab by remember { mutableStateOf(0) } // 0 = Обзор, 1 = Мои модели
    LaunchedEffect(Unit) {
        if (hfResults.isEmpty() && !hfLoading) onSearchHf("GGUF", "all")
    }
    // Empty: the host searches for GGUF then, and the field says so as a hint.
    var searchQuery by remember { mutableStateOf("") }
    var selectedTask by remember { mutableStateOf("all") }

    val focus = androidx.compose.ui.platform.LocalFocusManager.current
    // The keyboard would cover the results.
    fun search(task: String) { focus.clearFocus(); onSearchHf(searchQuery, task) }
    val tasks = listOf(
        "all" to "Все задачи",
        "text-generation" to "LLM / Текст",
        "text-to-image" to "Изображения",
        "text-to-video" to "Видео",
        "automatic-speech-recognition" to "Аудио / ASR",
    )

    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 16.dp).padding(top = 16.dp),
        verticalArrangement = spacedBy(16.dp),
    ) {
        if (onBackToSources == null) ScreenTitle(if (ai.vetro.ui.i18n.vetroStrings().langCode == "en") "Library" else "Библиотека")
        else CatalogTitle("Hugging Face", onBackToSources)
        Box(Modifier.widthIn(max=420.dp)) {
            Segments(listOf("Обзор","Мои модели · ${myModels.size}"),activeTab){ activeTab=it }
        }

        // Активные загрузки всегда видны сверху, если они идут
        val activeDownloads = downloads.filter { it.status == "downloading" || it.status == "queued" || it.status == "verifying" }
        if (activeDownloads.isNotEmpty()) {
            if (next) NextDownloads(activeDownloads, onCancelDownload) else Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(22.dp))
                    .background(colors.card)
                    .border(1.dp, colors.accentDecorative.copy(alpha = 0.4f), RoundedCornerShape(22.dp))
                    .padding(12.dp),
                verticalArrangement = spacedBy(8.dp),
            ) {
                Text(if (activeDownloads.all { it.status == "verifying" }) "Проверяю файлы модели" else "Загрузки", color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                activeDownloads.forEach { d ->
                    val frac = if (d.totalBytes > 0) (d.downloadedBytes.toFloat() / d.totalBytes).coerceIn(0f, 1f) else 0f
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = spacedBy(4.dp)) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(d.filename.ifBlank { d.modelName }, color = colors.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis, modifier = Modifier.weight(1f).padding(end = 10.dp))
                                Text(
                                    "${formatBytes(d.downloadedBytes)} / ${formatBytes(d.totalBytes)}" + if (d.speedBps > 0) " · ${formatBytes(d.speedBps)}/с" else "",
                                    color = colors.textSecondary,
                                    fontSize = 12.sp,
                                )
                            }
                            LinearProgressIndicator(
                                progress = { frac },
                                modifier = Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(999.dp)),
                                color = colors.accentDecorative,
                                trackColor = colors.control,
                            )
                        }
                        MotionIconButton(onClick = { onCancelDownload(d.id) }) {
                            Icon(MindIcons.Close, contentDescription = "Отменить", tint = colors.textSecondary)
                        }
                    }
                }
            }
        }

        AnimatedContent(
            targetState = activeTab, modifier = Modifier.weight(1f).fillMaxWidth(),
            transitionSpec = {
                if (next) ai.vetro.panoramaTransition(targetState > initialState) else ai.vetro.collectionTransition(targetState > initialState)
            }, label = "modelTabs",
        ) { tab ->
            Column(Modifier.fillMaxSize(), verticalArrangement = spacedBy(14.dp)) {
                if (tab == 0) {
                    // Вкладка «Обзор» — каталог Hugging Face
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ai.vetro.ui.components.SpringyOutlinedField(value=searchQuery,onValueChange={searchQuery=it},modifier=Modifier.weight(1f),
                            placeholder={Text("GGUF", maxLines=1)},shape=RoundedCornerShape(28.dp),
                            leadingIcon={Icon(MindIcons.Search,null)},singleLine=true,
                            keyboardOptions=androidx.compose.foundation.text.KeyboardOptions(imeAction=androidx.compose.ui.text.input.ImeAction.Search),
                            keyboardActions=androidx.compose.foundation.text.KeyboardActions(onSearch={search(selectedTask)}),
                            trailingIcon=if(searchQuery.isNotEmpty()){{MotionIconButton(onClick={searchQuery=""}){Icon(MindIcons.Close,"Очистить")}}}else null)
                        Orb(MindIcons.Search,"Найти",primary=true,size=54){search(selectedTask)}
                    }

                    Row(Modifier.horizontalScroll(rememberScrollState()),horizontalArrangement = spacedBy(8.dp)) {
                        tasks.forEach { (id, label) ->
                            ai.vetro.ui.components.SelectionPill(
                                selected = selectedTask == id,
                                onClick = {
                                    selectedTask = id
                                    search(id)
                                },
                                label = { Text(label, fontSize = 12.sp) },
                            )
                        }
                    }

                    if (hfLoading) {
                        Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(color = colors.accentDecorative)
                        }
                    } else {
                        LazyColumn(
                            contentPadding = PaddingValues(bottom = 98.dp),
                            modifier = Modifier.fillMaxSize().underHeader(22.dp),
                            verticalArrangement = spacedBy(10.dp),
                        ) {
                            items(hfResults, key = { it.repoId }) { model ->
                                HfModelCard(
                                    model = model,
                                    onInspectFiles = { onOpenHfDetail(model.repoId) },
                                    onLaunchCloud = { onOpenHfDetail(model.repoId) },
                                )
                            }
                        }
                    }
                } else {
                    // Вкладка «Мои модели»
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalArrangement = spacedBy(5.dp),
                    ) {
                        if (storage != null) {
                            Text(
                                text = "Единое хранилище: ${formatBytes(storage.totalUniqueBlobBytes)} на диске" +
                                    if (storage.deduplicatedSavedBytes > 0) " (дедупликация сэкономила ${formatBytes(storage.deduplicatedSavedBytes)})" else "",
                                color = colors.textSecondary,
                                fontSize = 13.sp,
                            )
                        } else {
                            Spacer(Modifier.width(1.dp))
                        }

                        if (isInferenceHostSupported() || browseHost != null) {
                            val label = if (browseHost == null) "Добавить модель с диска" else "Добавить модель с компьютера"
                            val add = { if (browseHost != null) picking = true else { pickLocalModelFile()?.let(onImportLocalModel); Unit } }
                            // With nothing installed yet, adding a model is what this page is for.
                            if (next && myModels.isEmpty()) VetroPrimaryButton(label, add, icon = Icons.Outlined.FolderOpen)
                            else VetroSecondaryButton(label, onClick = add, icon = Icons.Outlined.FolderOpen, height = 40.dp)
                        }
                    }

                    if (myModels.isEmpty()) {
                        Box(
                            modifier = Modifier
                                .then(if (next) Modifier.fillMaxWidth() else Modifier.fillMaxSize())
                                .card(RoundedCornerShape(if (next) 24.dp else 16.dp), colors.card)
                                .padding(32.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = spacedBy(8.dp)) {
                                Icon(Icons.Outlined.Inventory2, contentDescription = null, tint = colors.textMuted, modifier = Modifier.size(36.dp))
                                Text("Пока нет установленных моделей", color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                                Text(
                                    "Скачайте совместимую модель во вкладке «Обзор» или импортируйте существующий .gguf файл с диска.",
                                    color = colors.textSecondary,
                                    fontSize = 13.sp,
                                )
                            }
                        }
                    } else {
                        LazyColumn(
                            contentPadding = PaddingValues(bottom = 98.dp),
                            modifier = Modifier.fillMaxSize().underHeader(22.dp),
                            verticalArrangement = spacedBy(10.dp),
                        ) {
                            items(myModels.mapNotNull { engines[it.id] }.filter { it.decisionNeeded }, key = { "engine-" + it.modelId }) { choice ->
                                EngineBanner(choice, engineInstall, { onInstallEngine(it, choice.modelId) }, { onEngineDetails(choice.modelId) })
                            }
                            // One button of the list is the main one: the chat with what is running, otherwise the first start.
                            val lead = (myModels.firstOrNull { m -> runningModels.any { it.modelId == m.id } } ?: myModels.firstOrNull())?.id
                            items(myModels, key = { it.id }) { m ->
                                val running = runningModels.find { it.modelId == m.id }
                                if (next) NextLocalModel(m, running, engines[m.id], m.id == lead, { onStartModel(m.id) }, { onStopModel(m.id) },
                                    { onOpenChatWithModel(m.id) }, { onDeleteModel(m.id) }, { onEngineDetails(m.id) })
                                else LocalModelCard(
                                    model = m,
                                    running = running,
                                    onStart = { onStartModel(m.id) },
                                    onStop = { onStopModel(m.id) },
                                    onOpenChat = { onOpenChatWithModel(m.id) },
                                    onDelete = { onDeleteModel(m.id) },
                                    engine = engines[m.id],
                                    onEngine = { onEngineDetails(m.id) },
                                )
                            }
                        }
                    }
                }
        }

        }
    }

    // Bottom sheet with the repository's files: parameters and quantization as pills on every version.
    if (selectedHfDetail != null || detailLoading) {
        CollectionSheet(selectedHfDetail?.repoId ?: "Загрузка файлов репозитория…", onDismissHfDetail) {
            val dismiss = LocalSheetDismiss.current
            if (detailLoading || selectedHfDetail == null) {
                Box(Modifier.fillMaxWidth().height(120.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = colors.accentDecorative)
                }
            } else {
                FlowRow(horizontalArrangement = spacedBy(8.dp), verticalArrangement = spacedBy(6.dp)) {
                    selectedHfDetail.paramsB?.let { ModelPill(formatParams(it), accent = true) }
                    selectedHfDetail.activeParamsB?.let { ModelPill("A${formatParams(it)} активных") }
                    selectedHfDetail.license?.let { ModelPill(it) }
                    if (selectedHfDetail.gated) ModelPill("Gated")
                }
                if (selectedHfDetail.gated) {
                    Box(
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp))
                            .background(colors.warningSurface).padding(12.dp),
                    ) {
                        Text(
                            "Gated-репозиторий: убедитесь, что вы приняли условия на Hugging Face и указали Access Token в разделе «Ключи доступа».",
                            color = colors.onWarning, fontSize = 12.sp,
                        )
                    }
                }
                disks.firstOrNull { it.chosen }?.let { disk ->
                    Text("Скачается на ${disk.mount} · свободно ${formatBytes(disk.free)}", color = colors.textSecondary, fontSize = 13.sp)
                }
                val pickDisk: (() -> Unit)? = if (disks.size > 1) ({ diskError = null; pickingDisk = true }) else null
                if (selectedHfDetail.files.isEmpty()) {
                    Text(
                        "В этом репозитории не найдено отдельных файлов .gguf или .safetensors. Попробуйте GGUF-вариант модели.",
                        color = colors.textSecondary, fontSize = 13.sp,
                    )
                }
                val all = selectedHfDetail.files
                val best = all.firstOrNull { it.recommended }
                val card: @Composable (HfModelFile) -> Unit = { file ->
                    val extras = file.companions.mapNotNull { name -> all.firstOrNull { it.filename == name } }
                    val cloudCapable = !selectedHfDetail.gated && file.sha256 != null &&
                        file.filename.endsWith(".gguf", true) && file.kind == "model"
                    val onCloud = {
                        onOpenCloudForModel(selectedHfDetail.repoId, file.filename)
                        dismiss()
                    }
                    val onDownload = {
                        onStartDownload(
                            "${selectedHfDetail.repoId.substringAfterLast('/')} (${file.quantization ?: file.kind.uppercase()})",
                            selectedHfDetail.repoId,
                            file,
                            selectedHfDetail.task,
                        )
                        dismiss()
                    }
                    if (next) NextModelFile(file, extras, file == (best ?: all.first()), onCloud.takeIf { cloudCapable }, pickDisk, onDownload)
                    else HfFileCard(file, extras, cloudCapable, onCloud, pickDisk, onDownload)
                }
                val parts = all.filter { it.kind in setOf("mmproj", "mtp", "dflash") }
                best?.let { card(it) }
                val others = all.filter { it != best && it !in parts }
                if (best != null && others.isNotEmpty()) SheetSection("Другие версии")
                others.forEach { card(it) }
                if (parts.isNotEmpty()) {
                    var open by remember(selectedHfDetail.repoId) { mutableStateOf(false) }
                    Row(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(24.dp), hoverColor = colors.fillHover, pressColor = colors.fillPressed) { open = !open }.padding(horizontal = 6.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text("Компоненты · ${parts.size}", color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                            Text("Нужные скачиваются вместе с моделью", color = colors.textSecondary, fontSize = 12.sp)
                        }
                        Icon(if (open) MindIcons.Up else MindIcons.Down, if (open) "Свернуть" else "Развернуть", Modifier.size(16.dp), tint = colors.textSecondary)
                    }
                    if (open) parts.forEach { card(it) }
                }
            }
        }
    }
}

/** Small rounded label for a model fact (size, quantization, kind). */
@Composable
internal fun ModelPill(text: String, accent: Boolean = false) {
    val colors = LocalVetroColors.current
    Box(
        Modifier.clip(androidx.compose.foundation.shape.CircleShape)
            .background(if (accent) colors.accentSoft else colors.inset)
            .padding(horizontal = 10.dp, vertical = 4.dp),
    ) {
        Text(
            text, color = if (accent) colors.accentText else colors.textSecondary,
            fontSize = 11.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
        )
    }
}

internal fun formatParams(billions: Float): String =
    if (billions >= 10f || billions == billions.toInt().toFloat()) "${billions.toInt()}B" else "${(billions * 10).toInt() / 10.0}B"

internal fun kindLabel(kind: String): String? = when (kind) {
    "mmproj" -> "Зрение (mmproj)"
    "mtp" -> "MTP-драфтер"
    "dflash" -> "DFlash-драфтер"
    "shard" -> "Часть модели"
    else -> null
}

internal fun extrasNote(extras: List<HfModelFile>): String =
    "Вместе с моделью скачаются: " + extras.joinToString { "${kindLabel(it.kind)?.lowercase() ?: it.filename}, ${formatBytes(it.sizeBytes)}" } + "."

@Composable
private fun SheetSection(title: String) =
    Text(title, color = LocalVetroColors.current.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(start = 6.dp, top = 6.dp))

@Composable
private fun HfFileCard(file: HfModelFile, extras: List<HfModelFile>, cloudCapable: Boolean, onCloud: () -> Unit,
                       onPickDisk: (() -> Unit)?, onDownload: () -> Unit) {
    val colors = LocalVetroColors.current
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(colors.card).padding(14.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        if (file.recommended) Text("Рекомендуем для этого компьютера", color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        Text(file.filename, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        FlowRow(horizontalArrangement = spacedBy(6.dp), verticalArrangement = spacedBy(6.dp)) {
            kindLabel(file.kind)?.let { ModelPill(it, accent = true) }
            file.paramsB?.let { ModelPill(formatParams(it)) }
            file.activeParamsB?.let { ModelPill("A${formatParams(it)}") }
            file.quantization?.let { ModelPill(it, accent = true) }
            ModelPill(formatBytes(file.sizeBytes))
            CompatibilityBadge(file.advice.compatibility, file.advice.badgeLabel)
        }
        if (file.recommended || file.kind != "model") Text(file.advice.summary, color = colors.textSecondary, fontSize = 12.sp, lineHeight = 16.sp, maxLines = 3)
        if (file.recommended && extras.isNotEmpty()) Text(
            extrasNote(extras),
            color = colors.textSecondary, fontSize = 12.sp, lineHeight = 16.sp,
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = spacedBy(8.dp)) {
            if (cloudCapable) VetroSecondaryButton("Cloud GPU", onCloud, Modifier.weight(1f), height = 42.dp)
            VetroPrimaryButton("Скачать", onDownload, Modifier.weight(1f), height = 42.dp)
            if (onPickDisk != null) VetroIconAction(Icons.Outlined.FolderOpen, "Выбрать диск для загрузки", onPickDisk,
                Modifier.background(colors.inset, androidx.compose.foundation.shape.CircleShape),
                size = 42.dp, iconSize = 20.dp, tint = colors.textPrimary, shape = androidx.compose.foundation.shape.CircleShape)
        }
    }
}

@Composable
private fun HubTabPill(label: String, selected: Boolean, onClick: () -> Unit) {
    val colors = LocalVetroColors.current
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(24.dp))
            .background(if (selected) colors.actionFill else Color.Transparent)
            .vetroClickable(androidx.compose.foundation.shape.RoundedCornerShape(16.dp), onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
    ) {
        Text(
            text = label,
            color = if (selected) colors.onActionFill else colors.textSecondary,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

@Composable
private fun HfModelCard(
    model: HfModelSummary,
    onInspectFiles: () -> Unit,
    onLaunchCloud: () -> Unit,
) {
    if (isNext) return NextFoundModel(model, onInspectFiles, onLaunchCloud)
    val colors = LocalVetroColors.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(22.dp))
            .background(colors.card)
            .padding(16.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = spacedBy(10.dp, Alignment.Start),
            verticalArrangement = spacedBy(5.dp),
        ) {
            Column {
                FlowRow(horizontalArrangement = spacedBy(8.dp), verticalArrangement = spacedBy(4.dp)) {
                    Text(model.repoId, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    if (model.gated) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(50))
                                .background(colors.warningSurface)
                                .padding(horizontal = 6.dp, vertical = 2.dp),
                        ) {
                            Text("Gated", color = colors.onWarning, fontSize = 11.sp)
                        }
                    }
                }
                Text(
                    "${model.task} · ↓ ${formatCount(model.downloads)} · ♥ ${formatCount(model.likes)}",
                    color = colors.textMuted,
                    fontSize = 12.sp,
                )
                FlowRow(
                    Modifier.padding(top = 6.dp),
                    horizontalArrangement = spacedBy(6.dp),
                    verticalArrangement = spacedBy(6.dp),
                ) {
                    model.estimatedParamsB?.let { ModelPill(formatParams(it), accent = true) }
                    model.activeParamsB?.let { ModelPill("A${formatParams(it)}") }
                    model.quantizations.take(4).forEach { ModelPill(it) }
                    if (model.quantizations.size > 4) ModelPill("+${model.quantizations.size - 4}")
                }
            }
            CompatibilityBadge(model.advice.compatibility, model.advice.badgeLabel)
        }

        Text(model.advice.summary, color = colors.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = spacedBy(10.dp, Alignment.Start),
            verticalArrangement = spacedBy(5.dp),
        ) {
            Text(
                "Движок: ${model.advice.recommendedEngine} (${model.advice.recommendedAccelerator.uppercase()}) · Прогноз: ${model.advice.estimatedTpsRange}",
                color = colors.textMuted,
                fontSize = 12.sp,
            )
            FlowRow(horizontalArrangement = spacedBy(8.dp)) {
                VetroSecondaryButton("В облаке", onLaunchCloud, icon = Icons.Outlined.Cloud, height = 38.dp)
                VetroPrimaryButton("Выбрать файлы", onInspectFiles, height = 38.dp)
            }
        }
    }
}

@Composable
private fun LocalModelCard(
    model: ModelRecord,
    running: RunningModelInfo?,
    onStart: () -> Unit,
    onStop: () -> Unit,
    onOpenChat: () -> Unit,
    onDelete: () -> Unit,
    engine: ai.vetro.model.EngineChoice? = null,
    onEngine: () -> Unit = {},
) {
    val colors = LocalVetroColors.current
    FlowRow(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(22.dp))
            .background(colors.card)
            .border(
                1.dp,
                if (running != null) colors.accentDecorative.copy(alpha = 0.6f) else colors.divider,
                RoundedCornerShape(22.dp),
            )
            .padding(16.dp),
        horizontalArrangement = spacedBy(10.dp, Alignment.Start),
        verticalArrangement = spacedBy(5.dp),
    ) {
        Column(modifier = Modifier.widthIn(min = 180.dp), verticalArrangement = spacedBy(4.dp)) {
            FlowRow(horizontalArrangement = spacedBy(8.dp), verticalArrangement = spacedBy(4.dp)) {
                Text(model.displayName, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (running != null) {
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(999.dp))
                            .background(colors.successSurface)
                            .padding(horizontal = 8.dp, vertical = 2.dp),
                    ) {
                        Text("Запущена · порт ${running.port}", color = colors.onSuccess, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                    }
                }
            }
            FlowRow(horizontalArrangement = spacedBy(6.dp), verticalArrangement = spacedBy(6.dp)) {
                model.paramsBillion?.let { ModelPill(formatParams(it), accent = true) }
                model.quantization?.let { ModelPill(it, accent = true) }
                ModelPill(model.format.uppercase())
                model.architecture?.let { ModelPill(it) }
                ModelPill(formatBytes(model.sizeBytes))
            }
            if (engine != null) Text(
                (engine.options.firstOrNull { it.id == engine.active }?.title ?: "Движок не выбран") + " · контекст ${formatValue(engine.setup.context.toDouble())}" +
                    if (engine.setup.companions.isEmpty()) "" else " · " + engine.setup.companions.joinToString(", ", transform = ::companionName),
                color = colors.textMuted, fontSize = 12.sp)
        }

        FlowRow(horizontalArrangement = spacedBy(8.dp), verticalArrangement = spacedBy(4.dp)) {
            if (model.engineHint == "stable-diffusion.cpp" && running == null) {
                ModelPill("Изображения · MCP", accent = true)
                VetroSecondaryButton("Копировать ID", { ai.vetro.copyToClipboard(model.id) }, height = 38.dp)
            } else if (running != null) {
                VetroPrimaryButton("Открыть чат", onOpenChat, height = 38.dp)
                VetroSecondaryButton("Остановить", onStop, height = 38.dp)
            } else {
                VetroPrimaryButton("Запустить", onStart, icon = Icons.Outlined.PlayArrow, height = 38.dp)
            }
            if (engine != null) MotionIconButton(onClick = onEngine) {
                Icon(MindIcons.Tune, contentDescription = "Движок и настройки", tint = colors.textMuted)
            }
            MotionIconButton(onClick = onDelete) {
                Icon(MindIcons.Trash, contentDescription = "Удалить", tint = colors.textMuted)
            }
        }
    }
}

@Composable
fun CompatibilityBadge(level: String, label: String) {
    val colors = LocalVetroColors.current
    val (bg, fg) = when (level) {
        "fits_in_vram" -> colors.successSurface to colors.onSuccess
        "partial_offload", "cpu_only" -> colors.warningSurface to colors.onWarning
        else -> colors.dangerSurface to colors.onDanger
    }
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(bg)
            .padding(horizontal = 10.dp, vertical = 4.dp),
    ) {
        Text(label, color = fg, fontSize = 11.sp, fontWeight = FontWeight.Medium)
    }
}

/** The same units as everywhere else in the app and on Hugging Face. */
fun formatBytes(bytes: Long): String = ai.vetro.ui.components.formatSize(bytes)

internal fun formatCount(n: Long): String = when {
    n >= 1_000_000 -> "${(n / 100_000) / 10.0}M"
    n >= 1_000 -> "${(n / 100) / 10.0}K"
    else -> n.toString()
}
