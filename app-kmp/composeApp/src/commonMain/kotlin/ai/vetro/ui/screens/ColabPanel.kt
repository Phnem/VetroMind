package ai.vetro.ui.screens

import ai.vetro.ui.motion.tonalButtonColors
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionOutlinedButton
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionButton
import ai.vetro.copyToClipboard
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.Segments
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Панель BYO-провайдера Google Colab с OAuth-входом и нативным Watchdog (Rust Core):
 * - Проверка остатка compute units до старта
 * - Поллинг занятых слотов A100/G4 раз в 30 сек без расхода квоты
 * - Таймаут соединения 60 сек + гарантированное гашение и проверка 0 активных машин
 * - Умный выбор железа (T4/L4 для коротких/лёгких задач вместо A100/G4)
 * - На Windows использует прямой протокол Colab API из Rust или WSL2-мост
 */
@Composable
internal fun ColabPanel(
    client: VetroHostClient,
    session: CloudSessionRecord?,
    configured: Boolean,
    local: Boolean,
    busy: Boolean,
    canChat: Boolean,
    now: Long,
    onSettings: () -> Unit,
    onChat: (CloudSessionRecord) -> Unit,
    probe: (suspend () -> Unit) -> Unit,
    change: (suspend () -> Unit) -> Unit,
) {
    val colors = LocalVetroColors.current
    var status by remember { mutableStateOf<ColabStatusReport?>(null) }
    var oauthStart by remember { mutableStateOf<ColabOAuthStartResponse?>(null) }
    var oauthCode by remember { mutableStateOf("") }
    var taskIndex by remember { mutableStateOf(0) } // 0 = Транскрибация/Лёгкий, 1 = Средний, 2 = Крупная LLM
    var tierChoice by remember { mutableStateOf("auto") }
    var modelInput by remember { mutableStateOf("Qwen/Qwen2.5-7B-Instruct") }
    var limitMinutes by remember { mutableStateOf(60) }
    var recommendation by remember { mutableStateOf<ColabRecommendation?>(null) }

    val taskKinds = listOf("transcription", "light_inference", "heavy_inference")
    val taskVrams = listOf(6, 16, 30)

    LaunchedEffect(configured, session?.id) {
        if (local) {
            status = runCatching { client.colabStatus() }.getOrNull()
        }
    }

    LaunchedEffect(taskIndex, tierChoice) {
        recommendation = runCatching {
            client.colabRecommend(
                taskKinds[taskIndex],
                taskVrams[taskIndex],
                tierChoice.takeIf { it != "auto" },
            )
        }.getOrNull()
    }

    status?.transport?.let { t ->
        val transportLabel = when (t.transport) {
            "official_colab_cli" -> "Официальный Colab CLI"
            "wsl2_colab_cli" -> "WSL2 Colab CLI мост (Windows)"
            else -> "Прямой протокол Colab API (Rust, без WSL2)"
        }
        ProviderStatusLine("Транспорт: $transportLabel · таймаут ${t.connectTimeoutSecs} с · поллинг слотов ${t.slotPollIntervalSecs} с")
    }

    if (session != null) {
        val seconds = ((session.expiresAtMs - now) / 1000).coerceAtLeast(0)
        Text(
            "${session.gpuName} · ~${session.hourlyRateUsd} units/ч · ${seconds / 60} мин ${seconds % 60} с",
            color = colors.textPrimary,
            fontWeight = FontWeight.Medium,
        )
        ProviderStatusLine(
            when (session.status) {
                "queueing_slot" -> "Слот занят: нативный Watchdog опрашивает доступность раз в 30 секунд БЕЗ расхода compute units."
                "stopping" -> "Watchdog завершает машину Colab и проверяет ноль активных инстансов…"
                "warning_3m" -> "До лимита осталось менее 3 минут. После лимита или 3 минут простоя машина будет гарантированно погашена."
                else -> "Тариф AI Pro активен только пока открыто соединение с хостом. При обрыве связи Watchdog погасит машину и проверит 0 активных инстансов."
            },
        )
        FlowRow(horizontalArrangement = spacedBy(8.dp)) {
            if (session.status in listOf("running", "warning_3m")) {
                MotionButton(enabled = !busy && canChat && seconds > 0, onClick = { onChat(session) }) {
                    Text("Новый чат")
                }
            }
            MotionTextButton(
                enabled = !busy,
                onClick = { change { client.stopCloudSession(session.id) } },
            ) {
                Text(
                    if (session.status == "queueing_slot") "Отменить очередь" else "Погасить и проверить 0 машин",
                    color = colors.onDanger,
                )
            }
        }
        return
    }

    if (!local) {
        ProviderStatusLine("Управление Google Colab доступно только на локальном Inference Host.")
        return
    }

    if (!configured) {
        ProviderStatusLine("Войдите через Google OAuth (токены сохраняются в системном Keychain/Credential Manager) либо добавьте OAuth-токен Colab.")
        FlowRow(horizontalArrangement = spacedBy(8.dp)) {
            MotionButton(
                enabled = !busy, colors = tonalButtonColors(oauthStart != null),
                onClick = { probe { oauthStart = client.colabStartOAuth() } },
            ) {
                Text("Войти через Google OAuth")
            }
            MotionOutlinedButton(onClick = onSettings) {
                Text("Добавить токен")
            }
        }
        oauthStart?.let { flow ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(22.dp))
                    .background(colors.control)
                    .padding(12.dp),
                verticalArrangement = spacedBy(8.dp),
            ) {
                Text(flow.instructions, color = colors.textSecondary, fontSize = 12.sp)
                Text(flow.authUrl, color = colors.accentText, fontFamily = FontFamily.Monospace, fontSize = 11.sp, maxLines = 3)
                MotionTextButton(onClick = { copyToClipboard(flow.authUrl) }) {
                    Text("Копировать ссылку OAuth", color = colors.accentText)
                }
                ai.vetro.ui.components.SpringyOutlinedField(
                    value = oauthCode,
                    onValueChange = { oauthCode = it },
                    modifier = Modifier.fillMaxWidth(),
                    singleLine = true,
                    label = { Text("Код авторизации Google OAuth") },
                )
                MotionButton(
                    enabled = !busy && oauthCode.isNotBlank(),
                    onClick = {
                        change {
                            client.colabExchangeOAuth(oauthCode.trim(), flow.state)
                            oauthStart = null
                            oauthCode = ""
                            status = client.colabStatus()
                        }
                    },
                ) {
                    Text("Завершить вход")
                }
            }
        }
        return
    }

    // Статус баланса compute units и проверка 0 активных машин
    status?.let { st ->
        val unitsText = st.computeUnitsBalance?.let { "Остаток: ${((it * 10).toLong() / 10.0)} compute units" }
            ?: "Остаток compute units будет проверен Watchdog перед стартом"
        val zeroText = if (st.zeroActiveVerified && st.activeRuntimes == 0) {
            "0 активных машин подтверждено"
        } else {
            "Активных машин: ${st.activeRuntimes}"
        }
        Text("$unitsText · $zeroText", color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        st.watchdogNotes.forEach { ProviderStatusLine(it) }
    }

    Text("Профиль задачи (умный выбор GPU)", color = colors.textSecondary, fontSize = 13.sp)
    Segments(listOf("Транскрибация (T4)", "Средняя (L4)", "Крупная (A100)"), taskIndex, !busy) {
        taskIndex = it
        tierChoice = "auto"
    }

    val tiers = listOf("auto", "T4", "L4", "A100", "G4")
    Segments(listOf("Авто", "T4", "L4", "A100", "G4"), tiers.indexOf(tierChoice).coerceAtLeast(0), !busy) {
        tierChoice = tiers[it]
    }

    recommendation?.let { rec ->
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(22.dp))
                .background(colors.control)
                .padding(12.dp),
            verticalArrangement = spacedBy(4.dp),
        ) {
            Text(
                "${rec.gpuName} (${rec.vramGb} ГБ VRAM) · ~${rec.estimatedUnitsPerHour} units/ч",
                color = colors.accentText,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Text(rec.reason, color = colors.textSecondary, fontSize = 12.sp)
        }
    }

    ai.vetro.ui.components.SpringyOutlinedField(
        value = modelInput,
        onValueChange = { modelInput = it },
        modifier = Modifier.fillMaxWidth(),
        singleLine = true,
        enabled = !busy,
        label = { Text("Модель / задача для Colab") },
    )

    val durations = listOf(30, 60, 120)
    Segments(listOf("30 мин", "1 час", "2 часа"), durations.indexOf(limitMinutes).coerceAtLeast(0), !busy) {
        limitMinutes = durations[it]
    }

    ProviderStatusLine("AI Pro работает без фонового режима (только при активном соединении). 200 единиц зависят от страны и недоступны на семейных/пробных подписках.")

    FlowRow(horizontalArrangement = spacedBy(8.dp)) {
        MotionButton(
            enabled = !busy && modelInput.isNotBlank(),
            onClick = {
                change {
                    client.colabStart(
                        modelId = modelInput.trim(),
                        taskKind = taskKinds[taskIndex],
                        requiredVramGb = taskVrams[taskIndex],
                        preferredTier = tierChoice.takeIf { it != "auto" },
                        timeLimitMinutes = limitMinutes,
                    )
                }
            },
        ) {
            Text("Запустить с Watchdog")
        }
        MotionOutlinedButton(
            enabled = !busy,
            onClick = { probe { status = client.colabStatus() } },
        ) {
            Text("Проверить баланс и 0 машин")
        }
    }
}
