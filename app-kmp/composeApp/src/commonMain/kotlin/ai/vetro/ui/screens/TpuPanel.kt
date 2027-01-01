package ai.vetro.ui.screens

import ai.vetro.ui.design.Text
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

@Composable
internal fun TpuPanel(
    client: VetroHostClient, session: CloudSessionRecord?, configured: Boolean, local: Boolean,
    busy: Boolean, canChat: Boolean, now: Long, onSettings: () -> Unit, onChat: (CloudSessionRecord) -> Unit,
    probe: (suspend () -> Unit) -> Unit, change: (suspend () -> Unit) -> Unit,
) {
    val colors = LocalVetroColors.current
    ProviderStatusLine("Сеанс Vetro не останавливает TPU VM. Пока машина работает, Google Cloud продолжает начислять плату.")
    if (session != null) {
        val seconds = ((session.expiresAtMs - now) / 1000).coerceAtLeast(0)
        Text("${session.gpuName} · ${usd(session.hourlyRateUsd)}/ч · ${seconds/60} мин ${seconds%60} с", color = colors.textPrimary)
        Text(session.externalId.orEmpty(), color = colors.textSecondary, style = MaterialTheme.typography.bodySmall)
        FlowRow(horizontalArrangement = spacedBy(8.dp)) {
            MotionButton(enabled = !busy && canChat && seconds > 0, onClick = { onChat(session) }) { Text("Новый чат") }
            MotionTextButton(enabled = !busy, onClick = { change { client.stopCloudSession(session.id) } }) { Text("Отключить TPU") }
        }
        return
    }
    if (!local) {
        ProviderStatusLine("Подключение доступно на локальном хосте.")
        return
    }
    if (!configured) {
        ProviderStatusLine("Добавьте временный токен Google Cloud. Нужен доступ к чтению узла.")
        MotionOutlinedButton(onClick = onSettings) { Text("Добавить токен") }
        return
    }
    var code by remember { mutableStateOf("") }
    var price by remember { mutableStateOf("") }
    var reference by remember { mutableStateOf("") }
    var showDiscovery by remember { mutableStateOf(false) }
    var gcpProject by remember { mutableStateOf("") }
    var gcpZone by remember { mutableStateOf("us-central1-a") }
    var discoveredNodes by remember { mutableStateOf<List<TpuNodeItem>>(emptyList()) }
    var result by remember(code, price, reference) { mutableStateOf<TpuBenchmark?>(null) }
    var expired by remember(result) { mutableStateOf(false) }
    LaunchedEffect(result) {
        result?.let {
            delay((it.expires - System.currentTimeMillis()).coerceAtLeast(0))
            expired = true
        }
    }
    Text("Запустите serve_tpu.py на своей VM и откройте SSH-туннель на порт 18443.", color = colors.textSecondary)
    MotionTextButton(onClick = { showDiscovery = !showDiscovery }) {
        Text(if (showDiscovery) "Скрыть поиск TPU VM" else "Найти готовые TPU VM в проекте GCP", color = colors.accentText)
    }
    if (showDiscovery) {
        Row(horizontalArrangement = spacedBy(8.dp)) {
            ai.vetro.ui.components.SpringyOutlinedField(gcpProject, { gcpProject = it.trim() }, Modifier.weight(1f), enabled = !busy, singleLine = true, label = { Text("GCP Project ID") })
            ai.vetro.ui.components.SpringyOutlinedField(gcpZone, { gcpZone = it.trim() }, Modifier.weight(1f), enabled = !busy, singleLine = true, label = { Text("Зона (напр. us-central1-a)") })
        }
        MotionOutlinedButton(
            enabled = !busy && gcpProject.isNotEmpty() && gcpZone.isNotEmpty(),
            onClick = { probe { discoveredNodes = client.listTpuNodes(gcpProject, gcpZone).nodes } },
        ) { Text("Найти TPU VM") }
        discoveredNodes.forEach { n ->
            Text(
                "${n.node} · ${n.acceleratorType} · ${n.state}/${n.health} · IP ${n.ip}" + if (n.ready) " (готов)" else "",
                color = if (n.ready) colors.onSuccess else colors.textSecondary,
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
    ai.vetro.ui.components.SpringyOutlinedField(code, { code = it.trim() }, Modifier.fillMaxWidth(), enabled = !busy,
        singleLine = true, label = { Text("Код подключения из serve_tpu.py") })
    ai.vetro.ui.components.SpringyOutlinedField(price, { price = it }, Modifier.fillMaxWidth(), enabled = !busy,
        singleLine = true, label = { Text("Весь узел TPU · $/час") })
    ai.vetro.ui.components.SpringyOutlinedField(reference, { reference = it }, Modifier.fillMaxWidth(), enabled = !busy,
        singleLine = true, label = { Text("GPU · $/млн выходных токенов") })
    ProviderStatusLine("Введите цену GPU для той же модели и нагрузки. Тест отправит четыре коротких запроса без истории чата. Во время теста действует тариф VM.")
    val rate = price.replace(',', '.').toDoubleOrNull() ?: 0.0
    val gpu = reference.replace(',', '.').toDoubleOrNull() ?: 0.0
    MotionOutlinedButton(enabled = !busy && code.isNotEmpty() && rate.isFinite() && rate > 0 && gpu.isFinite() && gpu > 0,
        onClick = { result = null; probe { result = client.probeTpu(code, rate, gpu) } }) {
        Text(if (busy) "Проверка…" else "Проверить и сравнить")
    }
    result?.let { r ->
        Text("${r.model} · ${r.node} · ${r.hardware}", color = colors.textPrimary)
        Text("${(r.tps * 10).toLong()/10.0} ток/с · TPU ≈ ${usd(r.cost)} против GPU ${usd(r.gpu)} за млн", color = colors.textPrimary)
        when {
            r.id == null -> ProviderStatusLine("По замеру TPU не дешевле. Подключение не предложено.")
            expired -> ProviderStatusLine("Прошло две минуты. Повторите замер.")
            else -> {
                ProviderStatusLine("Оценка при непрерывной генерации после прогрева. Запросы уйдут на выбранную VM. Сеанс отключится через час или после трёх минут простоя.")
                MotionButton(enabled = !busy, onClick = { change { client.connectTpu(r.id) } }) { Text("Подключить на час") }
            }
        }
    }
}
