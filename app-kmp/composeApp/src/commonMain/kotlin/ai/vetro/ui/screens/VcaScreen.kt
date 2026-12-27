package ai.vetro.ui.screens

import ai.vetro.model.PairingQrPayload
import ai.vetro.model.VcaJob
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.QrCodeCanvas
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.glass.vetroBackdropSource
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.foundation.Canvas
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
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * "Vetro Collection audiobook": the QR a phone scans, and the books it then asked this PC to narrate. The daemon
 * does the work and keeps doing it when this screen is closed.
 */
@Composable
internal fun VcaScreen(client: VetroHostClient, en: Boolean, onClose: () -> Unit) {
    val colors = LocalVetroColors.current
    val backdrop = rememberVetroBackdrop()
    val scope = rememberCoroutineScope()

    var qr by remember { mutableStateOf<PairingQrPayload?>(null) }
    var jobs by remember { mutableStateOf<List<VcaJob>>(emptyList()) }
    var connected by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    var addPhone by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        while (true) {
            try {
                jobs = client.vcaJobs()
                connected = client.listPairedClients().any { !it.revoked && "vca" in it.scopes }
                // A code lives five minutes; a fresh one is made only while it is being shown.
                val expired = (qr?.expiresAtMs ?: 0L) <= System.currentTimeMillis()
                if ((!connected || addPhone) && expired) qr = client.createPairingQr()
                problem = null
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (e: Exception) {
                problem = e.message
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
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        Modifier.size(38.dp).clip(CircleShape).background(colors.accent),
                        contentAlignment = Alignment.Center,
                    ) { Icon(MindIcons.Spark, null, tint = colors.textOnAccent, modifier = Modifier.size(20.dp)) }
                    Column(Modifier.weight(1f)) {
                        Text("Vetro Collection audiobook", color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 18.sp)
                        Text(
                            when {
                                connected && en -> "Phone connected"
                                connected -> "Телефон подключён"
                                en -> "Waiting for the phone"
                                else -> "Жду телефон"
                            },
                            color = if (connected) colors.onSuccess else colors.textMuted, fontSize = 12.sp,
                        )
                    }
                }

                if (!connected || addPhone) {
                    Text(
                        if (en) "In Vetro Collection open a book, tap Narrate, choose On my PC and point the camera at this code."
                        else "В Vetro Collection откройте книгу, нажмите «Озвучить», выберите «На своём ПК» и наведите камеру на этот код.",
                        color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp, textAlign = TextAlign.Center,
                    )
                    qr?.let { QrCodeCanvas(content = it.qrUri, size = 260.dp) }
                }

                if (connected && jobs.isEmpty()) {
                    Text(
                        if (en) "Choose a book on the phone: it will appear here."
                        else "Выберите книгу на телефоне, она появится здесь.",
                        color = colors.textSecondary, fontSize = 13.sp,
                    )
                }

                jobs.asReversed().forEach { job ->
                    JobRow(job, en) {
                        scope.launch {
                            runCatching { client.deleteVcaJob(job.id) }
                                .onSuccess { jobs = jobs.filterNot { it.id == job.id } }
                                .onFailure { problem = it.message }
                        }
                    }
                }

                problem?.let { Text(it, color = colors.danger, fontSize = 12.sp, lineHeight = 17.sp) }

                if (connected && !addPhone) {
                    VetroSecondaryButton(
                        if (en) "Connect another phone" else "Подключить другой телефон",
                        {
                            addPhone = true
                            qr = null
                        },
                        Modifier.fillMaxWidth(), height = 42.dp,
                    )
                }
                VetroPrimaryButton(if (en) "Close" else "Закрыть", onClose, Modifier.fillMaxWidth())
            }
        }
    }
}

@Composable
private fun JobRow(job: VcaJob, en: Boolean, onDelete: () -> Unit) {
    val colors = LocalVetroColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(colors.fillHover)
            .padding(14.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val downloading = job.stage == "downloading_model" && job.downloadTotal > 0
        val fraction = when {
            job.stage == "done" -> 1f
            downloading -> job.downloadDone.toFloat() / job.downloadTotal
            job.totalChars > 0 -> job.doneChars.toFloat() / job.totalChars
            else -> 0f
        }.coerceIn(0f, 1f)
        val track = colors.textMuted.copy(alpha = 0.25f)
        val fill = if (job.stage == "done") colors.onSuccess else colors.accent
        Box(Modifier.size(64.dp), contentAlignment = Alignment.Center) {
            Canvas(Modifier.fillMaxSize()) {
                val stroke = Stroke(5.dp.toPx(), cap = StrokeCap.Round)
                drawArc(track, 0f, 360f, false, style = stroke)
                if (fraction > 0f) drawArc(fill, -90f, fraction * 360f, false, style = stroke)
            }
            val minutes = job.etaSeconds?.let { ((it + 59) / 60).toInt() }
            Text(
                when {
                    job.stage == "done" -> "✓"
                    job.stage == "failed" -> "!"
                    downloading || minutes == null -> "${(fraction * 100).toInt()}%"
                    en -> "$minutes m"
                    else -> "$minutes мин"
                },
                color = colors.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
            )
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(job.title, color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            Text(
                stageText(job, en),
                color = if (job.stage == "failed") colors.danger else colors.textSecondary,
                fontSize = 12.sp, lineHeight = 17.sp,
            )
            val engine = listOfNotNull(job.model, job.device).joinToString(" · ")
            if (engine.isNotEmpty()) Text(engine, color = colors.textMuted, fontSize = 11.sp)
        }
        VetroSecondaryButton(if (en) "Remove" else "Убрать", onDelete)
    }
}

private fun stageText(job: VcaJob, en: Boolean): String = when (job.stage) {
    "queued" -> if (en) "Waiting in line" else "В очереди"
    "preparing_engine" -> if (en) "Preparing the engine" else "Готовлю движок"
    "downloading_model" -> if (en) "Downloading the voice model" else "Скачиваю модель голоса"
    "measuring" -> if (en) "Measuring the speed" else "Измеряю скорость"
    "narrating" -> {
        val ready = job.chapters.count { it.bytes > 0 }
        if (en) "Narrating, chapters ready: $ready of ${job.chapters.size}"
        else "Озвучиваю, готово глав: $ready из ${job.chapters.size}"
    }
    "done" -> if (en) "Ready. The phone takes it by itself." else "Готово. Телефон заберёт запись сам."
    "failed" -> job.error ?: if (en) "Failed" else "Не получилось"
    else -> job.stage
}
