package ai.vetro.ui.components

import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.AppMeta
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import ai.vetro.update.AppUpdateManager
import ai.vetro.update.AppUpdateState
import ai.vetro.update.UpdateFailureKind
import ai.vetro.update.installsInBackground
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import ai.vetro.ui.design.CircularProgressIndicator
import ai.vetro.ui.design.LinearProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Floating frosted-glass auto-update notification plate (Vetro Collection startupOffer pattern).
 * Appears automatically when a newer release is found on GitHub `Phnem/VetroMind`, stays visible
 * while downloading/verifying/installing, and can be dismissed until a newer tag arrives.
 */
@Composable
fun AppUpdateFloatingBanner(
    backdrop: VetroBackdropState,
    modifier: Modifier = Modifier,
) {
    val state by AppUpdateManager.state.collectAsState()
    val dismissedTag by AppUpdateManager.dismissedTag.collectAsState()
    val colors = LocalVetroColors.current
    val isEn = vetroStrings().langCode == "en"

    val release = state.activeRelease()
    // A silent update says nothing until it is in place.
    val quiet = release?.silent == true && (
        state is AppUpdateState.Available || state is AppUpdateState.Downloading || state is AppUpdateState.Verifying
        )
    val visible = release != null && !quiet && (
        release.tag != dismissedTag ||
            state is AppUpdateState.Downloading ||
            state is AppUpdateState.Verifying ||
            state is AppUpdateState.Installing
        )

    AnimatedVisibility(
        visible = visible,
        enter = if (isNext) ai.vetro.plateArrives else slideInVertically(MotionTokens.notificationArrive()) { -it } + fadeIn(MotionTokens.easeEnter()),
        exit = if (isNext) ai.vetro.plateLeaves else slideOutVertically(MotionTokens.springExit()) { -it } + fadeOut(MotionTokens.easeExit()),
        modifier = modifier,
    ) {
        val currentState = state
        val rel = release ?: return@AnimatedVisibility
        val plateShape = RoundedCornerShape(VetroRadii.CardOuter)

        Column(
            modifier = Modifier
                .widthIn(max = 460.dp)
                .fillMaxWidth()
                .vetroFrostedGlass(backdrop, plateShape, GlassSurfaceKind.Notification, colors.isDark)
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .size(34.dp)
                        .clip(androidx.compose.foundation.shape.CircleShape)
                        .background(colors.accentSoft),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.SystemUpdateAlt, null, tint = colors.accentText, modifier = Modifier.size(18.dp))
                }
                Column(modifier = Modifier.weight(1f), verticalArrangement = spacedBy(2.dp)) {
                    Text(
                        text = if (isEn) "Update ${rel.tag}" else "Обновление ${rel.tag}",
                        color = colors.textPrimary,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = subtitleForState(currentState, isEn),
                        color = colors.textSecondary,
                        fontSize = 12.sp,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        style = TextStyle(fontFeatureSettings = "tnum"),
                    )
                }
                if (currentState !is AppUpdateState.Downloading && currentState !is AppUpdateState.Verifying) {
                    VetroIconAction(
                        icon = MindIcons.Close,
                        contentDescription = if (isEn) "Dismiss" else "Позже",
                        size = 28.dp,
                        iconSize = 16.dp,
                        onClick = { AppUpdateManager.dismissOffer() },
                    )
                }
            }

            if (currentState is AppUpdateState.Downloading) {
                LinearProgressIndicator(
                    progress = { currentState.fraction },
                    modifier = Modifier.fillMaxWidth().height(5.dp).clip(CircleShape),
                    color = colors.accentText,
                    trackColor = colors.inset,
                )
            } else if (currentState is AppUpdateState.Verifying || currentState is AppUpdateState.Installing) {
                LinearProgressIndicator(
                    modifier = Modifier.fillMaxWidth().height(5.dp).clip(CircleShape),
                    color = colors.accentText,
                    trackColor = colors.inset,
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                when (currentState) {
                    is AppUpdateState.Available -> {
                        VetroSecondaryButton(
                            text = if (isEn) "Later" else "Позже",
                            height = 34.dp,
                            onClick = { AppUpdateManager.dismissOffer() },
                        )
                        VetroPrimaryButton(
                            text = if (isEn) "Download" else "Скачать",
                            icon = MindIcons.Download,
                            height = 34.dp,
                            onClick = { AppUpdateManager.startDownload() },
                        )
                    }

                    is AppUpdateState.Downloading -> {
                        VetroSecondaryButton(
                            text = if (isEn) "Cancel" else "Отмена",
                            height = 34.dp,
                            onClick = { AppUpdateManager.cancelDownload() },
                        )
                    }

                    is AppUpdateState.Ready -> {
                        VetroPrimaryButton(
                            text = when {
                                currentState.release.silent -> if (isEn) "Restart now" else "Перезапустить"
                                else -> if (isEn) "Install now" else "Установить"
                            },
                            icon = if (currentState.release.silent) Icons.Rounded.Refresh else Icons.Rounded.InstallDesktop,
                            height = 34.dp,
                            onClick = { AppUpdateManager.install() },
                        )
                    }

                    is AppUpdateState.NeedsPermission -> {
                        VetroPrimaryButton(
                            text = if (isEn) "Allow install" else "Разрешить установку",
                            icon = Icons.Rounded.Security,
                            height = 34.dp,
                            onClick = { AppUpdateManager.requestInstallPermission() },
                        )
                    }

                    is AppUpdateState.Failed -> {
                        VetroPrimaryButton(
                            text = if (isEn) "Retry" else "Повторить",
                            icon = Icons.Rounded.Refresh,
                            height = 34.dp,
                            onClick = { AppUpdateManager.startDownload() },
                        )
                    }

                    else -> Unit
                }
            }
        }
    }
}

/**
 * A found update, as a round button under the desktop rail. It stays after the plate is dismissed and brings
 * it back.
 */
@Composable
fun AppUpdateRailButton(state: AppUpdateState, modifier: Modifier = Modifier) {
    val release = state.activeRelease() ?: return
    val colors = LocalVetroColors.current
    val label = if (vetroStrings().langCode == "en") "Update ${release.tag}" else "Обновление ${release.tag}"
    Box(
        modifier = modifier
            .size(48.dp)
            .background(colors.accent.orNext { active }, CircleShape)
            .vetroClickable(shape = CircleShape, onClick = { AppUpdateManager.toggleOffer() })
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        if (state is AppUpdateState.Downloading) {
            CircularProgressIndicator(
                progress = { state.fraction },
                modifier = Modifier.size(40.dp),
                strokeWidth = 2.dp,
                color = colors.textOnAccent.orNext { ink },
                trackColor = colors.textOnAccent.orNext { ink }.copy(alpha = 0.25f),
            )
        }
        Icon(Icons.Rounded.SystemUpdateAlt, null, tint = colors.textOnAccent.orNext { ink }, modifier = Modifier.size(22.dp))
    }
}

/**
 * A screen shown before the main one (onboarding, connection, route setup) with the update plate above it.
 * An old app may be unable to reach its host precisely because it needs the update.
 */
@Composable
fun WithUpdateBanner(content: @Composable () -> Unit) {
    val backdrop = rememberVetroBackdrop()
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().vetroBackdropSource(backdrop)) { content() }
        AppUpdateFloatingBanner(
            backdrop = backdrop,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .windowInsetsPadding(WindowInsets.statusBars)
                .padding(top = 12.dp, start = 20.dp, end = 20.dp),
        )
    }
}

/**
 * Settings section for GitHub Auto-Update (Phnem/VetroMind) with live Vetro 6-stream chunked download progress.
 */
@Composable
fun AppUpdateSettingsCard() {
    val state by AppUpdateManager.state.collectAsState()
    val colors = LocalVetroColors.current
    val isEn = vetroStrings().langCode == "en"

    VetroSurfaceCard(contentPadding = PaddingValues(20.dp)) {
        Column(verticalArrangement = spacedBy(12.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                VetroSectionLabel(if (isEn) "Auto-Update (GitHub)" else "Автообновление (GitHub)")
                VetroStatusPill(
                    label = AppMeta.VERSION,
                    color = colors.accentText,
                    backgroundColor = colors.accentSoft,
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = spacedBy(2.dp)) {
                    Text(
                        text = AppMeta.NAME,
                        color = colors.textPrimary,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = AppMeta.REPO_URL,
                        color = colors.textMuted,
                        fontSize = 12.sp,
                        fontFamily = FontFamily.Monospace,
                    )
                }
            }

            Text(
                text = subtitleForState(state, isEn),
                color = when (state) {
                    is AppUpdateState.Failed -> colors.danger
                    is AppUpdateState.Ready, is AppUpdateState.UpToDate -> colors.onSuccess
                    else -> colors.textSecondary
                },
                fontSize = 13.sp,
                style = TextStyle(fontFeatureSettings = "tnum"),
            )

            when (val s = state) {
                is AppUpdateState.Downloading -> {
                    LinearProgressIndicator(
                        progress = { s.fraction },
                        modifier = Modifier.fillMaxWidth().height(6.dp).clip(CircleShape),
                        color = colors.accentText,
                        trackColor = colors.inset,
                    )
                }
                is AppUpdateState.Checking, is AppUpdateState.Verifying, is AppUpdateState.Installing -> {
                    LinearProgressIndicator(
                        modifier = Modifier.fillMaxWidth().height(6.dp).clip(CircleShape),
                        color = colors.accentText,
                        trackColor = colors.inset,
                    )
                }
                else -> Unit
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                when (val s = state) {
                    is AppUpdateState.Idle, is AppUpdateState.UpToDate -> {
                        VetroSecondaryButton(
                            text = if (isEn) "Check for updates" else "Проверить обновления",
                            icon = Icons.Rounded.Refresh,
                            onClick = { AppUpdateManager.checkNow() },
                        )
                    }

                    is AppUpdateState.Checking -> {
                        CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp, color = colors.accentText)
                    }

                    is AppUpdateState.Available -> {
                        VetroPrimaryButton(
                            text = if (isEn) "Download ${s.release.tag}" else "Скачать ${s.release.tag}",
                            icon = MindIcons.Download,
                            onClick = { AppUpdateManager.startDownload() },
                        )
                    }

                    is AppUpdateState.Downloading -> {
                        VetroSecondaryButton(
                            text = if (isEn) "Cancel" else "Отмена",
                            onClick = { AppUpdateManager.cancelDownload() },
                        )
                    }

                    is AppUpdateState.Ready -> {
                        VetroPrimaryButton(
                            text = when {
                                s.release.silent -> if (isEn) "Restart into ${s.release.tag}" else "Перезапустить на ${s.release.tag}"
                                else -> if (isEn) "Install ${s.release.tag}" else "Установить ${s.release.tag}"
                            },
                            icon = Icons.Rounded.SystemUpdateAlt,
                            onClick = { AppUpdateManager.install() },
                        )
                    }

                    is AppUpdateState.NeedsPermission -> {
                        VetroPrimaryButton(
                            text = if (isEn) "Allow install from this app" else "Разрешить установку",
                            icon = Icons.Rounded.Security,
                            onClick = { AppUpdateManager.requestInstallPermission() },
                        )
                    }

                    is AppUpdateState.Failed -> {
                        VetroPrimaryButton(
                            text = if (isEn) "Retry" else "Повторить",
                            icon = Icons.Rounded.Refresh,
                            onClick = {
                                if (s.release != null) AppUpdateManager.startDownload()
                                else AppUpdateManager.checkNow()
                            },
                        )
                    }

                    is AppUpdateState.Verifying, is AppUpdateState.Installing -> Unit
                }
            }
        }
    }
}

private fun subtitleForState(state: AppUpdateState, isEn: Boolean): String = when (state) {
    is AppUpdateState.Idle -> if (isEn) {
        "Connected to GitHub Releases (6-stream chunked resume + SHA-256 verification)."
    } else {
        "Привязано к GitHub Releases (6-поточная докачка чанками + проверка SHA-256)."
    }

    is AppUpdateState.Checking -> if (isEn) "Checking GitHub for new releases…" else "Проверка новых релизов на GitHub…"

    is AppUpdateState.UpToDate -> if (isEn) {
        "You have the latest version (${AppMeta.VERSION})."
    } else {
        "Установлена актуальная версия (${AppMeta.VERSION})."
    }

    is AppUpdateState.Available -> if (isEn) {
        "Version ${state.release.tag} is available (${formatMb(state.release.sizeBytes)})."
    } else {
        "Доступна версия ${state.release.tag} (${formatMb(state.release.sizeBytes)})."
    }

    is AppUpdateState.Downloading -> {
        val pct = (state.fraction * 100f).toInt()
        val spd = if (state.speedBytesPerSec > 0) " · ${formatMb(state.speedBytesPerSec)}/s" else ""
        val bytes = "${formatMb(state.doneBytes)} / ${formatMb(state.totalBytes)}"
        if (isEn) "Downloading $pct% ($bytes$spd)" else "Загрузка $pct% ($bytes$spd)"
    }

    is AppUpdateState.Verifying -> if (isEn) "Verifying SHA-256 & package signature…" else "Проверка SHA-256 и подписи пакета…"

    is AppUpdateState.Ready -> if (state.release.silent) {
        if (isEn) "Already in place. It takes effect at the next start."
        else "Уже на месте. Заработает при следующем запуске."
    } else if (installsInBackground()) {
        if (isEn) "Goes in after you leave. Install closes the app."
        else "Встанет, когда свернёте. Кнопка закроет приложение."
    } else if (isEn) {
        "Verified and ready to install (${state.release.assetName})."
    } else {
        "Проверено и готово к установке (${state.release.assetName})."
    }

    is AppUpdateState.NeedsPermission -> if (isEn) {
        "Allow installing updates from Vetro Mind in system settings."
    } else {
        "Разрешите установку обновлений из Vetro Mind в системных настройках."
    }

    is AppUpdateState.Installing -> if (state.release.silent) {
        if (isEn) "Restarting…" else "Перезапуск…"
    } else if (isEn) "Launching system installer…" else "Запуск системного установщика…"

    is AppUpdateState.Failed -> {
        val base = when (state.kind) {
            UpdateFailureKind.CHECK -> if (isEn) "Failed to reach GitHub Releases" else "Не удалось проверить релизы на GitHub"
            UpdateFailureKind.DOWNLOAD -> if (isEn) "Download interrupted" else "Загрузка прервана"
            UpdateFailureKind.VERIFY -> if (isEn) "Integrity / signature verification failed" else "Ошибка проверки целостности или подписи"
            UpdateFailureKind.INSTALL -> if (isEn) "Could not start installer" else "Не удалось открыть установщик"
        }
        if (state.detail.isNullOrBlank()) base else "$base: ${state.detail}"
    }
}

private fun formatMb(bytes: Long): String {
    if (bytes <= 0L) return "0 MB"
    val mb = bytes / (1024.0 * 1024.0)
    return if (mb >= 10.0) "%.1f MB".format(mb) else "%.2f MB".format(mb)
}
