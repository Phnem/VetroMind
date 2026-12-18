package ai.vetro.ui.screens

import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.model.InferenceQueue
import ai.vetro.model.RunningModelInfo
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
internal fun InferenceQueuePanel(
    queue: InferenceQueue?,
    models: List<RunningModelInfo>,
    onCancel: (String) -> Unit,
) {
    val colors = LocalVetroColors.current
    Surface(color = colors.card, shape = RoundedCornerShape(14.dp)) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Задания моделей", color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            val description = when {
                queue == null -> "Нет данных об очереди"
                queue.memoryPressure -> "Мало свободной памяти. Новые задания запускаются по одному. После завершения работы можно выгрузить ненужные модели или перезапустить модель с меньшим контекстом."
                queue.serial -> "В режиме «Не мешать» задания выполняются по одному."
                queue.jobs.isEmpty() -> "Нет активных заданий"
                else -> "Каждая модель выполняет одно задание за раз."
            }
            Text(description, color = colors.textSecondary, fontSize = 13.sp)
            queue?.jobs?.forEach { job ->
                HorizontalDivider(color = colors.divider)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    val source = if (job.source == "pipeline") "Пайплайн" else "Чат / API"
                    val model = models.find { it.modelId == job.modelId }?.modelName ?: job.modelId
                    val state = when (job.status) {
                        "queued" -> "В очереди"
                        "running" -> "Выполняется"
                        "cancelling" -> "Останавливается"
                        else -> job.status
                    }
                    Column(Modifier.weight(1f)) {
                        Text("$source · $model", color = colors.textPrimary, fontSize = 13.sp,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                        val progress = if (job.responseBytes > 0) " · получено ${job.responseBytes} Б" else ""
                        Text(state + progress, color = colors.textSecondary, fontSize = 12.sp)
                    }
                    MotionTextButton(enabled = job.status != "cancelling", onClick = { onCancel(job.id) }) {
                        Text(if (job.status == "queued") "Отменить" else "Остановить")
                    }
                }
            }
        }
    }
}
