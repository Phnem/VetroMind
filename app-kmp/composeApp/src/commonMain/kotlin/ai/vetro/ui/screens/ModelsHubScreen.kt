@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package ai.vetro.ui.screens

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
import androidx.compose.foundation.shape.RoundedCornerShape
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
) {
    val colors = LocalVetroColors.current
    var activeTab by remember { mutableStateOf(0) } // 0 = Обзор, 1 = Мои модели
    var searchQuery by remember { mutableStateOf("GGUF") }
    var selectedTask by remember { mutableStateOf("all") }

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
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ScreenTitle("Модели")
        Box(Modifier.widthIn(max=420.dp)) {
            Segments(listOf("Обзор","Мои модели · ${myModels.size}"),activeTab){ activeTab=it }
        }

        // Активные загрузки всегда видны сверху, если они идут
        val activeDownloads = downloads.filter { it.status == "downloading" || it.status == "queued" }
        if (activeDownloads.isNotEmpty()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(22.dp))
                    .background(colors.card)
                    .border(1.dp, colors.accentDecorative.copy(alpha = 0.4f), RoundedCornerShape(22.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("Активные загрузки (докачка с проверкой SHA-256)", color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                activeDownloads.forEach { d ->
                    val frac = if (d.totalBytes > 0) (d.downloadedBytes.toFloat() / d.totalBytes).coerceIn(0f, 1f) else 0f
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text("${d.modelName} · ${d.filename}", color = colors.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    "${formatBytes(d.downloadedBytes)} / ${formatBytes(d.totalBytes)} · ${formatBytes(d.speedBps)}/с",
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
                ai.vetro.collectionTransition(targetState > initialState)
            }, label = "modelTabs",
        ) { tab ->
            Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                if (tab == 0) {
                    // Вкладка «Обзор» — каталог Hugging Face
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        ai.vetro.ui.components.SpringyOutlinedField(value=searchQuery,onValueChange={searchQuery=it},modifier=Modifier.weight(1f),
                            placeholder={Text("Поиск на Hugging Face", maxLines=1)},shape=RoundedCornerShape(28.dp),
                            leadingIcon={Icon(MindIcons.Search,null)},singleLine=true,
                            trailingIcon=if(searchQuery.isNotEmpty()){{MotionIconButton(onClick={searchQuery=""}){Icon(MindIcons.Close,"Очистить")}}}else null)
                        Orb(MindIcons.Search,"Найти",primary=true,size=54){onSearchHf(searchQuery,selectedTask)}
                    }

                    Row(Modifier.horizontalScroll(rememberScrollState()),horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        tasks.forEach { (id, label) ->
                            ai.vetro.ui.components.SelectionPill(
                                selected = selectedTask == id,
                                onClick = {
                                    selectedTask = id
                                    onSearchHf(searchQuery, id)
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
                        modifier = Modifier.fillMaxSize(),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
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
                        verticalArrangement = Arrangement.spacedBy(5.dp),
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

                        if (isInferenceHostSupported()) {
                            MotionOutlinedButton(
                                onClick = {
                                    val picked = pickLocalModelFile()
                                    if (picked != null) onImportLocalModel(picked)
                                },
                            ) {
                                Icon(Icons.Outlined.FolderOpen, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(8.dp))
                                Text("Импортировать локальную модель (.gguf)")
                            }
                        }
                    }

                    if (myModels.isEmpty()) {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .clip(RoundedCornerShape(16.dp))
                                .background(colors.card)
                                .padding(32.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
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
                        modifier = Modifier.fillMaxSize(),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            items(myModels, key = { it.id }) { m ->
                                val running = runningModels.find { it.modelId == m.id }
                                LocalModelCard(
                                    model = m,
                                    running = running,
                                    onStart = { onStartModel(m.id) },
                                    onStop = { onStopModel(m.id) },
                                    onOpenChat = { onOpenChatWithModel(m.id) },
                                    onDelete = { onDeleteModel(m.id) },
                                )
                            }
                        }
                    }
                }
        }

        }
    }

    // Модальный диалог выбора файлов / квантования модели Hugging Face
    if (selectedHfDetail != null || detailLoading) {
        VetroAlertDialog(
            onDismissRequest = onDismissHfDetail,
            containerColor = colors.surfaceRaised,
            title = {
                Text(
                    selectedHfDetail?.repoId ?: "Загрузка файлов репозитория...",
                    color = colors.textPrimary,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            },
            text = {
                if (detailLoading || selectedHfDetail == null) {
                    Box(Modifier.fillMaxWidth().height(120.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(color = colors.accentDecorative)
                    }
                } else {
                    Column(
                        modifier = Modifier.widthIn(min = 480.dp, max = 640.dp).heightIn(max = 420.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        if (!selectedHfDetail.gated) {
                            ProviderStatusLine("Для Vast.ai или Runpod выберите публичную модель в одном файле GGUF с SHA-256. Поиск GPU бесплатный.")
                        }
                        if (selectedHfDetail.gated) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(24.dp))
                                    .background(colors.warningSurface)
                                    .padding(10.dp),
                            ) {
                                Text(
                                    "Gated-репозиторий: убедитесь, что вы приняли условия на Hugging Face и указали Access Token в Расширенных настройках.",
                                    color = colors.onWarning,
                                    fontSize = 12.sp,
                                )
                            }
                        }
                        if (selectedHfDetail.files.isEmpty()) {
                            Text(
                                "В этом репозитории не найдено отдельных файлов .gguf или .safetensors. Попробуйте GGUF-вариант модели.",
                                color = colors.textSecondary,
                                fontSize = 13.sp,
                            )
                        } else {
                            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                items(selectedHfDetail.files) { file ->
                                    FlowRow(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .clip(RoundedCornerShape(22.dp))
                                            .background(colors.card)
                                            .padding(10.dp),
                                        verticalArrangement = Arrangement.spacedBy(5.dp),
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Column(modifier = Modifier.widthIn(min = 180.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                            Text(file.filename, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                                Text(formatBytes(file.sizeBytes), color = colors.textMuted, fontSize = 12.sp)
                                                file.quantization?.let { q ->
                                                    Text(q, color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                                                }
                                                CompatibilityBadge(file.advice.compatibility, file.advice.badgeLabel)
                                            }
                                            Text(file.advice.summary, color = colors.textSecondary, fontSize = 11.sp, maxLines = 2)
                                        }

                                        if (!selectedHfDetail.gated && file.sha256 != null &&
                                            file.filename.endsWith(".gguf", true) && "-of-" !in file.filename &&
                                            !file.filename.contains("mmproj", true)) {
                                            MotionTextButton(onClick = {
                                                onOpenCloudForModel(selectedHfDetail.repoId, file.filename)
                                                onDismissHfDetail()
                                            }) { Text("Cloud GPU") }
                                        }
                                        MotionButton(
                                            onClick = {
                                                onStartDownload(
                                                    "${selectedHfDetail.repoId.substringAfterLast('/')} (${file.quantization ?: "GGUF"})",
                                                    selectedHfDetail.repoId,
                                                    file,
                                                    selectedHfDetail.task,
                                                )
                                                onDismissHfDetail()
                                            },
                                            colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                                        ) {
                                            Text("Скачать", fontSize = 12.sp)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                MotionTextButton(onClick = onDismissHfDetail) {
                    Text("Закрыть", color = colors.textSecondary)
                }
            },
        )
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
    val colors = LocalVetroColors.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(22.dp))
            .background(colors.card)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.Start),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Column {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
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
                    "${model.task} · ↓ ${formatCount(model.downloads)} · ♥ ${formatCount(model.likes)}" +
                        (model.estimatedParamsB?.let { " · ~${it}B" } ?: ""),
                    color = colors.textMuted,
                    fontSize = 12.sp,
                )
            }
            CompatibilityBadge(model.advice.compatibility, model.advice.badgeLabel)
        }

        Text(model.advice.summary, color = colors.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.Start),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Text(
                "Движок: ${model.advice.recommendedEngine} (${model.advice.recommendedAccelerator.uppercase()}) · Прогноз: ${model.advice.estimatedTpsRange}",
                color = colors.textMuted,
                fontSize = 12.sp,
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MotionOutlinedButton(
                    onClick = onLaunchCloud,
                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                ) {
                    Icon(Icons.Outlined.Cloud, contentDescription = null, modifier = Modifier.size(15.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("В облаке", fontSize = 12.sp)
                }
                MotionButton(
                    onClick = onInspectFiles,
                    colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                ) {
                    Text("Выбрать файлы", fontSize = 12.sp)
                }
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
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.Start),
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Column(modifier = Modifier.widthIn(min = 180.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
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
            Text(
                buildString {
                    append(model.format.uppercase())
                    model.quantization?.let { append(" · $it") }
                    model.architecture?.let { append(" · $it") }
                    append(" · ${formatBytes(model.sizeBytes)}")
                    append(" · SHA-256 ${model.sha256.take(10)}…")
                },
                color = colors.textMuted,
                fontSize = 12.sp,
            )
        }

        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            if (running != null) {
                MotionButton(
                    onClick = onOpenChat,
                    colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                ) {
                    Text("Открыть чат", fontSize = 12.sp)
                }
                MotionOutlinedButton(onClick = onStop) {
                    Text("Остановить", fontSize = 12.sp)
                }
            } else {
                MotionButton(
                    onClick = onStart,
                    colors = ButtonDefaults.buttonColors(containerColor = colors.actionFill, contentColor = colors.onActionFill),
                ) {
                    Icon(Icons.Outlined.PlayArrow, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(4.dp))
                    Text("Запустить", fontSize = 12.sp)
                }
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

fun formatBytes(bytes: Long): String {
    if (bytes < 1024) return "$bytes Б"
    val kb = bytes / 1024.0
    if (kb < 1024) return "${(kb * 10).toLong() / 10.0} КБ"
    val mb = kb / 1024.0
    if (mb < 1024) return "${(mb * 10).toLong() / 10.0} МБ"
    val gb = mb / 1024.0
    return "${(gb * 100).toLong() / 100.0} ГБ"
}

private fun formatCount(n: Long): String = when {
    n >= 1_000_000 -> "${(n / 100_000) / 10.0}M"
    n >= 1_000 -> "${(n / 100) / 10.0}K"
    else -> n.toString()
}
