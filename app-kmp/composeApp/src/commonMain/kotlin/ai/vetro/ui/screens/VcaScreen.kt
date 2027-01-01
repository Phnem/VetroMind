package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import ai.vetro.ui.components.Orb
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.VcaCloudCode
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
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
 * "Vetro Collection audiobook": the QR Vetro Collection scans, and the books it then asked this PC to narrate. The
 * daemon does the work and keeps doing it when this window is closed.
 */
@Composable
internal fun VcaScreen(client: VetroHostClient, en: Boolean, onClose: () -> Unit) {
    val colors = LocalVetroColors.current
    val backdrop = rememberVetroBackdrop()
    val scope = rememberCoroutineScope()

    var code by remember { mutableStateOf<VcaCloudCode?>(null) }
    var jobs by remember { mutableStateOf<List<VcaJob>>(emptyList()) }
    var problem by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        while (true) {
            try {
                jobs = client.vcaJobs()
                // The daemon hands out the same code while it waits, and a new one once a phone has scanned it.
                code = client.vcaCloudCode()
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
                verticalArrangement = spacedBy(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        Modifier.size(38.dp).clip(CircleShape).background(colors.accent.orNext { active }),
                        contentAlignment = Alignment.Center,
                    ) { Icon(MindIcons.Spark, null, tint = colors.textOnAccent.orNext { ink }, modifier = Modifier.size(20.dp)) }
                    Text(
                        "Vetro Collection audiobook",
                        Modifier.weight(1f),
                        color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 18.sp,
                    )
                }

                Text(
                    if (en) "Scan this code in Vetro Collection: open a book, tap Narrate and choose On my PC."
                    else "Отсканируйте этот код в Vetro Collection: откройте книгу, нажмите «Озвучить» и выберите «На своём ПК».",
                    color = colors.textSecondary, fontSize = 13.sp, lineHeight = 19.sp, textAlign = TextAlign.Center,
                )
                code?.let { QrCodeCanvas(content = it.qr, size = 260.dp) }

                jobs.asReversed().forEach { job ->
                    JobRow(job, en) {
                        scope.launch {
                            runCatching { client.deleteVcaJob(job.id) }
                                .onSuccess { jobs = jobs.filterNot { it.id == job.id } }
                                .onFailure { problem = it.message }
                        }
                    }
                }

                problem?.let { Text(it, color = colors.danger.orNext { ink }, fontSize = 12.sp, lineHeight = 17.sp) }

                VetroPrimaryButton(if (en) "Close" else "Закрыть", onClose, Modifier.fillMaxWidth(), lead = false)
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
        horizontalArrangement = spacedBy(14.dp),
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
        val fill = if (job.stage == "done") colors.onSuccess else colors.accent.orNext { main[80] }
        Box(Modifier.size(64.dp), contentAlignment = Alignment.Center) {
            Canvas(Modifier.fillMaxSize()) {
                val stroke = Stroke(5.dp.toPx(), cap = StrokeCap.Round)
                drawArc(track, 0f, 360f, false, style = stroke)
                if (fraction > 0f) drawArc(fill, -90f, fraction * 360f, false, style = stroke)
            }
            val minutes = job.etaSeconds?.let { ((it + 59) / 60).toInt() }
            if (isNext && job.stage == "done") Icon(MindIcons.Check, null, Modifier.size(24.dp), tint = colors.textPrimary)
            else Text(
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
        Column(Modifier.weight(1f), verticalArrangement = spacedBy(3.dp)) {
            Text(job.title, color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            Text(
                stageText(job, en),
                color = if (job.stage == "failed") colors.danger.orNext { ink } else colors.textSecondary,
                fontSize = 12.sp, lineHeight = 17.sp,
            )
            val engine = listOfNotNull(job.model, job.device).joinToString(" · ")
            if (engine.isNotEmpty()) Text(engine, color = colors.textMuted, fontSize = 11.sp)
        }
        val remove = if (en) "Remove" else "Убрать"
        // A narrow window has no room for a word beside the title of a book.
        if (isNext) Orb(MindIcons.Close, remove, onClick = onDelete) else VetroSecondaryButton(remove, onDelete)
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
