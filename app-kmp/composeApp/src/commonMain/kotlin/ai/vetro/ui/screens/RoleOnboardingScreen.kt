package ai.vetro.ui.screens

import ai.vetro.ui.components.MindIcons
import ai.vetro.AppMeta
import ai.vetro.startVetroTunnel
import ai.vetro.isInferenceHostSupported
import ai.vetro.model.HardwareSnapshot
import ai.vetro.net.VetroHostClient
import ai.vetro.qr.QrScannerOverlay
import ai.vetro.qr.deviceDisplayName
import ai.vetro.qr.generateClientPublicKeyB64
import ai.vetro.qr.isLiveCameraQrSupported
import ai.vetro.qr.parsePairingInput
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.components.VetroStatusPill
import ai.vetro.ui.components.VetroSwitchRow
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroRadii
import ai.vetro.validHostAddress
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Devices
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * Role & Host Setup Onboarding (Vetro Fixik glass aesthetic + real QR code scanner).
 */
@Composable
fun RoleOnboardingScreen(
    hardware: HardwareSnapshot?,
    currentHostUrl: String,
    onSelectInferenceHost: (autoStart: Boolean) -> Unit,
    onConnectRemoteClient: (hostUrl: String, token: String, tunnel: String) -> Unit,
    onChangeLanguage: (() -> Unit)? = null,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val backdrop = rememberVetroBackdrop()
    val scope = rememberCoroutineScope()
    val canBeHost = isInferenceHostSupported()

    var autoStart by remember { mutableStateOf(true) }
    var hostUrlInput by remember { mutableStateOf(currentHostUrl) }
    var showQrScanner by remember { mutableStateOf(false) }
    var pairingBusy by remember { mutableStateOf(false) }
    var statusError by remember { mutableStateOf<String?>(null) }
    var statusSuccess by remember { mutableStateOf<String?>(null) }

    fun handleScannedQr(raw: String) {
        showQrScanner = false
        val parsed = parsePairingInput(raw)
        if (parsed == null) {
            statusError = strings.qrInvalidCode
            return
        }
        hostUrlInput = parsed.lanUrl
        statusError = null

        if (parsed.oneTimeToken.isBlank()) {
            onConnectRemoteClient(parsed.lanUrl, "", parsed.tunnelJson)
            return
        }

        pairingBusy = true
        scope.launch {
            val tunnelPort = parsed.tunnelJson.takeIf { it.isNotBlank() }?.let(::startVetroTunnel)?.takeIf { it > 0 }
            val tempClient = VetroHostClient(if (tunnelPort != null) "http://127.0.0.1:$tunnelPort" else parsed.lanUrl)
            val result = runCatching {
                tempClient.completePairing(
                    oneTimeToken = parsed.oneTimeToken,
                    appName = AppMeta.NAME,
                    deviceName = deviceDisplayName(),
                    publicKeyB64 = generateClientPublicKeyB64(),
                )
            }
            tempClient.close()
            pairingBusy = false
            result.onSuccess {
                statusSuccess = strings.pairingSuccess
                onConnectRemoteClient(parsed.lanUrl, it.accessToken.orEmpty(), parsed.tunnelJson)
            }.onFailure { err ->
                // Even if token was already used or host runs without pairing token, allow user to see exact error
                statusError = "${strings.pairingFailed}: ${err.message ?: parsed.lanUrl}"
            }
        }
    }

    VetroAtmosphericCanvas {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .vetroBackdropSource(backdrop)
                .systemBarsPadding(),
        )

        Box(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding(),
        ) {
            // Top-right language switcher pill
            if (onChangeLanguage != null) {
                val pillShape = RoundedCornerShape(VetroRadii.Pill)
                Row(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(16.dp)
                        .vetroFrostedGlass(backdrop, pillShape, GlassSurfaceKind.Dock, colors.isDark)
                        .vetroClickable(
                            shape = pillShape,
                            hoverColor = colors.fillHover,
                            pressColor = colors.fillPressed,
                            onClick = onChangeLanguage,
                        )
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.Language, null, tint = colors.accentText, modifier = Modifier.size(16.dp))
                    Text(
                        text = strings.langCode.uppercase(),
                        color = colors.textPrimary,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }

            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .widthIn(max = if (canBeHost) 860.dp else 460.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 20.dp, vertical = 48.dp),
                verticalArrangement = Arrangement.spacedBy(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                // Brand header
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(48.dp)
                            .clip(RoundedCornerShape(15.dp))
                            .background(colors.accent),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(MindIcons.Spark, null, tint = Color.White, modifier = Modifier.size(24.dp))
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = AppMeta.NAME,
                                color = colors.textPrimary,
                                fontSize = 24.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            VetroStatusPill(
                                label = AppMeta.VERSION,
                                color = colors.accentText,
                                backgroundColor = colors.accentSoft,
                            )
                        }
                        Text(
                            text = strings.roleSectionTitle,
                            color = colors.textSecondary,
                            fontSize = 13.sp,
                        )
                    }
                }

                // Role cards
                BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
                    val sideBySide = canBeHost && maxWidth >= 720.dp
                    if (sideBySide) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(16.dp),
                            verticalAlignment = Alignment.Top,
                        ) {
                            InferenceHostCard(
                                modifier = Modifier.weight(1f),
                                backdrop = backdrop,
                                hardware = hardware,
                                autoStart = autoStart,
                                onAutoStartChange = { autoStart = it },
                                onSelect = { onSelectInferenceHost(autoStart) },
                            )
                            RemoteClientCard(
                                modifier = Modifier.weight(1f),
                                backdrop = backdrop,
                                canBeHost = canBeHost,
                                hostUrlInput = hostUrlInput,
                                onHostUrlChange = { hostUrlInput = it; statusError = null },
                                pairingBusy = pairingBusy,
                                statusError = statusError,
                                statusSuccess = statusSuccess,
                                onOpenQrScanner = { showQrScanner = true },
                                onConnectManual = {
                                    val clean = hostUrlInput.trim().trimEnd('/')
                                    if (validHostAddress(clean)) {
                                        statusError = null
                                        onConnectRemoteClient(clean, "", "")
                                    } else {
                                        statusError = strings.invalidAddressError
                                    }
                                },
                            )
                        }
                    } else {
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(16.dp),
                        ) {
                            if (canBeHost) {
                                InferenceHostCard(
                                    modifier = Modifier.fillMaxWidth(),
                                    backdrop = backdrop,
                                    hardware = hardware,
                                    autoStart = autoStart,
                                    onAutoStartChange = { autoStart = it },
                                    onSelect = { onSelectInferenceHost(autoStart) },
                                )
                            }
                            RemoteClientCard(
                                modifier = Modifier.fillMaxWidth(),
                                backdrop = backdrop,
                                canBeHost = canBeHost,
                                hostUrlInput = hostUrlInput,
                                onHostUrlChange = { hostUrlInput = it; statusError = null },
                                pairingBusy = pairingBusy,
                                statusError = statusError,
                                statusSuccess = statusSuccess,
                                onOpenQrScanner = { showQrScanner = true },
                                onConnectManual = {
                                    val clean = hostUrlInput.trim().trimEnd('/')
                                    if (validHostAddress(clean)) {
                                        statusError = null
                                        onConnectRemoteClient(clean, "", "")
                                    } else {
                                        statusError = strings.invalidAddressError
                                    }
                                },
                            )
                        }
                    }
                }
            }
        }

        if (showQrScanner) {
            QrScannerOverlay(
                onScanned = ::handleScannedQr,
                onDismiss = { showQrScanner = false },
            )
        }
    }
}

@Composable
private fun InferenceHostCard(
    modifier: Modifier,
    backdrop: ai.vetro.ui.glass.VetroBackdropState,
    hardware: HardwareSnapshot?,
    autoStart: Boolean,
    onAutoStartChange: (Boolean) -> Unit,
    onSelect: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val shape = RoundedCornerShape(VetroRadii.CardOuter)

    Column(
        modifier = modifier
            .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Thick, colors.isDark)
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(MindIcons.Host, null, tint = colors.accentText, modifier = Modifier.size(22.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(strings.roleHostTitle, color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Text(strings.localTag, color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }

        Text(
            text = strings.roleHostSubtitle,
            color = colors.textSecondary,
            fontSize = 13.sp,
            lineHeight = 19.sp,
        )

        if (hardware != null) {
            val gpuLine = hardware.gpus.firstOrNull()?.let { "${it.name} (${it.vramTotalMb / 1024} GB)" } ?: "CPU"
            VetroStatusPill(
                label = "${hardware.ramTotalMb / 1024} GB RAM · $gpuLine",
                color = colors.onSuccess,
                backgroundColor = colors.successSurface,
                leadingDot = true,
            )
        }

        VetroSwitchRow(
            title = strings.roleHostAutoStart,
            checked = autoStart,
            onCheckedChange = onAutoStartChange,
        )

        VetroPrimaryButton(
            text = strings.roleHostAction,
            icon = MindIcons.Host,
            onClick = onSelect,
            modifier = Modifier.fillMaxWidth(),
            height = 44.dp,
        )
    }
}

@Composable
private fun RemoteClientCard(
    modifier: Modifier,
    backdrop: ai.vetro.ui.glass.VetroBackdropState,
    canBeHost: Boolean,
    hostUrlInput: String,
    onHostUrlChange: (String) -> Unit,
    pairingBusy: Boolean,
    statusError: String?,
    statusSuccess: String?,
    onOpenQrScanner: () -> Unit,
    onConnectManual: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val strings = vetroStrings()
    val shape = RoundedCornerShape(VetroRadii.CardOuter)

    Column(
        modifier = modifier
            .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Thick, colors.isDark)
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(colors.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Devices, null, tint = colors.accentText, modifier = Modifier.size(22.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(strings.roleRemoteTitle, color = colors.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                Text(strings.remoteTag, color = colors.accentText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }

        Text(
            text = if (canBeHost) strings.roleRemoteSubtitle else strings.androidRemoteNote,
            color = colors.textSecondary,
            fontSize = 13.sp,
            lineHeight = 19.sp,
        )

        // Hero QR Scan CTA
        if (isLiveCameraQrSupported) {
            VetroPrimaryButton(
                text = strings.scanQrAction,
                icon = MindIcons.Scan,
                enabled = !pairingBusy,
                onClick = onOpenQrScanner,
                modifier = Modifier.fillMaxWidth(),
                height = 46.dp,
            )
        } else {
            VetroSecondaryButton(
                text = strings.scanQrAction,
                icon = MindIcons.Scan,
                enabled = !pairingBusy,
                onClick = onOpenQrScanner,
                modifier = Modifier.fillMaxWidth(),
                height = 42.dp,
            )
        }

        if (pairingBusy) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp, color = colors.accentText)
                Text(strings.pairingInProgress, color = colors.textSecondary, fontSize = 12.sp)
            }
        }

        HorizontalDivider(color = colors.separator)

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(strings.manualAddressLabel, color = colors.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            ai.vetro.ui.components.SpringyOutlinedField(
                value = hostUrlInput,
                onValueChange = onHostUrlChange,
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                placeholder = { Text(strings.manualAddressHint, color = colors.textMuted, fontSize = 13.sp) },
                leadingIcon = { Icon(Icons.Rounded.Link, null, tint = colors.textMuted, modifier = Modifier.size(18.dp)) },
                shape = RoundedCornerShape(VetroRadii.Row),
            )
        }

        if (statusError != null) {
            Text(statusError, color = colors.danger, fontSize = 12.sp, lineHeight = 16.sp)
        }
        if (statusSuccess != null) {
            Text(statusSuccess, color = colors.onSuccess, fontSize = 12.sp)
        }

        VetroSecondaryButton(
            text = strings.connect,
            enabled = hostUrlInput.isNotBlank() && !pairingBusy,
            onClick = onConnectManual,
            modifier = Modifier.fillMaxWidth(),
            height = 40.dp,
        )
    }
}
