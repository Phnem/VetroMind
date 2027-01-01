package ai.vetro.ui.screens

import ai.vetro.ui.motion.tonalButtonColors
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.NextBadge
import ai.vetro.ui.design.NextList
import ai.vetro.ui.design.NextRow
import ai.vetro.ui.design.RollingText
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.LinearProgressIndicator
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.*
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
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

/** A service that rents hardware to the host: what it is for, and the secret that signs the host in to it. */
internal class CloudSource(val id: String, val secret: String, val about: String, val field: String)

internal val cloudSources = listOf(
    CloudSource("vast_ai", "vast_api_key", "Почасовая аренда GPU под публичную GGUF-модель", "API-ключ Vast.ai"),
    CloudSource("runpod", "runpod_api_key", "GPU в Runpod Secure Cloud под GGUF-модель", "API-ключ Runpod"),
    CloudSource("tpu", "gcp_tpu_token", "Своя TPU VM в Google Cloud с vLLM", "Токен Google Cloud"),
    CloudSource("colab", "colab_oauth_token", "Ваш Google Colab с автоостановкой", "OAuth-токен Google Colab"),
)

private val readyStates = listOf("Готово","Ключ добавлен","Подключено","Установлен")

/** A service in the new design: a row of a list, its state at the end. */
@Composable
private fun ProviderRow(title: String, caption: String, status: String, onClick: (() -> Unit)?) {
    val tones = LocalDesignTones.current
    val ok = status in readyStates
    NextRow(title, note = caption, icon = if (ok) MindIcons.Check else Icons.Outlined.Key, onClick = onClick, status = {
        NextBadge(status, if (ok) tones.ink else tones.inkSoft, tones.idle, Modifier, dot = ok)
    })
}

// Compose port of FixikGroupSurface, ProviderSettingsCard and VetroStatusLine.
@Composable
internal fun ProviderGroup(
    title: String, caption: String, status: String,
    /** Set when a tap on the header adds or removes the service's key. */
    onHeader: (() -> Unit)? = null,
    content: (@Composable ColumnScope.() -> Unit)? = null,
) {
    val c = LocalVetroColors.current
    if (isNext) return NextList {
        ProviderRow(title, caption, status, onHeader)
        if (content != null) Column(Modifier.fillMaxWidth().padding(16.dp), spacedBy(16.dp), content = content)
    }
    val header = RoundedCornerShape(20.dp)
    Column(Modifier.fillMaxWidth(),verticalArrangement=spacedBy(10.dp)) {
        Row(Modifier.fillMaxWidth().clip(header).background(c.card)
            .then(if (onHeader == null) Modifier else Modifier.vetroClickable(header, hoverColor = c.fillHover, onClick = onHeader))
            .heightIn(min=64.dp).padding(horizontal=18.dp,vertical=14.dp),
            verticalAlignment=Alignment.CenterVertically,horizontalArrangement=spacedBy(12.dp)){
            val ok = status in readyStates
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
        if (content != null) Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.card).padding(16.dp),
            verticalArrangement=spacedBy(12.dp),content=content)
    }
}

/** The key of one service, added or removed from any device: the host keeps it in its keychain. */
@Composable
private fun CloudKeySheet(
    client: VetroHostClient, source: CloudSource, configured: Boolean, local: Boolean,
    changed: suspend () -> Unit, close: () -> Unit,
) {
    val c = LocalVetroColors.current
    val scope = rememberCoroutineScope()
    var value by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    CollectionSheet(cloudName(source.id), close) {
        val dismiss = LocalSheetDismiss.current
        fun send(request: suspend () -> Unit) {
            if (busy) return
            busy = true
            problem = null
            scope.launch {
                runCatching { request(); changed() }
                    .onSuccess { value = ""; dismiss() }
                    .onFailure { problem = it.message ?: "Нет связи с хостом" }
                busy = false
            }
        }
        Text(source.about, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp)
        Text(if (configured) "Ключ сохранён на ПК. Новый заменит его." else "Ключ хранится в системном хранилище ПК.",
            color = c.textPrimary, fontSize = 14.sp)
        SpringyOutlinedField(value, { value = it }, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            placeholder = { Text(source.field, maxLines = 1) })
        if (!local) ProviderStatusLine("В домашней сети ключ уходит на ПК без шифрования, через Telegram — в зашифрованном виде.")
        problem?.let { Text(it, color = c.onDanger, fontSize = 13.sp) }
        VetroPrimaryButton("Сохранить", { send { client.setSecret(source.secret, value.trim()) } },
            Modifier.fillMaxWidth(), enabled = value.isNotBlank() && !busy)
        if (configured) MotionTextButton(enabled = !busy, onClick = { send { client.deleteSecret(source.secret) } }) {
            Text("Удалить ключ", color = c.onDanger)
        }
    }
}

@Composable
internal fun ProviderStatusLine(message: String) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = spacedBy(8.dp)) {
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
    onModels: () -> Unit,
    onRefresh: suspend () -> Unit,
    onChat: (CloudSessionRecord) -> Unit,
    canChat: Boolean,
    tpuConfigured: Boolean = false,
    colabConfigured: Boolean = false,
    onKeysChanged: suspend () -> Unit = {},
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
    fun has(id: String) = when (id) {
        "colab" -> colabConfigured
        "tpu" -> tpuConfigured
        "runpod" -> runpodConfigured
        else -> vastConfigured
    }
    fun keyStatus(id: String) = when (id) {
        "colab" -> if (has(id)) "OAuth активен" else "Нет входа"
        "tpu" -> if (has(id)) "Токен добавлен" else "Нет токена"
        else -> if (has(id)) "Ключ добавлен" else "Нет ключа"
    }
    val configured = has(provider)
    // The service whose key is being edited.
    var keys by remember { mutableStateOf<String?>(null) }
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
        else -> keyStatus(provider)
    }
    // Nothing is rented from a phone: it sees every service and manages its key.
    if (session == null && !local) Column(Modifier.fillMaxWidth(), verticalArrangement = spacedBy(10.dp)) {
        if (isNext) NextList { cloudSources.forEach { ProviderRow(cloudName(it.id), it.about, keyStatus(it.id)) { keys = it.id } } }
        else cloudSources.forEach { source ->
            ProviderGroup(cloudName(source.id), source.about, keyStatus(source.id), onHeader = { keys = source.id })
        }
        ProviderStatusLine("Нажмите на сервис, чтобы добавить или заменить ключ. Аренду запускают в Vetro AI на ПК.")
        selected?.let { ProviderStatusLine("Выбранная модель: $it") }
    } else ProviderGroup(
        name,
        session?.modelId ?: cloudSources.first { it.id == provider }.about,
        status,
        onHeader = if (session == null) ({ keys = provider }) else null,
    ) {
        if (session == null) {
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
            ColabPanel(client, session, configured, local, busy, canChat, now, { keys = "colab" }, onChat,
                probe = { action -> perform(false, action) }, change = { action -> perform(true, action) })
            return@ProviderGroup
        }
        if (tpu) {
            TpuPanel(client, session, configured, local, busy, canChat, now, { keys = "tpu" }, onChat,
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
                if (isNext) Column {
                    RollingText("${remaining / 60} мин ${(remaining % 60).toString().padStart(2, '0')} с")
                    Text("до конца аренды · ${session.gpuName} · ${usd(session.hourlyRateUsd)}/ч", color = c.textSecondary, fontSize = 13.sp)
                } else Text("${session.gpuName}   ·   ${usd(session.hourlyRateUsd)}/ч   ·   ${remaining / 60} мин ${remaining % 60} с",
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
                FlowRow(horizontalArrangement = spacedBy(8.dp)) {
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
            !configured -> {
                ProviderStatusLine("Добавьте API-ключ своего аккаунта $name.")
                if (isNext) VetroPrimaryButton("Добавить ключ", { keys = provider })
                else MotionOutlinedButton(onClick = { keys = provider }) { Text("Добавить ключ") }
            }
            target == null -> {
                ProviderStatusLine("Откройте файлы модели в каталоге и выберите Cloud GPU рядом с нужным GGUF.")
                if (isNext) VetroPrimaryButton("Выбрать модель", onModels)
                else MotionOutlinedButton(onClick = onModels) { Text("Выбрать модель") }
            }
            else -> {
                Text("Модель: $selected", color = c.textSecondary, fontSize = 13.sp)
                Text("Лимит с начала аренды", color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                val durations=listOf(15,30,60,120,240)
                Box(Modifier.widthIn(max=480.dp)){
                    Segments(listOf("15 м","30 м","1 ч","2 ч","4 ч"),durations.indexOf(minutes),!busy){
                        minutes=durations[it]
                    }
                }
                // Once there are offers, choosing one of them is what comes next.
                MotionButton(modifier=Modifier.heightIn(min=46.dp),enabled = !busy, colors = tonalButtonColors(offers != null), onClick = {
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
    keys?.let { id ->
        CloudKeySheet(client, cloudSources.first { it.id == id }, has(id), local, onKeysChanged) { keys = null }
    }
    pending?.let { o ->
        VetroAlertDialog(onDismissRequest = { pending = null }, title = { Text("Подтвердить платную аренду?") },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = spacedBy(10.dp)) {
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
