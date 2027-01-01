package ai.vetro.ui.screens

import ai.vetro.model.isRemoteGpu
import ai.vetro.model.BackendStatus
import ai.vetro.model.HardwareSnapshot
import ai.vetro.model.InferenceQueue
import ai.vetro.model.RunningModelInfo
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.components.VetroStatusPill
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.NextList
import ai.vetro.ui.design.NextRow
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.PaneShape
import ai.vetro.ui.design.RollingText
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.TextRole
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.pane
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** 5900 MB as "5,8"; whole numbers stay short. */
internal fun gigabytes(mb: Long): String {
    val tenths = (mb * 10 + 512) / 1024
    return if (tenths % 10 == 0L) "${tenths / 10}" else "${tenths / 10},${tenths % 10}"
}

/**
 * The system in the new design. The one figure that decides what the computer can run, the free video memory, stands
 * on the open landscape; the window of the house is lit while the computer is connected. Everything else is below.
 */
@Composable
internal fun NextSystem(
    list: LazyListState, hardware: HardwareSnapshot?, backends: List<BackendStatus>, running: List<RunningModelInfo>,
    queue: InferenceQueue?, onCancelJob: (String) -> Unit, onStop: (String) -> Unit,
) = BoxWithConstraints(Modifier.fillMaxSize()) {
    val wide = maxWidth >= 840.dp
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), list, PaddingValues(top = 16.dp, bottom = 104.dp),
        verticalArrangement = spacedBy(16.dp)) {
        item("hero") { Hero(hardware) }
        if (wide) item("both") {
            Row(horizontalArrangement = spacedBy(16.dp)) {
                Column(Modifier.weight(1f), spacedBy(16.dp)) { Vitals(hardware); Engines(backends) }
                Column(Modifier.weight(1f), spacedBy(16.dp)) { Jobs(queue, running, onCancelJob); Active(running, backends, queue, onStop) }
            }
        } else {
            item("vitals") { Vitals(hardware) }
            item("jobs") { Jobs(queue, running, onCancelJob) }
            item("active") { Active(running, backends, queue, onStop) }
            item("engines") { Engines(backends) }
        }
    }
}

@Composable
private fun Hero(hardware: HardwareSnapshot?) {
    val tones = LocalDesignTones.current
    val gpu = hardware?.gpus?.firstOrNull()
    val used = gpu?.vramUsedMb ?: hardware?.ramUsedMb ?: 0L
    val total = gpu?.vramTotalMb ?: hardware?.ramTotalMb ?: 0L
    Column(Modifier.fillMaxWidth().height(248.dp)) {
        Text("Система", color = tones.ink, fontSize = TextRole.Heading.size, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(16.dp))
        if (hardware == null) {
            Text("Опрос оборудования…", color = tones.inkSoft, fontSize = TextRole.Body.size)
            Spacer(Modifier.height(16.dp))
            LinearProgressIndicator(Modifier.widthIn(max = 480.dp).fillMaxWidth(), tones.main[80])
            return@Column
        }
        RollingText("${gigabytes(used)} из ${gigabytes(total)} ГБ")
        Text(if (gpu == null) "Занято оперативной памяти" else "Занято видеопамяти · ${gpu.name}", color = tones.inkSoft,
            fontSize = TextRole.Caption.size, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Spacer(Modifier.height(16.dp))
        LinearProgressIndicator({ if (total > 0) used.toFloat() / total else 0f }, Modifier.widthIn(max = 480.dp).fillMaxWidth(), tones.main[80])
        if (gpu != null) {
            Spacer(Modifier.height(8.dp))
            Text(listOfNotNull(gpu.temperatureC?.let { "${it.toInt()} °C" }, gpu.utilizationPercent?.let { "нагрузка ${it.toInt()} %" },
                gpu.accelerators.joinToString(" и ") { it.uppercase() }.ifEmpty { null }).joinToString(" · "),
                color = tones.inkSoft, fontSize = TextRole.Caption.size)
        }
    }
}

@Composable
private fun Vitals(hardware: HardwareSnapshot?) {
    if (hardware == null) return
    Row(Modifier.fillMaxWidth().pane(PaneShape).padding(16.dp), spacedBy(24.dp)) {
        Vital("Процессор", "${hardware.cpu.usagePercent.toInt()} %", "${hardware.cpu.physicalCores} ядер, ${hardware.cpu.logicalCores} потоков",
            hardware.cpu.usagePercent / 100f, Modifier.weight(1f))
        Vital("Память", "${gigabytes(hardware.ramUsedMb)} из ${gigabytes(hardware.ramTotalMb)} ГБ", "Свободно ${gigabytes(hardware.ramAvailableMb)} ГБ",
            if (hardware.ramTotalMb > 0) hardware.ramUsedMb.toFloat() / hardware.ramTotalMb else 0f, Modifier.weight(1f))
    }
}

@Composable
private fun Vital(title: String, value: String, note: String, share: Float, modifier: Modifier) {
    val tones = LocalDesignTones.current
    Column(modifier) {
        Text(title, color = tones.inkSoft, fontSize = TextRole.Caption.size)
        RollingText(value, role = TextRole.Body)
        Spacer(Modifier.height(8.dp))
        LinearProgressIndicator({ share }, Modifier.fillMaxWidth(), tones.main[80])
        Spacer(Modifier.height(8.dp))
        Text(note, color = tones.inkSoft, fontSize = TextRole.Caption.size)
    }
}

@Composable
private fun Jobs(queue: InferenceQueue?, models: List<RunningModelInfo>, onCancel: (String) -> Unit) =
    NextList(title = "Задания моделей", note = queueNote(queue)) {
        queue?.jobs?.forEach { job ->
            NextRow(models.find { it.modelId == job.modelId }?.modelName ?: job.modelId,
                note = (if (job.source == "pipeline") "Пайплайн" else "Чат или API") + " · " + jobState(job.status).lowercase() +
                    if (job.responseBytes > 0) " · получено ${job.responseBytes} Б" else "", end = {
                VetroSecondaryButton(if (job.status == "queued") "Отменить" else "Остановить", { onCancel(job.id) },
                    enabled = job.status != "cancelling", height = 32.dp)
            })
        }
    }

@Composable
private fun Active(running: List<RunningModelInfo>, backends: List<BackendStatus>, queue: InferenceQueue?, onStop: (String) -> Unit) {
    val here = running.filter { !it.isRemoteGpu }
    if (here.isNotEmpty()) NextList(title = "Загружены в память") {
        here.forEach { model ->
            NextRow(model.modelName, note = listOf(backends.find { it.id == model.backend }?.displayName ?: model.backend,
                "порт ${model.port}", "слоёв на GPU ${model.gpuLayers}", "контекст ${model.contextLength}").joinToString(" · "), end = {
                VetroSecondaryButton("Выгрузить", { onStop(model.modelId) },
                    enabled = queue?.jobs?.none { it.modelId == model.modelId } != false, height = 32.dp)
            })
        }
    }
}

@Composable
private fun Engines(backends: List<BackendStatus>) {
    val colors = LocalVetroColors.current
    if (backends.isNotEmpty()) NextList(title = "Движки") {
        backends.forEach { engine ->
            NextRow(engine.displayName, note = engineState(engine), end = {
                VetroStatusPill(if (engine.available) "Готов" else "Ожидает", if (engine.available) colors.onSuccess else colors.textSecondary,
                    if (engine.available) colors.successSurface else colors.control, leadingDot = engine.available)
            })
        }
    }
}
