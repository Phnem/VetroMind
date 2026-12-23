package ai.vetro.ui.screens

import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.components.MindIcons
import ai.vetro.AppMeta
import ai.vetro.copyToClipboard
import ai.vetro.isInferenceHostSupported
import ai.vetro.model.*
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Vetro Fixik–styled Settings screen:
 * Centered 680dp editorial column with grouped Vetro cards, live EN/RU & Dark/Light segmented controls,
 * real scannable QR pairing preview + modal trigger, native modules switchboard, OS Keychain secrets,
 * updates, and Vetro Mind info.
 */
@Composable
fun SettingsScreen(
    page: Int,
    onPage: (Int) -> Unit,
    settings: AppSettings,
    secretStatuses: List<SecretStatus>,
    pairingQr: PairingQrPayload?,
    pairedClients: List<PairedClientRecord>,
    networkDiagnostics: NetworkDiagnosticsReport?,
    updates: List<ComponentUpdateStatus>,
    onUpdateSettings: (AppSettings) -> Unit,
    onSaveSecret: (key: String, value: String) -> Unit,
    onDeleteSecret: (key: String) -> Unit,
    onGenerateQr: () -> Unit,
    onRevokeClient: (id: String) -> Unit,
    onResetRole: () -> Unit,
    currentChatModel: Pair<String, String>? = null,
    localMcpSection: (@Composable () -> Unit)? = null,
    agentSection: (@Composable () -> Unit)? = null,
    trustSection: (@Composable () -> Unit)? = null,
    providerSection: (@Composable () -> Unit)? = null,
    modulesSection: (@Composable () -> Unit)? = null,
    currentLanguage: String = "ru",
    onChangeLanguage: ((String) -> Unit)? = null,
    onOpenQrModal: (() -> Unit)? = null,
    usbConnection: Boolean = false,
    cloudflare: CloudflareStatus? = null,
    onOpenCloudflare: (() -> Unit)? = null,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    var showAdvanced by remember { mutableStateOf(false) }

    var hfTokenInput by remember { mutableStateOf("") }
    var tpuToken by remember { mutableStateOf("") }
    var colabToken by remember { mutableStateOf("") }
    var vastKeyInput by remember { mutableStateOf("") }
    var runpodKeyInput by remember { mutableStateOf("") }

    val configuredMap = secretStatuses.associateBy { it.key }

    val group = page
    val setGroup = onPage
    val en = strings.langCode == "en"
    val names = listOf(strings.settingsTitle, if (en) "Appearance & language" else "Оформление и язык",
        if (en) "Host & memory" else "Хост и память",
        if (en) "Connections & QR" else "Подключения и QR",
        if (en) "Modules & voice" else "Модули и голос",
        if (en) "Access keys" else "Ключи доступа",
        if (en) "About & updates" else "О приложении и обновления",
        if (en) "Agents & API key" else "Агенты и ключ API")
    val icons = listOf(MindIcons.Tune, Icons.Outlined.Palette, MindIcons.System, MindIcons.Scan, MindIcons.Spark, Icons.Outlined.Key, MindIcons.Info, Icons.Outlined.SmartToy)
    // The subpage that is open, or was: it has to stay drawn while it slides away.
    var sub by remember { mutableStateOf(group.takeIf { it != 0 } ?: 1) }
    if (group != 0) sub = group
    val pageContent: @Composable (Int) -> Unit = { index ->
            ai.vetro.ui.theme.VetroAtmosphericCanvas {
            Box(Modifier.fillMaxSize().safeDrawingPadding(), contentAlignment = Alignment.TopCenter) {
            LazyColumn(
                modifier = Modifier.widthIn(max = 700.dp).fillMaxSize(),
                contentPadding = PaddingValues(start = 18.dp, end = 18.dp, top = 22.dp, bottom = 112.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
            item {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    if (index != 0) Orb(MindIcons.Left, if (en) "Back" else "Назад", size = 44) { setGroup(0) }
                    Text(names[index], color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 25.sp)
                }
            }
            if (index == 0) {
                listOf(
                    (if (en) "General" else "Основные") to listOf(1, 2, 3),
                    (if (en) "Integrations" else "Интеграции") to listOfNotNull(4.takeIf { modulesSection != null }, 5, 7.takeIf { agentSection != null }),
                    "Vetro Mind" to listOf(6)
                ).forEach { (heading, pages) ->
                    item {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            VetroSectionLabel(heading, Modifier.padding(start = 16.dp, top = 6.dp))
                            VetroSurfaceCard(contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
                                Column {
                                    pages.forEachIndexed { i, page ->
                                        if (i != 0) HorizontalDivider(Modifier.padding(start = 54.dp), color = colors.separator)
                                        Row(Modifier.fillMaxWidth().heightIn(min = 60.dp)
                                            .vetroClickable(shape = RoundedCornerShape(28.dp), onClick = { setGroup(page) })
                                            .padding(horizontal = 13.dp), verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                                            Icon(icons[page], null, Modifier.size(22.dp), tint = colors.textPrimary)
                                            Text(names[page], Modifier.weight(1f), color = colors.textPrimary, fontSize = 15.sp)
                                            if (page == 3 && usbConnection) Text("USB", fontSize = 12.sp, color = colors.onSuccess)
                                            Icon(MindIcons.Right, null, Modifier.size(16.dp), tint = colors.textMuted)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 1. General: Appearance, Language, Performance & Host
            if (index == 1) item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        VetroSectionLabel(strings.sectionGeneral)

                        // Theme segmented control
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text(strings.appearanceLabel, color = colors.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                            VetroSegmentedControl(
                                items = listOf(true to strings.themeDark, false to strings.themeLight),
                                selected = settings.darkTheme,
                                onSelect = { onUpdateSettings(settings.copy(darkTheme = it)) },
                            )
                        }

                        // Language segmented control
                        if (onChangeLanguage != null) {
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text(strings.languageLabel, color = colors.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                VetroSegmentedControl(
                                    items = listOf("en" to "English", "ru" to "Русский"),
                                    selected = currentLanguage,
                                    onSelect = onChangeLanguage,
                                )
                            }
                        }

                    }
                }
            }
            if (index == 2) item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {

                        VetroSwitchRow(
                            title = strings.dndLabel,
                            subtitle = strings.dndDesc,
                            checked = settings.doNotDisturb,
                            onCheckedChange = { onUpdateSettings(settings.copy(doNotDisturb = it)) },
                        )

                        if (isInferenceHostSupported()) {
                            VetroSwitchRow(
                                title = strings.hostAutoStartLabel,
                                subtitle = strings.hostAutoStartDesc,
                                checked = settings.autoStartHost,
                                onCheckedChange = { onUpdateSettings(settings.copy(autoStartHost = it)) },
                            )
                            VetroSwitchRow(
                                title = if (strings.langCode == "en") "Update local engines" else "Обновлять локальные движки",
                                subtitle = if (strings.langCode == "en") "Check llama.cpp and Whisper releases while idle"
                                    else "Проверять новые версии llama.cpp и Whisper во время простоя",
                                checked = settings.autoUpdateEngines,
                                onCheckedChange = { onUpdateSettings(settings.copy(autoUpdateEngines = it)) },
                            )
                            VetroSwitchRow(
                                title = strings.lanAccessLabel,
                                subtitle = strings.lanAccessDesc,
                                checked = settings.lanRemoteEnabled,
                                onCheckedChange = { onUpdateSettings(settings.copy(lanRemoteEnabled = it)) },
                            )
                        }

                        val en = strings.langCode == "en"
                        VetroSwitchRow(
                            title = if (en) "Let the agent free context" else "Разрешить агенту освобождать контекст",
                            subtitle = if (en) "The agent can replace tool results with notes. Turn off for models that lose details."
                                else "Агент может заменять результаты инструментов заметками. Отключите, если модель теряет детали.",
                            checked = settings.agentForgetEnabled,
                            onCheckedChange = { onUpdateSettings(settings.copy(agentForgetEnabled = it)) },
                        )
                        if (settings.agentForgetEnabled && currentChatModel != null) {
                            val (modelId, name) = currentChatModel
                            val excluded = settings.agentForgetExcludedModels
                            VetroSwitchRow(
                                title = if (en) "Allow for this model" else "Разрешить для текущей модели",
                                subtitle = name,
                                checked = modelId !in excluded,
                                onCheckedChange = { enabled ->
                                    onUpdateSettings(settings.copy(agentForgetExcludedModels =
                                        if (enabled) excluded - modelId else (excluded + modelId).distinct()))
                                },
                            )
                        }
                        VetroSwitchRow(
                            title = if (en) "Compact context automatically" else "Автосжатие контекста",
                            subtitle = if (en) "A nearly full chat is summarised, so long tasks can go on" else "Почти заполненный чат сжимается в краткое изложение, и длинная задача продолжается",
                            checked = settings.autoCompactEnabled,
                            onCheckedChange = { onUpdateSettings(settings.copy(autoCompactEnabled = it)) },
                        )
                        if (settings.autoCompactEnabled) Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(if (en) "Compact when filled to" else "Сжимать при заполнении", color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text("${settings.autoCompactPercent}%", color = colors.accentText, fontWeight = FontWeight.SemiBold, fontSize = 13.sp, style = TextStyle(fontFeatureSettings = "tnum"))
                            }
                            ReaderSlider(label = if (en) "Compact at" else "Порог сжатия", value = settings.autoCompactPercent.toFloat(),
                                onValueChange = { onUpdateSettings(settings.copy(autoCompactPercent = it.toInt() / 5 * 5)) }, valueRange = 50f..95f)
                        }

                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                Text(
                                    if (strings.langCode == "en") "VRAM budget target" else "Ориентир лимита VRAM",
                                    color = colors.textPrimary,
                                    fontSize = 13.sp,
                                    fontWeight = FontWeight.Medium,
                                )
                                Text(
                                    "${settings.vramLimitPercent}%",
                                    color = colors.accentText,
                                    fontWeight = FontWeight.SemiBold,
                                    fontSize = 13.sp,
                                    style = TextStyle(fontFeatureSettings = "tnum"),
                                )
                            }
                            ReaderSlider(label = "VRAM",
                                value = settings.vramLimitPercent.toFloat(),
                                onValueChange = { onUpdateSettings(settings.copy(vramLimitPercent = it.toInt())) },
                                valueRange = 30f..95f,
                            )
                        }
                    }
                }
            }

            // 2. Pairing & QR Code
            if (index == 3) item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            VetroSectionLabel(strings.sectionPairing)
                            VetroStatusPill(
                                label = if (usbConnection) "USB" else if (settings.lanRemoteEnabled) "LAN ON" else "127.0.0.1",
                                color = if (settings.lanRemoteEnabled) colors.onSuccess else colors.textSecondary,
                                backgroundColor = if (settings.lanRemoteEnabled) colors.successSurface else colors.inset,
                                leadingDot = true,
                            )
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            if (isInferenceHostSupported()) VetroPrimaryButton(
                                text = strings.showQrCodeBtn,
                                icon = MindIcons.Scan,
                                onClick = {
                                    if (onOpenQrModal == null) onGenerateQr() else onOpenQrModal()
                                },
                                modifier = Modifier.weight(1f),
                            )
                            VetroSecondaryButton(
                                text = strings.changeRoleOrHost,
                                icon = Icons.Rounded.SwapHoriz,
                                onClick = onResetRole,
                            )
                        }

                        if (pairingQr != null) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(VetroRadii.CardInner))
                                    .background(colors.inset)
                                    .border(hairline, colors.rim, RoundedCornerShape(VetroRadii.CardInner))
                                    .padding(14.dp),
                                horizontalArrangement = Arrangement.spacedBy(16.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                QrCodeCanvas(content = pairingQr.qrUri, size = 240.dp)
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    Text(
                                        pairingQr.hostName,
                                        color = colors.textPrimary,
                                        fontSize = 14.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                    Text(
                                        pairingQr.lanUrl,
                                        color = colors.accentText,
                                        fontSize = 12.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                    Text(
                                        "${strings.qrFingerprint}: ${pairingQr.hostPubkeyFingerprint.take(14)}…",
                                        color = colors.textMuted,
                                        fontSize = 11.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                    VetroSecondaryButton(
                                        text = strings.qrCopyUri,
                                        icon = MindIcons.Copy,
                                        height = 32.dp,
                                        onClick = { copyToClipboard(pairingQr.qrUri) },
                                    )
                                }
                            }
                        }

                        HorizontalDivider(color = colors.separator)

                        Text(
                            "${strings.pairedClientsTitle} (${pairedClients.count { !it.revoked }})",
                            color = colors.textPrimary,
                            fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        if (pairedClients.isEmpty()) {
                            Text(strings.noPairedClients, color = colors.textMuted, fontSize = 12.sp)
                        } else {
                            pairedClients.forEach { cl ->
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clip(RoundedCornerShape(VetroRadii.Row))
                                        .background(colors.inset)
                                        .padding(horizontal = 12.dp, vertical = 10.dp),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Text(
                                            "${cl.appName} · ${cl.deviceName}",
                                            color = colors.textPrimary,
                                            fontSize = 13.sp,
                                            fontWeight = FontWeight.Medium,
                                        )
                                        Text(
                                            cl.scopes.joinToString(", "),
                                            color = colors.textMuted,
                                            fontSize = 11.sp,
                                        )
                                    }
                                    if (!cl.revoked) {
                                        MotionTextButton(onClick = { onRevokeClient(cl.id) }) {
                                            Text(strings.revokeBtn, color = colors.danger, fontSize = 12.sp)
                                        }
                                    }
                                }
                            }
                        }

                        if (networkDiagnostics != null) {
                            HorizontalDivider(color = colors.separator)
                            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                networkDiagnostics.items.forEach { item ->
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.SpaceBetween,
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Text(item.label, color = colors.textSecondary, fontSize = 12.sp)
                                        Text(
                                            item.detail,
                                            color = colors.textMuted,
                                            fontSize = 11.sp,
                                            fontFamily = FontFamily.Monospace,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if (index == 3 && trustSection != null) {
                item { trustSection() }
            }

            // 3. Native Modules & Skills Switchboard
            if (index == 4 && modulesSection != null) {
                item { modulesSection() }
            }

            // Cloudflare relay (own account): media fallback when the phone is off the home network
            if (index == 5 && providerSection != null) item { providerSection() }
            if (index == 5 && localMcpSection != null) item { localMcpSection() }
            if (index == 7 && agentSection != null) item { agentSection() }
            if (index == 5 && onOpenCloudflare != null) item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            VetroSectionLabel("Cloudflare")
                            VetroStatusPill(
                                label = if (cloudflare?.connected == true) (if (en) "Connected" else "Подключён") else (if (en) "Not set" else "Не задан"),
                                color = if (cloudflare?.connected == true) colors.onSuccess else colors.textMuted,
                                backgroundColor = if (cloudflare?.connected == true) colors.successSurface else colors.inset,
                            )
                        }
                        Text(
                            if (cloudflare?.connected == true) cloudflare.url
                            else if (en) "A free relay in your own Cloudflare account for photos and files outside your home network."
                            else "Бесплатный relay в вашем аккаунте Cloudflare для фото и файлов вне домашней сети.",
                            color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp,
                        )
                        VetroSecondaryButton(
                            if (cloudflare?.connected == true) (if (en) "Manage" else "Управление") else (if (en) "Connect Cloudflare" else "Подключить Cloudflare"),
                            onOpenCloudflare, Modifier.fillMaxWidth(), height = 44.dp,
                        )
                    }
                }
            }

            // 4. API Keys & Vault (expandable)
            if (index == 5) item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(VetroRadii.Row))
                                .vetroClickable(
                                    shape = RoundedCornerShape(VetroRadii.Row),
                                    hoverColor = colors.fillHover,
                                    pressColor = colors.fillPressed,
                                    onClick = { showAdvanced = !showAdvanced },
                                )
                                .padding(vertical = 4.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            VetroSectionLabel(strings.sectionSecrets)
                            Icon(
                                imageVector = if (showAdvanced) MindIcons.Up else MindIcons.Down,
                                contentDescription = null,
                                tint = colors.textSecondary,
                            )
                        }

                        androidx.compose.animation.AnimatedVisibility(
                            visible = showAdvanced,
                            enter = androidx.compose.animation.expandVertically(ai.vetro.ui.motion.MotionTokens.springSurface()),
                            exit = androidx.compose.animation.shrinkVertically(ai.vetro.ui.motion.MotionTokens.springExit()),
                        ) {
                            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            SecretRow(
                                label = "Hugging Face Access Token",
                                key = "hf_access_token",
                                value = hfTokenInput,
                                configured = configuredMap["hf_access_token"]?.configured == true,
                                onValueChange = { hfTokenInput = it },
                                onSave = { onSaveSecret("hf_access_token", hfTokenInput); hfTokenInput = "" },
                                onDelete = { onDeleteSecret("hf_access_token") },
                            )
                            SecretRow(
                                label = "Vast.ai API Key",
                                key = "vast_api_key",
                                value = vastKeyInput,
                                configured = configuredMap["vast_api_key"]?.configured == true,
                                onValueChange = { vastKeyInput = it },
                                onSave = { onSaveSecret("vast_api_key", vastKeyInput); vastKeyInput = "" },
                                onDelete = { onDeleteSecret("vast_api_key") },
                            )
                            SecretRow(
                                label = "Runpod API Key",
                                key = "runpod_api_key",
                                value = runpodKeyInput,
                                configured = configuredMap["runpod_api_key"]?.configured == true,
                                onValueChange = { runpodKeyInput = it },
                                onSave = { onSaveSecret("runpod_api_key", runpodKeyInput); runpodKeyInput = "" },
                                onDelete = { onDeleteSecret("runpod_api_key") },
                            )
                            SecretRow(
                                label = "Google Cloud TPU Token",
                                key = "gcp_tpu_token",
                                value = tpuToken,
                                configured = configuredMap["gcp_tpu_token"]?.configured == true,
                                onValueChange = { tpuToken = it },
                                onSave = { onSaveSecret("gcp_tpu_token", tpuToken); tpuToken = "" },
                                onDelete = { onDeleteSecret("gcp_tpu_token") },
                            )
                            SecretRow(
                                label = "Google Colab OAuth Token",
                                key = "colab_oauth_token",
                                value = colabToken,
                                configured = configuredMap["colab_oauth_token"]?.configured == true,
                                onValueChange = { colabToken = it },
                                onSave = { onSaveSecret("colab_oauth_token", colabToken); colabToken = "" },
                                onDelete = { onDeleteSecret("colab_oauth_token") },
                            )
                            }
                        }
                    }
                }
            }

            // 5. GitHub Auto-Update & Engine Updates
            if (index == 6) item {
                AppUpdateSettingsCard()
            }
            if (index == 6 && updates.isNotEmpty()) {
                item {
                    VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            VetroSectionLabel(strings.sectionUpdates)
                            updates.forEach { u ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(u.displayName, color = colors.textSecondary, fontSize = 12.sp)
                                    Text(
                                        u.currentVersion,
                                        color = colors.textPrimary,
                                        fontSize = 12.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                }
                            }
                        }
                    }
                }
            }
            }
                }
            }
        }
    ai.vetro.PageSlide(open = group != 0, close = { setGroup(0) },
        base = { pageContent(0) }, page = { key(sub) { pageContent(sub) } })
    }


@Composable
private fun SecretRow(
    label: String,
    key: String,
    value: String,
    configured: Boolean,
    onValueChange: (String) -> Unit,
    onSave: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            VetroStatusPill(
                label = if (configured) (if (strings.langCode == "en") "Saved" else "Сохранён") else (if (strings.langCode == "en") "Not set" else "Не задан"),
                color = if (configured) colors.onSuccess else colors.textMuted,
                backgroundColor = if (configured) colors.successSurface else colors.inset,
            )
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ai.vetro.ui.components.SpringyOutlinedField(
                value = value,
                onValueChange = onValueChange,
                modifier = Modifier.weight(1f),
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                placeholder = { Text(key, fontSize = 12.sp, color = colors.textMuted) },
                shape = RoundedCornerShape(VetroRadii.Control),
            )
            VetroPrimaryButton(
                text = strings.save,
                enabled = value.isNotBlank(),
                onClick = onSave,
                height = 40.dp,
            )
            if (configured) {
                VetroIconAction(
                    icon = MindIcons.Trash,
                    contentDescription = strings.delete,
                    tint = colors.danger,
                    onClick = onDelete,
                )
            }
        }
    }
}
