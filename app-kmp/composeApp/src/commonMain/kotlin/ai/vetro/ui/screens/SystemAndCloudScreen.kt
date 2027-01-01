package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import androidx.compose.foundation.lazy.rememberLazyListState
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.components.*
import ai.vetro.model.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Экран «Система и Cloud GPU» (док. 01 §8, док. 02 §5–8, док. 03 §3–4, док. 04 §3):
 * - Живая телеметрия CPU / GPU / RAM / VRAM / температуры / диска
 * - Обнаруженные инференс-движки (llama.cpp, LocalAI) и запущенные процессы
 * - Cloud GPU Manager (Vast.ai / Runpod BYO API key): три предложения (Дешёвый / Оптимальный / Быстрый),
 *   явное подтверждение аренды, лимит по времени, предупреждение за 3 мин + продление на 1 час,
 *   автозакрытие через 3 минуты простоя.
 */
@Composable
fun SystemAndCloudScreen(
    cloudOnly: Boolean,
    hardware: HardwareSnapshot?,
    backends: List<BackendStatus>,
    runningModels: List<RunningModelInfo>,
    queue: InferenceQueue?,
    onCancelJob: (String) -> Unit,
    cloudPanel: @Composable () -> Unit,
    onStopLocalModel: (modelId: String) -> Unit,
) {
    val colors = LocalVetroColors.current
    val list = rememberLazyListState()
    if (isNext && !cloudOnly) return NextSystem(list, hardware, backends, runningModels, queue, onCancelJob, onStopLocalModel)
    LazyColumn(
        state = list,
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal=16.dp),
        contentPadding=PaddingValues(top=20.dp, bottom=104.dp),
        verticalArrangement = spacedBy(18.dp),
    ) {
        item {
            ScreenTitle(if (cloudOnly) "Cloud GPU" else "Система")
        }

        if (cloudOnly) {
            item { cloudPanel() }
            return@LazyColumn
        }

        // Телеметрия оборудования
        item {
            if (hardware == null) {
                Text("Опрос оборудования...", color = colors.textMuted)
            } else {
                BoxWithConstraints(Modifier.fillMaxWidth()) {
                    val narrow = maxWidth < 640.dp
                    FlowRow(Modifier.fillMaxWidth(), maxItemsInEachRow = if (narrow) 1 else 3,
                        horizontalArrangement = spacedBy(12.dp),
                        verticalArrangement = spacedBy(10.dp)) {
                    MetricSurfaceCard(
                        modifier = Modifier.weight(1f),
                        title = "Процессор (CPU)",
                        primary = "${hardware.cpu.usagePercent.toInt()}%",
                        detail = "${hardware.cpu.brand} (${hardware.cpu.physicalCores} ядер / ${hardware.cpu.logicalCores} потоков)",
                        progress = (hardware.cpu.usagePercent / 100f).coerceIn(0f, 1f),
                    )
                    val ramPct = if (hardware.ramTotalMb > 0) hardware.ramUsedMb.toFloat() / hardware.ramTotalMb else 0f
                    MetricSurfaceCard(
                        modifier = Modifier.weight(1f),
                        title = "Оперативная память (RAM)",
                        primary = "${hardware.ramUsedMb / 1024} / ${hardware.ramTotalMb / 1024} ГБ",
                        detail = "Свободно: ${hardware.ramAvailableMb / 1024} ГБ",
                        progress = ramPct.coerceIn(0f, 1f),
                    )
                    val gpu = hardware.gpus.firstOrNull()
                    if (gpu != null) {
                        val vramPct = if (gpu.vramTotalMb > 0) gpu.vramUsedMb.toFloat() / gpu.vramTotalMb else 0f
                        MetricSurfaceCard(
                            modifier = Modifier.weight(1f),
                            title = "GPU · ${gpu.name}",
                            primary = "${gpu.vramUsedMb} / ${gpu.vramTotalMb} МБ VRAM",
                            detail = buildString {
                                gpu.temperatureC?.let { append("${it.toInt()} °C · ") }
                                gpu.utilizationPercent?.let { append("Нагрузка ${it.toInt()}% · ") }
                                append(gpu.accelerators.joinToString("/").uppercase())
                            },
                            progress = vramPct.coerceIn(0f, 1f),
                        )
                    }
                    }
                }
            }
        }

        item {
            InferenceQueuePanel(queue, runningModels, onCancelJob)
        }

        // Движки и запущенные процессы
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(20.dp))
                    .background(colors.card)
                    .padding(16.dp),
                verticalArrangement = spacedBy(10.dp),
            ) {
                Text("Инференс-движки и активные модели", color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Row(horizontalArrangement = spacedBy(10.dp)) {
                    backends.forEach { b ->
                        Row(
                            modifier = Modifier
                                .weight(1f)
                                .clip(RoundedCornerShape(20.dp))
                                .background(colors.control)
                                .padding(12.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(b.displayName, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text(engineState(b), color = colors.textMuted, fontSize = 11.sp)
                            }
                            Box(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(999.dp))
                                    .background(if (b.available) colors.successSurface else colors.warningSurface)
                                    .padding(horizontal = 8.dp, vertical = 3.dp),
                            ) {
                                Text(
                                    if (b.available) "Готов" else "Ожидает",
                                    color = if (b.available) colors.onSuccess else colors.onWarning,
                                    fontSize = 11.sp,
                                )
                            }
                        }
                    }
                }
                if (runningModels.isNotEmpty()) {
                    runningModels.filter { !it.isRemoteGpu }.forEach { rm ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(20.dp))
                                .background(colors.control)
                                .padding(10.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text("${rm.modelName} · ${rm.backend} · порт ${rm.port} · ngl=${rm.gpuLayers} · ctx=${rm.contextLength}", modifier = Modifier.weight(1f), color = colors.textPrimary, fontSize = 12.sp)
                            MotionTextButton(
                                enabled = queue?.jobs?.none { it.modelId == rm.modelId } != false,
                                onClick = { onStopLocalModel(rm.modelId) },
                            ) {
                                Text("Выгрузить", color = colors.onDanger, fontSize = 12.sp)
                            }
                        }
                    }
                }
            }
        }

    }
}

internal fun engineState(engine: BackendStatus): String = engine.version ?: when {
    engine.available -> "Обнаружен"
    engine.id == "llama_cpp" -> "Установится при первом запуске GGUF"
    else -> "Не настроен"
}

@Composable
private fun MetricSurfaceCard(
    modifier: Modifier,
    title: String,
    primary: String,
    detail: String,
    progress: Float,
) {
    val colors = LocalVetroColors.current
    val shown = androidx.compose.animation.core.animateFloatAsState(
        progress, ai.vetro.ui.motion.MotionTokens.springObject(), label = "telemetry")
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(20.dp))
            .background(colors.card)
            .padding(14.dp),
        verticalArrangement = spacedBy(8.dp),
    ) {
        Text(title, color = colors.textSecondary, fontSize = 12.sp)
        Text(primary, color = colors.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
        LinearProgressIndicator(
            progress = { shown.value },
            modifier = Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(999.dp)),
            color = colors.accentDecorative,
            trackColor = colors.control,
        )
        Text(detail, color = colors.textMuted, fontSize = 11.sp)
    }
}
