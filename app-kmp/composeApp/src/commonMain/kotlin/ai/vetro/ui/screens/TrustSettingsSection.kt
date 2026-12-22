package ai.vetro.ui.screens

import ai.vetro.copyToClipboard
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.trust.TrustPlatformBridge
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.Base64
import kotlinx.coroutines.launch

/**
 * Stage 8 Settings section: Protected Mode & Hardware-Attested Phone Enrollment.
 * - On the local host: generates single-use enrollment codes, lists enrolled devices,
 *   revokes lost phones with explicit local confirmation, and allows explicit host-local disable.
 * - On Android: accepts the host's single-use enrollment code, calls `TrustPlatformBridge.enrollHardwareKey`
 *   with a fresh attestation challenge, and registers the hardware-attested key on the host.
 */
@Composable
fun TrustSettingsSection(
    client: VetroHostClient,
    isLocalHost: Boolean,
    onToast: (String) -> Unit,
) {
    val colors = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    val scope = rememberCoroutineScope()

    var status by remember { mutableStateOf<TrustStatus?>(null) }
    var devices by remember { mutableStateOf<List<TrustDeviceRecord>>(emptyList()) }
    var enrollmentCode by remember { mutableStateOf<TrustEnrollmentCode?>(null) }
    var codeInput by remember { mutableStateOf("") }
    var deviceNameInput by remember { mutableStateOf("Android Phone") }
    var busy by remember { mutableStateOf(false) }
    var errorText by remember { mutableStateOf<String?>(null) }
    var confirmRevokeId by remember { mutableStateOf<String?>(null) }
    var confirmDisable by remember { mutableStateOf(false) }

    fun reload() {
        scope.launch {
            runCatching {
                val st = client.trustStatus()
                val devs = client.listTrustDevices()
                st to devs
            }.onSuccess { (st, devs) ->
                status = st
                devices = devs
                errorText = null
            }.onFailure { err ->
                errorText = err.message
            }
        }
    }

    LaunchedEffect(client) { reload() }

    val st = status
    val enrolledLocal = remember(devices) { TrustPlatformBridge.enrolledDevice() }

    VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                VetroSectionLabel(
                    if (en) "Protected mode & trusted phone" else "Защищённый режим и телефон"
                )
                val (pillLabel, pillInk, pillBg) = when {
                    st?.recoveryRequired == true -> Triple(
                        if (en) "Recovery" else "Восстановление",
                        colors.onWarning,
                        colors.inset,
                    )
                    st?.protectedMode == true -> Triple(
                        if (en) "Active" else "Активен",
                        colors.onSuccess,
                        colors.successSurface,
                    )
                    else -> Triple(
                        if (en) "Off" else "Выключен",
                        colors.textMuted,
                        colors.inset,
                    )
                }
                VetroStatusPill(label = pillLabel, color = pillInk, backgroundColor = pillBg)
            }

            Text(
                when {
                    st?.recoveryRequired == true ->
                        if (en) "All signing devices were revoked. Critical operations stay blocked until you enroll a replacement phone with a fresh host code or explicitly disable protected mode on the host."
                        else "Все телефоны отозваны. Критические операции заблокированы до привязки нового телефона по одноразовому коду или явного выключения режима на хосте."
                    st?.protectedMode == true ->
                        if (en) "Critical actions (edits, deletes, commands, MCP, skills, browser, secrets) require a one-time biometric signature from a hardware-attested Android phone."
                        else "Критические операции (правки, удаление, команды, MCP, навыки, браузер, секреты) требуют одноразовую биометрическую подпись с привязанного Android."
                    else ->
                        if (en) "Generate a one-time enrollment code on the host, then bind your Android phone (StrongBox/TEE) to enable hardware-backed approvals."
                        else "Создайте одноразовый код привязки на хосте, затем привяжите Android-телефон (StrongBox/TEE), чтобы включить защищённый режим."
                },
                color = colors.textSecondary,
                fontSize = 13.sp,
                lineHeight = 19.sp,
            )

            st?.hostX25519Fingerprint?.takeIf { it.isNotBlank() }?.let { fp ->
                Text(
                    if (en) "Host X25519 fingerprint: $fp" else "Отпечаток ключа хоста X25519: $fp",
                    color = colors.textMuted,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                )
            }

            if (errorText != null) {
                Text(errorText!!, color = colors.onDanger, fontSize = 12.sp)
            }

            // Host-side enrollment code generator & explicit disable
            if (isLocalHost) {
                if (st == null || st.activeDevices == 0) {
                    VetroPrimaryButton(
                        text = if (busy) "…" else if (en) "Generate one-time enrollment code" else "Создать код привязки телефона",
                        enabled = !busy,
                        modifier = Modifier.fillMaxWidth(),
                        onClick = {
                            busy = true
                            errorText = null
                            scope.launch {
                                runCatching { client.createTrustEnrollmentCode() }
                                    .onSuccess { code ->
                                        enrollmentCode = code
                                        onToast(if (en) "Enrollment code generated (5 min)" else "Одноразовый код создан (5 мин)")
                                    }
                                    .onFailure { err -> errorText = err.message }
                                busy = false
                            }
                        },
                    )
                }

                enrollmentCode?.let { generated ->
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(VetroRadii.Row))
                            .background(colors.inset)
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            if (en) "Enter this one-time code on your Android phone (valid 5 min):"
                            else "Введите этот одноразовый код на телефоне Android (действует 5 мин):",
                            color = colors.textSecondary,
                            fontSize = 12.sp,
                        )
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                generated.code,
                                color = colors.textPrimary,
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.SemiBold,
                                fontSize = 13.sp,
                            )
                            VetroSecondaryButton(
                                text = if (en) "Copy" else "Копировать",
                                height = 32.dp,
                                onClick = {
                                    copyToClipboard(generated.code)
                                    onToast(if (en) "Code copied" else "Код скопирован")
                                },
                            )
                        }
                    }
                }
            }

            // Android-side hardware enrollment flow calling TrustPlatformBridge.enrollHardwareKey
            if (TrustPlatformBridge.supportsHardwareBiometricSigning) {
                HorizontalDivider(color = colors.separator)
                if (enrolledLocal != null && devices.any { it.deviceId == enrolledLocal.deviceId && it.revokedAtMs == null }) {
                    Text(
                        if (en) "This Android device is enrolled (${enrolledLocal.deviceId})."
                        else "Этот телефон привязан к защищённому режиму (${enrolledLocal.deviceId}).",
                        color = colors.onSuccess,
                        fontSize = 12.sp,
                    )
                } else {
                    OutlinedTextField(
                        value = deviceNameInput,
                        onValueChange = { deviceNameInput = it },
                        label = { Text(if (en) "Phone name" else "Название телефона", fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = codeInput,
                        onValueChange = { codeInput = it },
                        label = { Text(if (en) "Host one-time enrollment code (VT-...)" else "Одноразовый код с хоста (VT-...)", fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    VetroPrimaryButton(
                        text = if (busy) "…" else if (en) "Bind this phone (Android Keystore)" else "Привязать этот телефон (Android Keystore)",
                        enabled = !busy && codeInput.trim().isNotEmpty(),
                        modifier = Modifier.fillMaxWidth(),
                        onClick = {
                            busy = true
                            errorText = null
                            scope.launch {
                                runCatching {
                                    val attCh = client.requestTrustAttestationChallenge()
                                    val challengeBytes = Base64.getDecoder().decode(attCh.challengeB64)
                                    val hw = TrustPlatformBridge.enrollHardwareKey(challengeBytes).getOrThrow()
                                    val b64 = Base64.getEncoder()
                                    client.registerTrustDevice(
                                        RegisterTrustDeviceRequest(
                                            deviceId = hw.identity.deviceId,
                                            keyId = hw.identity.keyId,
                                            deviceName = deviceNameInput.trim().ifEmpty { "Android Phone" },
                                            p256PublicKeyB64 = b64.encodeToString(hw.publicKeySpkiDer),
                                            attestationChallengeId = attCh.challengeId,
                                            attestationChainB64 = hw.certificateChainDer.map { b64.encodeToString(it) },
                                            enrollmentCode = codeInput.trim(),
                                        ),
                                    )
                                }.onSuccess { dev ->
                                    codeInput = ""
                                    onToast(
                                        if (en) "Phone bound (${dev.attestationLevel.uppercase()})"
                                        else "Телефон привязан (${dev.attestationLevel.uppercase()})"
                                    )
                                    reload()
                                }.onFailure { err ->
                                    errorText = err.message ?: "Не удалось привязать телефон"
                                }
                                busy = false
                            }
                        },
                    )
                }
            }

            if (devices.isNotEmpty()) {
                HorizontalDivider(color = colors.separator)
                Text(
                    if (en) "Hardware signing devices (${devices.count { it.revokedAtMs == null }})"
                    else "Устройства подписи (${devices.count { it.revokedAtMs == null }})",
                    color = colors.textPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                devices.forEach { dev ->
                    val revoked = dev.revokedAtMs != null
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(VetroRadii.Row))
                            .background(colors.inset)
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                "${dev.deviceName} · ${dev.attestationLevel.uppercase()}" +
                                    if (revoked) (if (en) " (revoked)" else " (отозван)") else "",
                                color = if (revoked) colors.textMuted else colors.textPrimary,
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Medium,
                            )
                            Text(
                                "${dev.deviceId} · ${dev.keyFingerprint}",
                                color = colors.textMuted,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                            )
                        }
                        if (!revoked && isLocalHost) {
                            if (confirmRevokeId == dev.deviceId) {
                                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    MotionTextButton(onClick = {
                                        busy = true
                                        confirmRevokeId = null
                                        scope.launch {
                                            runCatching {
                                                client.revokeTrustDevice(dev.deviceId, confirmLocalHost = true)
                                            }.onSuccess {
                                                onToast(if (en) "Device revoked" else "Устройство отозвано")
                                                reload()
                                            }.onFailure { err -> errorText = err.message }
                                            busy = false
                                        }
                                    }) {
                                        Text(if (en) "Confirm" else "Подтвердить", color = colors.danger, fontSize = 12.sp)
                                    }
                                    MotionTextButton(onClick = { confirmRevokeId = null }) {
                                        Text(if (en) "Cancel" else "Отмена", color = colors.textMuted, fontSize = 12.sp)
                                    }
                                }
                            } else {
                                MotionTextButton(onClick = { confirmRevokeId = dev.deviceId }) {
                                    Text(if (en) "Revoke" else "Отозвать", color = colors.danger, fontSize = 12.sp)
                                }
                            }
                        }
                    }
                }
            }

            if (isLocalHost && st?.protectedMode == true) {
                HorizontalDivider(color = colors.separator)
                if (!confirmDisable) {
                    VetroSecondaryButton(
                        text = if (en) "Disable protected mode on this host" else "Выключить защищённый режим на хосте",
                        height = 40.dp,
                        modifier = Modifier.fillMaxWidth(),
                        onClick = { confirmDisable = true },
                    )
                } else {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            if (en) "Confirm disabling protected mode? All bound devices will be revoked."
                            else "Подтвердите выключение защищённого режима. Все привязанные телефоны будут отозваны.",
                            color = colors.onWarning,
                            fontSize = 12.sp,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            VetroSecondaryButton(
                                text = if (en) "Cancel" else "Отмена",
                                height = 38.dp,
                                modifier = Modifier.weight(1f),
                                onClick = { confirmDisable = false },
                            )
                            VetroPrimaryButton(
                                text = if (en) "Disable" else "Выключить",
                                enabled = !busy,
                                modifier = Modifier.weight(1f),
                                onClick = {
                                    busy = true
                                    confirmDisable = false
                                    scope.launch {
                                        runCatching { client.disableTrustProtectedMode() }
                                            .onSuccess {
                                                enrollmentCode = null
                                                onToast(if (en) "Protected mode disabled" else "Защищённый режим выключен")
                                                reload()
                                            }
                                            .onFailure { err -> errorText = err.message }
                                        busy = false
                                    }
                                },
                            )
                        }
                    }
                }
            }
        }
    }
}
