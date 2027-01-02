package ai.vetro.ui.components

import ai.vetro.ui.theme.VetroStack
import ai.vetro.ui.design.ButtonRow
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.model.TelegramCode
import ai.vetro.model.TelegramStatus
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The bot token in `text`: copied alone, or with the whole answer of @BotFather around it. */
internal fun botTokenIn(text: String?): String? =
    Regex("""(?<![\w:-])\d{6,14}:[A-Za-z0-9_-]{35}(?![\w-])""").findAll(text.orEmpty()).map { it.value }.distinct().singleOrNull()

/**
 * Everything about connecting a device, on the host: the bot the owner makes once, a bot per device confirmed in
 * Telegram, and the one-time code (as a QR, or as text for a computer without a camera).
 */
@Composable
fun TelegramSetupDialog(
    client: VetroHostClient,
    backdrop: VetroBackdropState,
    onLan: () -> Unit,
    onNarration: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    fun t(ru: String, english: String) = if (en) english else ru
    val scope = rememberCoroutineScope()
    val browser = LocalUriHandler.current

    var status by remember { mutableStateOf<TelegramStatus?>(null) }
    var code by remember { mutableStateOf<TelegramCode?>(null) }
    var takenBefore by remember { mutableStateOf(0) }
    var connected by remember { mutableStateOf<String?>(null) }
    var token by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf(false) }
    var nowMs by remember { mutableStateOf(System.currentTimeMillis()) }

    fun issueCode() {
        if (busy) return
        busy = true
        error = null
        takenBefore = status?.devices?.count { !it.free } ?: 0
        scope.launch {
            runCatching { client.telegramCode() }
                .onSuccess { code = it; connected = null; copied = false }
                .onFailure { error = it.message }
            busy = false
        }
    }

    LaunchedEffect(client) {
        var wasFree = false
        while (true) {
            runCatching { client.telegramStatus() }.onSuccess { fresh ->
                status = fresh
                val taken = fresh.devices.filterNot { it.free }
                if (code != null && taken.size > takenBefore) {
                    connected = taken.last().device
                    code = null
                }
                // A free bot has just shown up (on opening, or right after it was created): the code is what the user
                // came for.
                val free = fresh.devices.any { it.free }
                if (free && !wasFree && code == null && connected == null) issueCode()
                wasFree = free
            }
            delay(2_000)
        }
    }
    // The token is copied in Telegram: when the user comes back with it, it is already in its field.
    val clipboard = LocalClipboardManager.current
    val windowFocused = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(windowFocused, status?.configured) {
        if (windowFocused && status?.configured == false && token.isBlank()) {
            botTokenIn(clipboard.getText()?.text)?.let { token = it; error = null }
        }
    }
    fun addDevice() {
        error = null
        scope.launch {
            runCatching { browser.openUri(client.telegramAddDevice()) }.onFailure { error = it.message }
        }
    }
    LaunchedEffect(Unit) {
        while (true) {
            nowMs = System.currentTimeMillis()
            delay(1_000)
        }
    }

    Box(
        Modifier.fillMaxSize().zIndex(VetroStack.Sheet).background(colors.scrim)
            .clickable(remember { MutableInteractionSource() }, indication = null, onClick = onDismiss),
        contentAlignment = Alignment.Center,
    ) {
        val shape = RoundedCornerShape(VetroRadii.CardOuter)
        Column(
            Modifier.widthIn(max = 448.dp).padding(20.dp)
                .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Thick, colors.isDark)
                .clickable(remember { MutableInteractionSource() }, indication = null) {}
                .verticalScroll(rememberScrollState())
                .padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = spacedBy(14.dp),
        ) {
            Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text(
                    t("Подключение устройства", "Connect a device"),
                    color = colors.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold,
                )
                VetroIconAction(icon = MindIcons.Close, contentDescription = t("Закрыть", "Close"), onClick = onDismiss)
            }

            @Composable
            fun note(text: String, list: Boolean = false) = Text(
                text, color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp,
                textAlign = if (list && isNext) TextAlign.Start else TextAlign.Center, modifier = Modifier.fillMaxWidth(),
            )

            val now = status
            val current = code
            when {
                now == null -> note(t("Проверяю настройки…", "Checking the settings…"))
                !now.configured -> {
                    note(t(
                        "Телефон и другие компьютеры связываются с этим ПК через Telegram: из любой сети и без серверов. " +
                            "Настройка нужна один раз, бота этого ПК Telegram разрешает создать только вам:\n" +
                            "1. Откройте @BotFather и отправьте /newbot.\n" +
                            "2. Придумайте имя и скопируйте токен из ответа.\n" +
                            "3. Вернитесь сюда, токен вставится сам. Нажмите «Подключить».\n" +
                            "Для телефона останется одно подтверждение в Telegram.",
                        "Your phone and other computers reach this PC through Telegram, from any network and with no " +
                            "servers. You set it up once; only you may create the bot of this PC:\n" +
                            "1. Open @BotFather and send /newbot.\n" +
                            "2. Pick a name and copy the token from the answer.\n" +
                            "3. Come back: the token fills itself in. Press Connect.\n" +
                            "For the phone, one confirmation in Telegram is left.",
                    ), list = true)
                    VetroSecondaryButton(
                        text = t("Открыть @BotFather", "Open @BotFather"),
                        onClick = { browser.openUri("https://t.me/BotFather?text=%2Fnewbot") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    SpringyOutlinedField(
                        value = token,
                        onValueChange = { token = it.trim(); error = null },
                        modifier = Modifier.fillMaxWidth(),
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        placeholder = { Text(t("Токен бота", "Bot token"), color = colors.textMuted, fontSize = 13.sp) },
                        shape = RoundedCornerShape(VetroRadii.Row),
                    )
                    VetroPrimaryButton(
                        text = if (busy) t("Подключаю…", "Connecting…") else t("Подключить", "Connect"),
                        enabled = !busy && token.isNotBlank(),
                        onClick = {
                            busy = true
                            error = null
                            scope.launch {
                                runCatching { client.telegramSetHost(token); client.telegramStatus() }
                                    .onSuccess {
                                        status = it
                                        token = ""
                                        // All that is left is one button in Telegram, so its window opens by itself.
                                        if (it.devices.none { device -> device.free }) addDevice()
                                    }
                                    .onFailure { error = it.message }
                                busy = false
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                connected != null -> {
                    note(t("Подключено: $connected", "Connected: $connected"))
                    VetroSecondaryButton(
                        text = t("Подключить ещё устройство", "Connect another device"),
                        onClick = { connected = null; if (now.devices.any { it.free }) issueCode() },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                current != null && current.expiresAtMs > nowMs -> {
                    note(t(
                        "Отсканируйте код телефоном. Если этот ПК открыт на самом телефоне, сделайте снимок экрана и откройте его " +
                            "в сканере. На компьютере без камеры скопируйте код и вставьте его там.",
                        "Scan the code with your phone. If you see this PC on the phone itself, take a screenshot and open it in the " +
                            "scanner. On a computer without a camera, copy the code and paste it there.",
                    ))
                    QrCodeCanvas(content = current.code, size = 280.dp)
                    val left = (current.expiresAtMs - nowMs) / 1000
                    note(t("Код одноразовый, действует ещё ", "One-time code, valid for ") + "%d:%02d".format(left / 60, left % 60))
                    VetroPrimaryButton(
                        text = if (copied) t("Скопировано", "Copied") else t("Скопировать код", "Copy the code"),
                        onClick = { copyToClipboard(current.code); copied = true },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                now.devices.any { it.free } -> VetroPrimaryButton(
                    text = if (busy) t("Готовлю код…", "Preparing the code…") else t("Показать новый код", "Show a new code"),
                    enabled = !busy,
                    onClick = { issueCode() },
                    modifier = Modifier.fillMaxWidth(),
                )
                else -> {
                    note(t(
                        "Нет свободного бота для нового устройства. Нажмите «Добавить устройство» и подтвердите создание " +
                            "в Telegram. Имя бота не меняйте.",
                        "There is no free bot for a new device. Press Add device and confirm in Telegram. " +
                            "Do not change the bot's username.",
                    ))
                    VetroPrimaryButton(
                        text = t("Добавить устройство", "Add device"),
                        onClick = { addDevice() },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }

            val problem = error ?: now?.error?.takeIf { it.isNotBlank() }
            if (problem != null) {
                Text(problem, color = colors.onWarning, fontSize = 12.sp, textAlign = TextAlign.Center)
            }

            ButtonRow(8.dp, equal = false) { share ->
                VetroSecondaryButton(text = t("По локальной сети", "Local network"), onClick = onLan, modifier = share)
                if (onNarration != null) {
                    VetroSecondaryButton(text = t("Озвучка книг", "Book narration"), onClick = onNarration, modifier = share)
                }
            }
        }
    }
}
