package ai.vetro.ui.screens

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
 * updates, and Vetro Mind 0.2-Alpha info.
 */
@Composable
fun SettingsScreen(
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
    modulesSection: (@Composable () -> Unit)? = null,
    currentLanguage: String = "ru",
    onChangeLanguage: ((String) -> Unit)? = null,
    onOpenQrModal: (() -> Unit)? = null,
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

    Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        LazyColumn(
            modifier = Modifier
                .widthIn(max = 700.dp)
                .fillMaxSize(),
            contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 24.dp, bottom = 104.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            item {
                ScreenTitle(strings.settingsTitle, strings.settingsSubtitle)
            }

            // 1. General: Appearance, Language, Performance & Host
            item {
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

                        // Performance profile segmented control
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text(
                                if (strings.langCode == "en") "Performance profile" else "Профиль производительности",
                                color = colors.textSecondary,
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Medium,
                            )
                            VetroSegmentedControl(
                                items = if (strings.langCode == "en") {
                                    listOf("speed" to "Speed", "balanced" to "Balanced", "quality" to "Quality")
                                } else {
                                    listOf("speed" to "Скорость", "balanced" to "Баланс", "quality" to "Качество")
                                },
                                selected = settings.profile,
                                onSelect = { onUpdateSettings(settings.copy(profile = it)) },
                            )
                        }

                        HorizontalDivider(color = colors.separator)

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
                                title = strings.lanAccessLabel,
                                subtitle = strings.lanAccessDesc,
                                checked = settings.lanRemoteEnabled,
                                onCheckedChange = { onUpdateSettings(settings.copy(lanRemoteEnabled = it)) },
                            )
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
                            Slider(
                                value = settings.vramLimitPercent.toFloat(),
                                onValueChange = { onUpdateSettings(settings.copy(vramLimitPercent = it.toInt())) },
                                valueRange = 30f..95f,
                            )
                        }
                    }
                }
            }

            // 2. Pairing & QR Code
            item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            VetroSectionLabel(strings.sectionPairing)
                            VetroStatusPill(
                                label = if (settings.lanRemoteEnabled) "LAN ON" else "127.0.0.1",
                                color = if (settings.lanRemoteEnabled) colors.onSuccess else colors.textSecondary,
                                backgroundColor = if (settings.lanRemoteEnabled) colors.successSurface else colors.inset,
                                leadingDot = true,
                            )
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            VetroPrimaryButton(
                                text = strings.showQrCodeBtn,
                                icon = Icons.Rounded.QrCode2,
                                onClick = {
                                    onGenerateQr()
                                    onOpenQrModal?.invoke()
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
                                QrCodeCanvas(content = pairingQr.qrUri, size = 126.dp)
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
                                        icon = Icons.Rounded.ContentCopy,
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
                                        TextButton(onClick = { onRevokeClient(cl.id) }) {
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

            // 3. Native Modules & Skills Switchboard
            if (modulesSection != null) {
                item { modulesSection() }
            }

            // 4. API Keys & Vault (expandable)
            item {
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
                                imageVector = if (showAdvanced) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                                contentDescription = null,
                                tint = colors.textSecondary,
                            )
                        }

                        if (showAdvanced) {
                            SecretRow(
                                label = "Hugging Face Access Token",
                                key = "hf_token",
                                value = hfTokenInput,
                                configured = configuredMap["hf_token"]?.configured == true,
                                onValueChange = { hfTokenInput = it },
                                onSave = { onSaveSecret("hf_token", hfTokenInput); hfTokenInput = "" },
                                onDelete = { onDeleteSecret("hf_token") },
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

            // 5. Updates & About Vetro Mind
            item {
                VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        VetroSectionLabel(strings.sectionAbout)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(AppMeta.NAME, color = colors.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                                Text(AppMeta.REPO_URL, color = colors.textMuted, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                            }
                            VetroStatusPill(
                                label = AppMeta.VERSION,
                                color = colors.accentText,
                                backgroundColor = colors.accentSoft,
                            )
                        }

                        if (updates.isNotEmpty()) {
                            HorizontalDivider(color = colors.separator)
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
            OutlinedTextField(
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
                    icon = Icons.Outlined.DeleteOutline,
                    contentDescription = strings.delete,
                    tint = colors.danger,
                    onClick = onDelete,
                )
            }
        }
    }
}
