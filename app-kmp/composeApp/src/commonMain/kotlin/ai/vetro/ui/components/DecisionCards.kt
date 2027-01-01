package ai.vetro.ui.components

import ai.vetro.ui.design.ButtonRow
import ai.vetro.ui.design.inDesign
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.cardFill
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.trust.TrustPlatformBridge
import ai.vetro.trust.TrustProtocol
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Base64
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.*
import kotlin.math.roundToInt

private val TrustPayloadJson = Json { ignoreUnknownKeys = true }

private fun JsonObject.text(key: String) = (this[key] as? JsonPrimitive)?.contentOrNull.orEmpty()

/** The card the host is waiting on. Only its buttons answer it; a chat message does not. */
@Composable
internal fun DecisionCard(card: JsonObject) {
    val actions = LocalChatActions.current
    val id = card.text("id")
    var sent by remember(id) { mutableStateOf(false) }
    fun answer(build: JsonObjectBuilder.() -> Unit) {
        if (sent) return
        sent = true
        actions.answer(buildJsonObject { put("request_id", id); build() })
    }
    // A lost connection must not leave the card dead.
    LaunchedEffect(sent) { if (sent) { kotlinx.coroutines.delay(6_000); sent = false } }
    key(id) { Appear { if (card.text("type") == "ask") AskForm(card, sent, ::answer) else Approval(card, sent, ::answer) } }
}

@Composable
private fun CardShell(icon: ImageVector, title: String, danger: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val c = LocalVetroColors.current
    val shape = RoundedCornerShape(22.dp)
    Column(Modifier.fillMaxWidth().cardFill(shape, c.surfaceRaised.orNext { pane }).outline(1.dp, if (danger) c.danger.copy(.45f) else c.accentDecorative.copy(.45f), shape).padding(16.dp),
        verticalArrangement = spacedBy(13.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(11.dp)) {
            Box(Modifier.size(34.dp).background(if (danger) c.dangerSurface else c.accentSoft, CircleShape), contentAlignment = Alignment.Center) {
                Icon(icon, null, Modifier.size(18.dp), tint = if (danger) c.onDanger else c.accentText)
            }
            Text(title, color = c.textPrimary, fontSize = 16.sp, lineHeight = 21.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
        }
        content()
    }
}

@Composable
private fun DecisionButton(text: String, enabled: Boolean, modifier: Modifier = Modifier, danger: Boolean = false, onClick: () -> Unit) {
    val c = LocalVetroColors.current
    if (!danger || isNext) VetroPrimaryButton(text, onClick, modifier, enabled = enabled)
    else Box(modifier.height(44.dp).background(c.dangerActionFill.copy(if (enabled) 1f else .4f), CircleShape)
        .vetroClickable(CircleShape, hoverColor = c.fillHover, pressColor = c.fillPressed, enabled = enabled, onClick = onClick).padding(horizontal = 18.dp),
        contentAlignment = Alignment.Center) { Text(text, color = c.onDangerAction, fontSize = 13.sp, fontWeight = FontWeight.SemiBold) }
}

@Composable
private fun Approval(card: JsonObject, sent: Boolean, answer: (JsonObjectBuilder.() -> Unit) -> Unit) {
    val c = LocalVetroColors.current
    val scope = rememberCoroutineScope()
    val kind = card.text("kind")
    val trustChallenge = card["trust_challenge"] as? JsonObject
    val requiresPhoneSign = trustChallenge != null
    val danger = kind == "delete" || requiresPhoneSign
    var always by remember { mutableStateOf(false) }
    var why by remember { mutableStateOf<String?>(null) }
    var signing by remember { mutableStateOf(false) }
    var signError by remember { mutableStateOf<String?>(null) }

    // Stage 8: Enable FLAG_SECURE on Android while a protected approval sheet is visible.
    if (requiresPhoneSign) {
        DisposableEffect(trustChallenge) {
            TrustPlatformBridge.setScreenSecure(true)
            onDispose { TrustPlatformBridge.setScreenSecure(false) }
        }
    }

    val verifiedHitl: Pair<TrustProtocol.HitlOperationPayload, ByteArray>? = remember(trustChallenge) {
        if (trustChallenge == null) return@remember null
        runCatching {
            val payloadJson = trustChallenge["hitl_payload"]?.jsonObject ?: return@runCatching null
            val payload = TrustPayloadJson.decodeFromJsonElement(
                TrustProtocol.HitlOperationPayload.serializer(),
                payloadJson,
            )
            // Phone recomputes the canonical CBOR SHA-256 itself and refuses if mismatched!
            val localHash = payload.payloadHash()
            val localHex = localHash.joinToString("") { "%02x".format(it.toInt() and 0xFF) }
            val advertisedHex = trustChallenge.text("payload_hash_hex").lowercase()
            if (localHex != advertisedHex) return@runCatching null
            payload to localHash
        }.getOrNull()
    }
    val enrolled = remember(requiresPhoneSign) {
        if (requiresPhoneSign) TrustPlatformBridge.enrolledDevice() else null
    }

    CardShell(when (kind) { "delete" -> MindIcons.Trash; "command" -> Icons.Outlined.Terminal; else -> MindIcons.Edit }, card.text("title"), danger) {
        val detail = card.text("detail")
        if (detail.isNotBlank()) Text(detail, color = c.textSecondary, fontSize = 14.sp, lineHeight = 20.sp)
        val command = card.text("command")
        if (command.isNotBlank()) Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.codeBackground).padding(13.dp), verticalArrangement = spacedBy(5.dp)) {
            Text(command, color = c.textPrimary, fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 19.sp)
            if (card.text("cwd").isNotBlank()) Text("в папке ${card.text("cwd").replace('\\', '/')}", color = c.textMuted, fontSize = 12.sp)
        }
        val diff = card.text("diff")
        if (diff.isNotBlank()) Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.codeBackground).heightIn(max = 320.dp).verticalScroll(rememberScrollState())) { DiffLines(diff) }
        if (requiresPhoneSign) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.inset).padding(12.dp),
                verticalArrangement = spacedBy(6.dp),
            ) {
                Text(
                    "Защищённый режим · подпись телефоном",
                    color = c.accentText,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (verifiedHitl != null) {
                    verifiedHitl.first.formatForApprovalDisplay().forEach { (k, v) ->
                        Text("$k: $v", color = c.textPrimary, fontFamily = FontFamily.Monospace, fontSize = 12.sp, lineHeight = 17.sp)
                    }
                } else {
                    Text(
                        "Ошибка сверки хэша операции: подпись заблокирована.",
                        color = c.onDanger,
                        fontSize = 12.sp,
                    )
                }
                if (!TrustPlatformBridge.supportsHardwareBiometricSigning || enrolled == null) {
                    Text(
                        "Подтвердите эту операцию биометрией на привязанном телефоне Android.",
                        color = c.textSecondary,
                        fontSize = 12.sp,
                    )
                }
                if (signError != null) {
                    Text(signError!!, color = c.onDanger, fontSize = 12.sp)
                }
            }
        }
        val warning = card.text("warning")
        if (warning.isNotBlank()) Row(horizontalArrangement = spacedBy(8.dp)) {
            Icon(Icons.Outlined.WarningAmber, null, Modifier.padding(top = 1.dp).size(17.dp), tint = c.onWarning)
            Text(warning, color = c.onWarning, fontSize = 13.sp, lineHeight = 19.sp)
        }
        if (!requiresPhoneSign && card.text("always").isNotBlank()) CheckRow(always, card.text("always")) { always = it }
        if (why != null) AnswerField(why.orEmpty(), "Что сделать иначе") { why = it }
        ButtonRow(9.dp) { share ->
            val canApprove = if (!requiresPhoneSign) {
                !sent
            } else {
                !sent && !signing && verifiedHitl != null && TrustPlatformBridge.supportsHardwareBiometricSigning && enrolled != null
            }
            val approveLabel = if (requiresPhoneSign) {
                if (signing) "Биометрия…" else "Подписать"
            } else {
                when (kind) { "delete" -> "Удалить"; "command" -> "Выполнить"; "edit" -> "Принять"; else -> "Разрешить" }
            }
            DecisionButton(approveLabel, canApprove, share, danger) {
                if (trustChallenge == null) {
                    answer { put("decision", "approve"); put("always", always) }
                } else {
                    val ch = trustChallenge
                    val (payload, localHash) = verifiedHitl ?: return@DecisionButton
                    val device = enrolled ?: return@DecisionButton
                    signing = true
                    signError = null
                    scope.launch {
                        val env = TrustProtocol.UnsignedEnvelope(
                            hostId = ch.text("host_id"),
                            deviceId = device.deviceId,
                            keyId = device.keyId,
                            projectId = ch.text("project_id"),
                            opType = ch.text("op_type").ifBlank { TrustProtocol.OP_HITL_APPROVE },
                            requestId = ch.text("request_id"),
                            payloadHash = localHash,
                            nonce = Base64.getDecoder().decode(ch.text("nonce_b64")),
                            issuedAt = (ch["issued_at_ms"] as? JsonPrimitive)?.longOrNull ?: 0L,
                            expiresAt = (ch["expires_at_ms"] as? JsonPrimitive)?.longOrNull ?: 0L,
                        )
                        TrustPlatformBridge.signEnvelopeWithBiometric(
                            title = card.text("title").ifBlank { "Подтвердить операцию" },
                            subtitle = "${payload.toolId} · ${payload.action}",
                            envelope = env,
                        ).onSuccess { signed ->
                            answer {
                                put("decision", "approve")
                                put("signed_envelope_b64", Base64.getEncoder().encodeToString(signed))
                            }
                        }.onFailure { err ->
                            signError = err.message ?: "Подпись отклонена"
                        }
                        signing = false
                    }
                }
            }
            VetroSecondaryButton("Отклонить", { answer { put("decision", "reject"); put("comment", why.orEmpty()) } }, share, enabled = !sent && !signing, height = 44.dp)
        }
        if (why == null) Text("Отклонить с пояснением", color = c.accentText, fontSize = 13.sp, modifier = Modifier.vetroClickable(CircleShape, hoverColor = c.fillHover) { why = "" }
            .padding(horizontal = 8.dp, vertical = 6.dp))
    }
}

@Composable
private fun AnswerField(value: String, hint: String, onChange: (String) -> Unit) {
    val c = LocalVetroColors.current
    val density = LocalDensity.current
    val place = remember { BringIntoViewRequester() }
    var focused by remember { mutableStateOf(false) }
    val keyboard = WindowInsets.ime.getBottom(density)
    // The message field and the dock lie over the list, so the field in use is lifted above them too.
    LaunchedEffect(focused, keyboard) {
        if (focused) { delay(90); place.bringIntoView(Rect(0f, 0f, 1f, with(density) { 290.dp.toPx() })) }
    }
    Box(Modifier.bringIntoViewRequester(place).onFocusChanged { focused = it.hasFocus }.fillMaxWidth().background(c.field, RoundedCornerShape(16.dp)).padding(horizontal = 14.dp, vertical = 12.dp)) {
        if (value.isEmpty()) Text(hint, color = c.textMuted, fontSize = 15.sp)
        BasicTextField(value, onChange, Modifier.fillMaxWidth().semantics { contentDescription = hint }, maxLines = 5, cursorBrush = SolidColor(c.accentText),
            textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp, lineHeight = 21.sp).inDesign())
    }
}

@Composable
private fun AskForm(card: JsonObject, sent: Boolean, answer: (JsonObjectBuilder.() -> Unit) -> Unit) {
    val c = LocalVetroColors.current
    val questions = remember(card) { (card["questions"] as? JsonArray).orEmpty().filterIsInstance<JsonObject>() }
    val values = remember(card) { mutableStateMapOf<String, JsonElement>() }
    val fork = card["optimistic_fork"] as? JsonObject
    CardShell(Icons.Outlined.Quiz, card.text("title").ifBlank { "Нужно уточнение" }) {
        if (fork != null) {
            val forkStatus = fork.text("status")
            val chosen = fork.text("chosen_option").ifBlank { "A" }
            val rationale = fork.text("rationale")
            val testReport = fork.text("test_report")
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.inset).padding(12.dp),
                verticalArrangement = spacedBy(6.dp),
            ) {
                Text(
                    when (forkStatus) {
                        "fork_ready" -> "Подготовлен изолированный вариант «$chosen»"
                        "interrupted" -> "Незавершённая копия «$chosen» (после перезапуска)"
                        else -> "Пока работаю над вариантом «$chosen» в изолированной копии"
                    },
                    color = c.accentText,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                if (rationale.isNotBlank()) Text(rationale, color = c.textSecondary, fontSize = 12.sp)
                if (testReport.isNotBlank()) Text(testReport, color = c.textPrimary, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                ButtonRow(8.dp) { share ->
                    if (forkStatus == "fork_ready") {
                        VetroPrimaryButton(
                            "Применить $chosen",
                            { answer { put("fork_action", "apply"); put("chosen_option", chosen) } },
                            share,
                            enabled = !sent,
                            lead = false,
                        )
                    }
                    VetroSecondaryButton(
                        "Выбрать другой вариант",
                        { answer { put("fork_action", "switch") } },
                        share,
                        enabled = !sent,
                        height = 36.dp,
                    )
                    VetroSecondaryButton(
                        "Отбросить",
                        { answer { put("fork_action", "discard") } },
                        share,
                        enabled = !sent,
                        height = 36.dp,
                    )
                }
            }
        }
        questions.forEach { q -> Question(q, values[q.text("id")]) { v -> if (v == null) values.remove(q.text("id")) else values[q.text("id")] = v } }
        val filled = questions.count { it.text("id") in values }
        ButtonRow(9.dp) { share ->
            VetroPrimaryButton(if (questions.size > 1 && filled < questions.size) "Ответить · $filled из ${questions.size}" else "Ответить",
                { answer { put("values", JsonObject(values.toMap())) } }, share, enabled = !sent && filled > 0)
            VetroSecondaryButton("Решить за меня", { answer { put("skipped", true) } }, share, enabled = !sent, height = 44.dp)
        }
    }
}

@Composable
private fun Question(q: JsonObject, value: JsonElement?, set: (JsonElement?) -> Unit) {
    val c = LocalVetroColors.current
    val options = remember(q) { (q["options"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull } }
    val kind = q.text("kind")
    Column(verticalArrangement = spacedBy(8.dp)) {
        InlineText(q.text("label"), size = 14f, weight = FontWeight.Medium)
        when (kind) {
            "single" -> {
                val chosen = (value as? JsonPrimitive)?.contentOrNull
                var own by remember(q) { mutableStateOf(false) }
                val rows = options.any { it.length > 26 }
                val pills = @Composable {
                    options.forEach { o -> Choice(o, !own && chosen == o, rows) { own = false; set(if (chosen == o) null else JsonPrimitive(o)) } }
                    Choice("Свой вариант", own, rows) { own = !own; set(null) }
                }
                if (rows) Column(verticalArrangement = spacedBy(6.dp)) { pills() }
                else FlowRow(horizontalArrangement = spacedBy(7.dp), verticalArrangement = spacedBy(7.dp)) { pills() }
                if (own) AnswerField(chosen.orEmpty(), "Ваш ответ") { set(it.takeIf(String::isNotBlank)?.let(::JsonPrimitive)) }
            }
            "multiple" -> {
                val chosen = (value as? JsonArray).orEmpty().mapNotNull { it.jsonPrimitive.contentOrNull }
                Column { options.forEach { o -> CheckRow(o in chosen, o) { on ->
                    val next = options.filter { if (it == o) on else it in chosen }
                    set(next.takeIf { it.isNotEmpty() }?.let { JsonArray(it.map(::JsonPrimitive)) })
                } } }
            }
            "slider" -> {
                val min = (q["min"] as? JsonPrimitive)?.floatOrNull ?: 0f
                val max = ((q["max"] as? JsonPrimitive)?.floatOrNull ?: 100f).coerceAtLeast(min + .001f)
                val step = (q["step"] as? JsonPrimitive)?.floatOrNull ?: if (max - min >= 20) 1f else (max - min) / 20
                fun snap(v: Float) = (min + ((v - min) / step).roundToInt() * step).coerceIn(min, max)
                val now = (value as? JsonPrimitive)?.floatOrNull ?: snap((min + max) / 2)
                val unit = q.text("unit")
                fun show(v: Float) = formatValue(v.toDouble()) + if (unit.isBlank()) "" else " $unit"
                // The middle counts as an answer only after the person has seen it on the card, so it is sent as shown.
                LaunchedEffect(q) { if (value == null) set(JsonPrimitive(now)) }
                Row { Text(show(now), color = c.accentText, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f)); Text("${show(min)} – ${show(max)}", color = c.textMuted, fontSize = 12.sp) }
                ReaderSlider(now, { set(JsonPrimitive(snap(it))) }, min..max, label = q.text("label"))
            }
            else -> AnswerField((value as? JsonPrimitive)?.contentOrNull.orEmpty(), "Ваш ответ") { set(it.takeIf(String::isNotBlank)?.let(::JsonPrimitive)) }
        }
    }
}

@Composable
private fun Choice(text: String, selected: Boolean, wide: Boolean, onClick: () -> Unit) {
    val c = LocalVetroColors.current
    val shape = if (wide) RoundedCornerShape(16.dp) else CircleShape
    val fill by animateColorAsState(if (selected) c.actionFill.orNext { active } else c.inset, MotionTokens.tweenFast(), label = "choice")
    val ink by animateColorAsState(if (selected) c.onActionFill.orNext { ink } else c.textPrimary, MotionTokens.tweenFast(), label = "choiceInk")
    Box((if (wide) Modifier.fillMaxWidth() else Modifier).background(fill, shape).vetroClickable(shape, onClick = onClick, pressedScale = if (wide) .985f else .965f)
        .semantics { this.selected = selected; role = Role.RadioButton }.heightIn(min = 40.dp).padding(horizontal = 15.dp, vertical = 9.dp), contentAlignment = Alignment.CenterStart) {
        Text(text, color = ink, fontSize = 14.sp, lineHeight = 19.sp)
    }
}

@Composable
internal fun ErrorCard(message: String, retry: Boolean) {
    val c = LocalVetroColors.current
    val actions = LocalChatActions.current
    Column(Modifier.fillMaxWidth().cardFill(RoundedCornerShape(18.dp), c.dangerSurface.orNext { pane }).padding(15.dp), verticalArrangement = spacedBy(11.dp)) {
        Row(horizontalArrangement = spacedBy(9.dp)) {
            Icon(Icons.Outlined.ErrorOutline, null, Modifier.padding(top = 1.dp).size(18.dp), tint = c.onDanger.orNext { signal })
            Text(message, color = c.textPrimary, fontSize = 14.sp, lineHeight = 20.sp)
        }
        if (retry) VetroPrimaryButton("Повторить", actions.retry, icon = Icons.Outlined.Refresh, height = 40.dp, lead = false)
    }
}

/** Ready-made next messages under the last answer. */
@Composable
internal fun SuggestChips(options: List<String>) {
    val c = LocalVetroColors.current
    val actions = LocalChatActions.current
    FlowRow(horizontalArrangement = spacedBy(7.dp), verticalArrangement = spacedBy(7.dp)) {
        options.forEach { text ->
            Box(Modifier.background(c.accentSoft, CircleShape).vetroClickable(CircleShape, hoverColor = c.fillHover, pressColor = c.fillPressed) { actions.send(text) }
                .heightIn(min = 38.dp).padding(horizontal = 14.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
                Text(text, color = c.accentText, fontSize = 13.5.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}
