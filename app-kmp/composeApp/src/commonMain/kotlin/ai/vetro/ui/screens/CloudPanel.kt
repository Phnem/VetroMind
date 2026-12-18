package ai.vetro.ui.screens

import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.*
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.foundation.background
import androidx.compose.ui.draw.clip
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// Compose port of FixikGroupSurface, ProviderSettingsCard and VetroStatusLine.
@Composable
internal fun ProviderGroup(title: String, caption: String, status: String, content: @Composable ColumnScope.() -> Unit) {
    val c = LocalVetroColors.current
    Column(Modifier.fillMaxWidth(),verticalArrangement=Arrangement.spacedBy(10.dp)) {
        Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.card)
            .heightIn(min=64.dp).padding(horizontal=18.dp,vertical=14.dp),
            verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(12.dp)){
            val ok = status in listOf("Готово","Ключ добавлен","Подключено","Установлен")
            Box(Modifier.size(32.dp).background(if(ok)c.successSurface else c.control,RoundedCornerShape(22.dp)),
                contentAlignment=Alignment.Center) {
                Icon(if(ok) MindIcons.Check else Icons.Outlined.Key,null,Modifier.size(18.dp),tint=if(ok)c.onSuccess else c.textSecondary)
            }
            Column(Modifier.weight(1f)) {
                Text(title,style=MaterialTheme.typography.titleMedium,color=c.textPrimary)
                Text(caption,color=c.textSecondary,fontSize=13.sp,lineHeight=18.sp)
            }
            Text(status,modifier=Modifier.widthIn(max=90.dp),color=if(ok)c.onSuccess else c.textSecondary,fontWeight=FontWeight.Medium,fontSize=13.sp,lineHeight=17.sp)
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.card).padding(16.dp),
            verticalArrangement=Arrangement.spacedBy(12.dp),content=content)
    }
}

@Composable
internal fun ProviderStatusLine(message: String) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(MindIcons.Info, null, Modifier.size(16.dp), tint = c.textSecondary)
        Text(message, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
    }
}

internal fun usd(value: Double): String {
    val units = kotlin.math.round(kotlin.math.abs(value) * 1_000_000).toLong()
    val suffix = (units % 1_000_000).toString().padStart(6, '0').trimEnd('0').padEnd(2, '0')
    return (if (value < 0 && units != 0L) "-$" else "$") + (units / 1_000_000) + "." + suffix
}

@Composable
internal fun BenchmarkLine(o: CloudOfferRecommendation) {
    val c = LocalVetroColors.current
    val rate = o.usdPerMillion
    if (o.samples == 0 || rate == null || o.medianTps == null) {
        Text("Нет замеров для этой модели и GPU", color = c.textSecondary, fontSize = 12.sp)
        return
    }
    val confidence = when (o.confidence) {
        "high" -> "высокая"
        "medium" -> "средняя"
        else -> "низкая"
    }
    Text("${o.estimatedTpsRange} ток/с · ≈ ${usd(rate)} за 1 млн токенов", color = c.accentText, fontSize = 13.sp)
    Text("Замеров ${o.samples} · уверенность $confidence", color = c.textSecondary, fontSize = 12.sp)
}

@Composable
internal fun CloudPanel(
    client: VetroHostClient,
    target: Pair<String, String>?,
    sessions: CloudSessionsResponse?,
    local: Boolean,
    vastConfigured: Boolean,
    runpodConfigured: Boolean,
    onSettings: () -> Unit,
    onModels: () -> Unit,
    onRefresh: suspend () -> Unit,
    onChat: (CloudSessionRecord) -> Unit,
    canChat: Boolean,
    tpuConfigured: Boolean = false,
    colabConfigured: Boolean = false,
) {
    val c = LocalVetroColors.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    val session = sessions?.sessions?.firstOrNull { it.provider in listOf("vast_ai", "runpod", "tpu", "colab") && it.status !in listOf("legacy", "terminated", "failed") }
    var chosen by remember(vastConfigured, runpodConfigured) {
        mutableStateOf(if (runpodConfigured && !vastConfigured) "runpod" else "vast_ai")
    }
    val provider = session?.provider ?: chosen
    val name = cloudName(provider)
    val runpod = provider == "runpod"
    val tpu = provider == "tpu"
    val colab = provider == "colab"
    val configured = when {
        colab -> colabConfigured
        tpu -> tpuConfigured
        runpod -> runpodConfigured
        else -> vastConfigured
    }
    LaunchedEffect(session?.id) { if (session != null) chosen = session.provider }
    var minutes by remember(target) { mutableStateOf(120) }
    var offers by remember(target, minutes, provider) { mutableStateOf<CloudOffersResponse?>(null) }
    var pending by remember(target, minutes, provider) { mutableStateOf<CloudOfferRecommendation?>(null) }
    var extension by remember { mutableStateOf<CloudSessionRecord?>(null) }
    var stopping by remember { mutableStateOf<CloudSessionRecord?>(null) }
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    val alert = sessions?.alerts?.find { it.sessionId == session?.id }
    val selected = target?.let { it.first + "/" + it.second }
    LaunchedEffect(offers, session?.id) {
        while (offers != null || session != null) {
            now = System.currentTimeMillis()
            delay(1000)
        }
    }

    fun perform(refresh: Boolean = true, action: suspend () -> Unit) {
        if (busy) return
        busy = true
        errorMessage = null
        scope.launch {
            try {
                runCatching { action() }.onFailure { errorMessage = it.message ?: "Нет связи с хостом" }
                if (refresh) runCatching { onRefresh() }.onFailure { errorMessage = "Не удалось проверить аренду. Откройте консоль $name." }
            } finally {
                busy = false
            }
        }
    }

    val status = when (session?.status) {
        "unconfirmed" -> "Проверяем заказ"
        "queueing_slot" -> "Очередь слота"
        "stopping" -> "Удаление"
        "provisioning" -> "Подготовка"
        "running" -> "Готово"
        "warning_3m" -> "Скоро остановка"
        else -> if (colab) {
            if (configured) "OAuth активен" else "Нет входа"
        } else if (tpu) {
            if (configured) "Токен добавлен" else "Нет токена"
        } else if (configured) "Ключ добавлен" else "Нет ключа"
    }
    ProviderGroup(
        name,
        session?.modelId ?: (if (colab) "BYO Google Colab · Watchdog" else if (tpu) "Своя TPU VM с vLLM" else selected ?: "Аренда GPU для публичной GGUF-модели"),
        status,
    ) {
        if (session == null && local) {
            Box(Modifier.widthIn(max=480.dp)){
                val providerList = listOf("vast_ai", "runpod", "tpu", "colab")
                Segments(listOf("Vast.ai","Runpod","TPU","Colab"), providerList.indexOf(provider).coerceAtLeast(0), !busy){
                    chosen = providerList[it]
                    errorMessage = null
                }
            }
        }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth(), color = c.accentDecorative)
        errorMessage?.let { ProviderStatusLine(it) }
        if (colab) {
            ColabPanel(client, session, configured, local, busy, canChat, now, onSettings, onChat,
                probe = { action -> perform(false, action) }, change = { action -> perform(true, action) })
            return@ProviderGroup
        }
        if (tpu) {
            TpuPanel(client, session, configured, local, busy, canChat, now, onSettings, onChat,
                probe = { action -> perform(false, action) }, change = { action -> perform(true, action) })
            return@ProviderGroup
        }
        if (session == null) {
            val last = sessions?.sessions?.filter { it.provider == provider && it.status != "legacy" }?.maxByOrNull { it.startedAtMs }
            when (last?.status) {
                "failed" -> ProviderStatusLine("Предыдущий заказ не подтверждён. Перед новой арендой проверьте метку vetro-${last.id} в консоли $name.")
                "terminated" -> ProviderStatusLine("Инстанс #${last.externalId} удалён.")
                else -> Unit
            }
        }
        when {
            session != null -> {
                val remaining = ((session.expiresAtMs - now) / 1000).coerceAtLeast(0)
                Text("${session.gpuName}   ·   ${usd(session.hourlyRateUsd)}/ч   ·   ${remaining / 60} мин ${remaining % 60} с",
                    color = c.textPrimary, fontWeight = FontWeight.Medium)
                Text(session.externalId?.let { "Инстанс #$it" } ?: "Метка vetro-${session.id}",
                    color = c.textSecondary, fontSize = 12.sp)
                val ready = session.status in listOf("running", "warning_3m")
                if (ready) sessions.stats[session.id]?.let { stats ->
                    Text("Расход с начала аренды ≈ ${usd(stats.estimatedSpendUsd)}", color = c.textPrimary, fontSize = 13.sp)
                    val tps = stats.medianTps
                    val speed = if (tps == null) "Для первого замера нужен ответ от 16 токенов" else
                        "Медиана ${kotlin.math.round(tps * 10) / 10} ток/с · замеров для этой конфигурации ${stats.samples}"
                    Text(speed, color = c.accentText, fontSize = 13.sp, lineHeight = 18.sp)
                }
                ProviderStatusLine(when {
                    session.status == "unconfirmed" -> "Ответ о создании не получен. Хост ищет и удаляет заказ по метке. Проверьте консоль $name."
                    session.status == "stopping" -> "Ожидаем подтверждения удаления. Пока инстанс существует, возможны списания."
                    !ready -> "Идёт оплачиваемая подготовка. При ошибке запуска хост запросит удаление."
                    alert?.warning3mActive == true -> "До лимита меньше трёх минут. Без продления генерация остановится."
                    else -> "После трёх минут простоя аренда завершится. Запросы к этой модели обрабатываются сторонним сервером."
                })
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (ready) {
                        MotionButton(enabled = !busy && canChat && remaining > 0, onClick = { onChat(session) }) { Text("Новый чат") }
                        MotionOutlinedButton(enabled = !busy && remaining > 0 && session.timeLimitMinutes <= 1380,
                            onClick = { extension = session }) { Text("+1 ч · ${usd(session.hourlyRateUsd)}") }
                    }
                    MotionTextButton(enabled = !busy, onClick = { stopping = session }) {
                        Text(if (ready || session.status == "provisioning") "Завершить" else "Проверить удаление", color = c.onDanger)
                    }
                }
            }
            !local -> ProviderStatusLine("Для запуска аренды откройте Vetro AI на локальном хосте.")
            !configured -> {
                ProviderStatusLine("В разделе расширенных настроек добавьте API-ключ своего аккаунта $name.")
                MotionOutlinedButton(onClick = onSettings) { Text("Перейти к настройкам") }
            }
            target == null -> {
                ProviderStatusLine("Откройте файлы модели в каталоге и выберите Cloud GPU рядом с нужным GGUF.")
                MotionOutlinedButton(onClick = onModels) { Text("Выбрать модель") }
            }
            else -> {
                Text("Лимит с начала аренды", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                val durations=listOf(15,30,60,120,240)
                Box(Modifier.widthIn(max=480.dp)){
                    Segments(listOf("15 м","30 м","1 ч","2 ч","4 ч"),durations.indexOf(minutes),!busy){
                        minutes=durations[it]
                    }
                }
                MotionButton(modifier=Modifier.heightIn(min=46.dp),enabled = !busy, onClick = {
                    offers = null
                    perform(false) { offers = client.cloudOffers(target.first, target.second, minutes, provider) }
                }) {
                    Icon(MindIcons.Search,null,Modifier.size(20.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(if (offers == null) "Найти GPU" else "Обновить предложения")
                }
                if (offers != null && offers?.provider != provider) ProviderStatusLine("Обновите хост для поддержки провайдера.")
                val live = offers?.takeIf { it.provider == provider && it.liveApiConnected && it.model == selected && it.minutes == minutes }
                live?.balanceUsd?.let { ProviderStatusLine("Баланс $name при поиске · ${usd(it)}") }
                live?.offers?.forEach { o ->
                    HorizontalDivider(color = c.divider)
                    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(o.title, color = c.textPrimary, fontWeight = FontWeight.Medium)
                            Text("${o.gpuName} · ${o.vramTotalGb} ГБ" + if (o.dlperf > 0) " · DLPerf ${o.dlperf.toInt()}" else "", color = c.textSecondary, fontSize = 13.sp)
                            BenchmarkLine(o)
                            Text("${usd(o.hourlyRateUsd)}/ч · за сеанс ≈ ${usd(o.estimatedSessionUsd)}", color = c.textSecondary, fontSize = 13.sp)
                        }
                        MotionOutlinedButton(enabled = !busy && o.quoteId != null && now < o.expires, onClick = { pending = o }) {
                            Text(if (now < o.expires) "Выбрать" else "Истекло")
                        }
                    }
                }
                if (live != null) ProviderStatusLine(
                    (if (runpod) "Secure Cloud · в оценке учтён временный диск." else "DLPerf — ориентир. В оценке учтена загрузка весов.") +
                        " Цена за миллион рассчитана для непрерывной генерации. Подготовка, простой и трафик могут увеличить расходы."
                )
            }
        }
    }
    pending?.let { o ->
        VetroAlertDialog(onDismissRequest = { pending = null }, title = { Text("Подтвердить платную аренду?") },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(selected.orEmpty())
                    Text("${if (runpod) "Runpod Secure Cloud" else "Vast.ai #${o.offerId}"} · ${o.gpuName} · ${o.vramTotalGb} ГБ VRAM · диск ${o.diskGb} ГБ")
                    BenchmarkLine(o)
                    Text("По требованию · ${usd(o.hourlyRateUsd)}/ч · $minutes мин с начала аренды, включая подготовку. Ориентир ${usd(o.estimatedSessionUsd)}.")
                    offers?.balanceUsd?.takeIf { it < o.estimatedSessionUsd }?.let {
                        Text("Баланс ${usd(it)} ниже оценки. Провайдер может остановить инстанс раньше срока.", color = c.onDanger)
                    }
                    if (runpod) {
                        Text("В оценку включён временный диск ≈ ${usd(o.diskHourUsd)}/ч. Ставка GPU взята из каталога. Если при запуске она окажется выше, хост запросит удаление Pod. За подготовку возможны списания.")
                    } else Text("Входящий трафик ${usd(o.downloadRate)}/ГБ, исходящий ${usd(o.uploadRate)}/ГБ. Время не ограничивает итоговую сумму.")
                    Text("Модель и запросы обрабатываются на стороннем сервере. При сбое проверьте удаление в консоли $name. После трёх минут простоя хост запросит удаление.")
                }
            },
            confirmButton = { MotionButton(enabled = !busy && o.expires > now && session == null, onClick = {
                pending = null
                offers = null
                perform { client.startCloudSession(checkNotNull(o.quoteId)) }
            }) { Text("Арендовать") } },
            dismissButton = { MotionTextButton(onClick = { pending = null }) { Text("Отмена") } })
    }
    extension?.let { s ->
        VetroAlertDialog(onDismissRequest = { extension = null }, title = { Text("Продлить аренду на час?") },
            text = { Text("Дополнительно до ${usd(s.hourlyRateUsd)} за вычисления. Диск и трафик оплачиваются по тарифу $name. Правило трёх минут простоя сохраняется.") },
            confirmButton = { MotionButton(enabled = !busy && session?.expiresAtMs == s.expiresAtMs, onClick = {
                extension = null
                perform { client.extendCloudSession(s) }
            }) { Text("Продлить") } },
            dismissButton = { MotionTextButton(onClick = { extension = null }) { Text("Отмена") } })
    }
    stopping?.let { s ->
        VetroAlertDialog(onDismissRequest = { stopping = null }, title = { Text("Завершить аренду?") },
            text = { Text("Облачная генерация остановится. Хост запросит удаление инстанса и его временных файлов.") },
            confirmButton = { MotionButton(enabled = !busy, onClick = {
                stopping = null
                perform { client.stopCloudSession(s.id) }
            }) { Text("Завершить") } },
            dismissButton = { MotionTextButton(onClick = { stopping = null }) { Text("Отмена") } })
    }
}
