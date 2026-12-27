package ai.vetro.ui.screens

import ai.vetro.model.RemoteRouteStatus
import ai.vetro.model.RemoteStatus
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private enum class Proof { Idle, Running, Passed, Failed }

/**
 * The host does not open its main screen until every way in works: the local network, iroh P2P and the user's own
 * Cloudflare relay. One QR then carries all three to the phone. The Cloudflare route is proven end to end, not just
 * "configured": the host sends a request out through the Worker and answers it itself.
 */
@Composable
internal fun RemoteSetupGate(client: VetroHostClient, en: Boolean, onNarration: () -> Unit, onReady: () -> Unit) {
    val colors = LocalVetroColors.current
    val backdrop = rememberVetroBackdrop()
    val scope = rememberCoroutineScope()
    val uri = LocalUriHandler.current

    var status by remember { mutableStateOf<RemoteStatus?>(null) }
    var unreachable by remember { mutableStateOf(false) }
    var proof by remember { mutableStateOf(Proof.Idle) }
    var proofError by remember { mutableStateOf<String?>(null) }
    var note by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var waitingForBrowser by remember { mutableStateOf(false) }
    var showToken by remember { mutableStateOf(false) }
    // What the host already knows about Cloudflare, so that nothing it keeps is asked for again.
    var saved by remember { mutableStateOf<ai.vetro.model.CloudflareStatus?>(null) }

    fun runProof() {
        if (proof == Proof.Running) return
        proof = Proof.Running
        proofError = null
        scope.launch {
            try {
                client.remoteSelftest()
                proof = Proof.Passed
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (e: Exception) {
                proof = Proof.Failed
                proofError = e.message
            }
        }
    }

    LaunchedEffect(Unit) {
        while (true) {
            val next = runCatching { client.remoteStatus() }.getOrNull()
            unreachable = next == null
            if (next != null) {
                status = next
                if (!next.cloudflare.ok) {
                    proof = Proof.Idle
                    runCatching { client.cloudflareStatus() }.onSuccess { saved = it }
                } else if (proof == Proof.Idle) {
                    runProof()
                }
                if (next.cloudflare.ok) waitingForBrowser = false
                if (next.ready && proof == Proof.Passed) {
                    onReady()
                    return@LaunchedEffect
                }
            }
            delay(2_000)
        }
    }

    VetroAtmosphericCanvas {
        Box(Modifier.fillMaxSize().vetroBackdropSource(backdrop))
        Box(Modifier.fillMaxSize().padding(20.dp), contentAlignment = Alignment.Center) {
            val shape = RoundedCornerShape(VetroRadii.CardOuter)
            Column(
                modifier = Modifier
                    .widthIn(max = 560.dp)
                    .fillMaxWidth()
                    .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Thick, colors.isDark)
                    .verticalScroll(rememberScrollState())
                    .padding(26.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier.size(38.dp).clip(CircleShape).background(colors.accent),
                        contentAlignment = Alignment.Center,
                    ) { Icon(MindIcons.Spark, null, tint = colors.textOnAccent, modifier = Modifier.size(20.dp)) }
                    Column {
                        Text(
                            if (en) "Set up access from your devices" else "Настройте доступ с ваших устройств",
                            color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 18.sp,
                        )
                        Text(
                            if (en) "One QR code will connect your phone over any of these routes."
                            else "Один QR-код подключит телефон по любому из этих путей.",
                            color = colors.textMuted, fontSize = 12.sp,
                        )
                    }
                }
                Text(
                    if (en) "All three routes are required, so the phone keeps working at home, on the street and behind any router. " +
                        "The app opens as soon as each of them is verified."
                    else "Нужны все три пути: так телефон работает и дома, и на улице, и за любым роутером. " +
                        "Приложение откроется, как только каждый из них будет проверен.",
                    color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp,
                )
                // Narrating a book for Vetro Collection needs none of the routes below to be set up by hand.
                VetroSecondaryButton(
                    if (en) "Audiobooks for Vetro Collection" else "Озвучка книг для Vetro Collection",
                    onNarration,
                    Modifier.fillMaxWidth(), height = 42.dp,
                )

                val current = status
                if (unreachable && current == null) {
                    Text(
                        if (en) "Waiting for the host…" else "Жду ответа хоста…",
                        color = colors.textMuted, fontSize = 13.sp,
                    )
                }

                RouteRow(
                    title = if (en) "Local network" else "Локальная сеть",
                    route = current?.lan,
                    pending = if (en) "Checking…" else "Проверяю…",
                ) {
                    if (current != null && !current.lan.ok) {
                        VetroSecondaryButton(
                            if (en) "Turn on network access" else "Включить доступ по сети",
                            {
                                if (!busy) scope.launch {
                                    busy = true
                                    try {
                                        client.saveSettings(client.getSettings().copy(lanRemoteEnabled = true))
                                        status = runCatching { client.remoteStatus() }.getOrNull() ?: status
                                    } catch (cancel: CancellationException) {
                                        throw cancel
                                    } catch (e: Exception) {
                                        note = e.message
                                    } finally {
                                        busy = false
                                    }
                                }
                            },
                            Modifier.fillMaxWidth(), height = 42.dp,
                        )
                    }
                }

                RouteRow(
                    title = if (en) "Direct P2P (iroh)" else "Прямой P2P (iroh)",
                    route = current?.iroh,
                    pending = if (en) "Starting…" else "Запускаю…",
                ) {
                    if (current != null && !current.iroh.ok) {
                        Text(
                            if (en) "Needs internet access. This check repeats on its own."
                            else "Нужен выход в интернет. Проверка повторяется сама.",
                            color = colors.textMuted, fontSize = 12.sp, lineHeight = 17.sp,
                        )
                    }
                }

                RouteRow(
                    title = if (en) "Your Cloudflare relay" else "Ваш Cloudflare relay",
                    route = current?.cloudflare,
                    pending = if (en) "Checking…" else "Проверяю…",
                    extra = when (proof) {
                        Proof.Running -> if (en) "Testing the path phone → Cloudflare → this PC…" else "Проверяю путь телефон → Cloudflare → этот ПК…"
                        Proof.Passed -> if (en) "Verified: a request went through your Worker and came back." else "Проверено: запрос прошёл через ваш Worker и вернулся."
                        Proof.Failed -> (if (en) "The path test failed: " else "Проверка пути не прошла: ") + proofError.orEmpty()
                        Proof.Idle -> null
                    },
                    extraBad = proof == Proof.Failed,
                    verified = proof == Proof.Passed,
                ) {
                    if (current != null && !current.cloudflare.ok) {
                        Text(
                            if (en) "A free Cloudflare account is enough. The relay is deployed into your own account; nobody else can read what passes through it."
                            else "Достаточно бесплатного аккаунта Cloudflare. Relay разворачивается в вашем аккаунте, содержимое трафика никому, кроме ваших устройств, недоступно.",
                            color = colors.textMuted, fontSize = 12.sp, lineHeight = 17.sp,
                        )
                        if (saved?.hasApiToken == true && saved?.connected != true) VetroPrimaryButton(
                            if (busy) (if (en) "Connecting…" else "Подключаю…")
                            else (if (en) "Connect with the saved token" else "Подключить сохранённым токеном"),
                            {
                                if (!busy) scope.launch {
                                    busy = true
                                    note = null
                                    try {
                                        client.cloudflareDeploy(saved?.accountId.orEmpty(), "", true)
                                    } catch (cancel: CancellationException) {
                                        throw cancel
                                    } catch (e: Exception) {
                                        note = e.message
                                    } finally {
                                        busy = false
                                    }
                                }
                            },
                            Modifier.fillMaxWidth(), height = 44.dp,
                        )
                        if (current.cloudflareOauthAvailable) {
                            VetroPrimaryButton(
                                if (waitingForBrowser) (if (en) "Waiting for sign-in in the browser…" else "Жду вход в браузере…")
                                else (if (en) "Sign in with Cloudflare" else "Войти через Cloudflare"),
                                {
                                    if (!busy) scope.launch {
                                        busy = true
                                        note = null
                                        try {
                                            uri.openUri(client.cloudflareOauthStart())
                                            waitingForBrowser = true
                                        } catch (cancel: CancellationException) {
                                            throw cancel
                                        } catch (e: Exception) {
                                            note = e.message
                                        } finally {
                                            busy = false
                                        }
                                    }
                                },
                                Modifier.fillMaxWidth(), height = 44.dp,
                            )
                        }
                        VetroSecondaryButton(
                            if (en) "Connect with an API token" else "Подключить по API-токену",
                            { showToken = true },
                            Modifier.fillMaxWidth(), height = 42.dp,
                        )
                    } else if (proof == Proof.Failed) {
                        VetroSecondaryButton(
                            if (en) "Test again" else "Проверить ещё раз",
                            { runProof() },
                            Modifier.fillMaxWidth(), height = 42.dp,
                        )
                    }
                }

                note?.let { Text(it, color = colors.danger, fontSize = 12.sp, lineHeight = 17.sp) }
            }
        }

        if (showToken) {
            CloudflareRelaySheet(
                en = en,
                status = saved,
                deploy = { account, token, keep -> client.cloudflareDeploy(account, token, keep) },
                remove = null,
                onDone = { message ->
                    showToken = false
                    note = null
                    if (message.isNotBlank()) waitingForBrowser = false
                },
                onDismiss = { showToken = false },
            )
        }
    }
}

@Composable
private fun RouteRow(
    title: String,
    route: RemoteRouteStatus?,
    pending: String,
    extra: String? = null,
    extraBad: Boolean = false,
    verified: Boolean = true,
    actions: @Composable () -> Unit,
) {
    val colors = LocalVetroColors.current
    val ok = route?.ok == true && verified
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(colors.fillHover)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Box(
                Modifier.size(22.dp).clip(CircleShape).background(if (ok) colors.onSuccess else colors.textMuted.copy(alpha = 0.35f)),
                contentAlignment = Alignment.Center,
            ) {
                if (ok) Icon(MindIcons.Check, null, tint = colors.textOnAccent, modifier = Modifier.size(14.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(title, color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                Text(route?.detail ?: pending, color = if (route?.ok == true) colors.onSuccess else colors.textSecondary, fontSize = 12.sp, lineHeight = 17.sp)
            }
        }
        extra?.let { Text(it, color = if (extraBad) colors.danger else colors.textSecondary, fontSize = 12.sp, lineHeight = 17.sp) }
        actions()
    }
}
