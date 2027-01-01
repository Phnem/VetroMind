package ai.vetro.ui.screens

import ai.vetro.ui.design.DesignTones
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.net.VetroHostClient
import ai.vetro.net.VetroHostClient.VoicePack
import ai.vetro.ui.components.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlin.math.*

internal val VoicePack.needsOffer get() = !installed || status == "downloading"

@Composable
internal fun VoicePackSheet(client: VetroHostClient, initial: VoicePack, enable: suspend () -> Unit,
                            notify: (String) -> Unit, close: () -> Unit) {
    val c = LocalVetroColors.current
    val en = initial.lang == "en"
    var pack by remember(initial) { mutableStateOf(initial) }
    var pending by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val failed = if (en) "Could not prepare the language pack. Try again." else "Не удалось подготовить языковой пакет. Попробуйте ещё раз."
    CollectionSheet(if (en) "Voice input" else "Голосовой ввод", close) {
        val dismiss = LocalSheetDismiss.current
        LaunchedEffect(pack.active) {
            try {
                while (pack.active) {
                    delay(450)
                    pack = client.voicePack(initial.lang)
                }
                if (pack.status == "ready") {
                    notify(if (en) "Ready. Tap the microphone to dictate." else "Готово. Нажмите микрофон для диктовки.")
                    dismiss()
                }
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { notify(failed); dismiss() }
        }
        Column(Modifier.fillMaxWidth().animateContentSize(MotionTokens.springSurface()),
            verticalArrangement = spacedBy(12.dp)) {
            if (pack.active) {
                val fraction = if (pack.status == "warming") 1f else
                    (pack.downloaded.toFloat() / pack.total.coerceAtLeast(1)).coerceIn(0f, .999f)
                val progress by animateFloatAsState(fraction, label = "voiceDownload")
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(if (pack.status == "warming") {
                        if (en) "Preparing…" else "Подготовка…"
                    } else if (en) "Downloading…" else "Загрузка…", color = c.textPrimary)
                    Text((100 * fraction).toInt().toString() + "%", color = c.textPrimary)
                }
                Box(Modifier.fillMaxWidth().height(7.dp).background(c.control, CircleShape)) {
                    Box(Modifier.fillMaxHeight().fillMaxWidth(progress).background(c.accent.orNext { main[80] }, CircleShape))
                }
                if (pack.total > 0 && pack.status != "warming") {
                    val mb = if (en) "MB" else "МБ"
                    val sec = if (en) "s" else "с"
                    val amount = (pack.downloaded / 1000000).toString() + " / " + pack.total / 1000000
                    val speed = (pack.speed / 100000).toDouble() / 10
                    Text("$amount $mb   ·   $speed $mb/$sec", color = c.textSecondary, fontSize = 13.sp)
                }
                VetroSecondaryButton(if (en) "Cancel" else "Отменить", {
                    if (!pending) scope.launch {
                        pending = true
                        try { client.cancelVoice(pack.lang); dismiss() }
                        catch (e: CancellationException) { throw e }
                        catch (_: Exception) { notify(if (en) "Could not cancel" else "Не удалось отменить") }
                        finally { pending = false }
                    }
                }, Modifier.fillMaxWidth(), height = 46.dp)
            } else {
                val size = (pack.total / 100000000.0).roundToInt().coerceAtLeast(1) / 10.0
                val gb = if (en) "$size GB" else size.toString().replace('.', ',') + " ГБ"
                val description = if (en) "A language pack (~$gb) is required to process voice input."
                    else "Для обработки голоса нужно скачать языковой пакет (~$gb)."
                Text(if (pack.status == "failed") failed else description, color = c.textSecondary, lineHeight = 21.sp)
                VetroPrimaryButton(text = when {
                    pending -> if (en) "Preparing…" else "Подготовка…"
                    pack.installed -> if (en) "Retry" else "Повторить"
                    else -> if (en) "Download" else "Скачать"
                }, enabled = !pending, modifier = Modifier.fillMaxWidth(), height = 48.dp, onClick = {
                    pending = true
                    scope.launch {
                        try {
                            enable()
                            pack = client.startVoice(pack.lang, !pack.installed)
                            if (pack.status == "ready") dismiss()
                        } catch (e: CancellationException) { throw e }
                        catch (_: Exception) { notify(failed) }
                        finally { pending = false }
                    }
                })
                VetroSecondaryButton(if (en) "Not now" else "Не сейчас", dismiss, Modifier.fillMaxWidth(), height = 44.dp)
            }
        }
    }
}

@Composable
internal fun VoiceRecordingPanel(level: () -> Float, processing: Boolean, finish: () -> Unit, cancel: () -> Unit,
    heard: String = "", lang: String? = null, notify: (String) -> Unit = {}) {
    val en = vetroStrings().langCode == "en"
    val c = LocalVetroColors.current
    var seconds by remember { mutableIntStateOf(0) }
    LaunchedEffect(processing) {
        while (!processing && seconds < 40) { delay(1000); seconds++ }
    }
    // The new design has larger lines: the panel grows with the words instead of squeezing its buttons.
    Box(Modifier.fillMaxWidth().then(if (isNext) Modifier.heightIn(min = 144.dp) else Modifier.height(148.dp)).background((if (c.isDark) Color(0xF51C1C1F) else Color(0xE6FAFAFC)).orNext { Color.Transparent })) {
        VoiceWave(level, processing, c.isDark, LocalDesignTones.current.takeIf { isNext }, if (isNext) Modifier.matchParentSize() else Modifier.fillMaxSize())
        Column(Modifier.padding(12.dp), verticalArrangement = spacedBy(14.dp)) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
                androidx.compose.animation.Crossfade(processing, Modifier.weight(1f), label = "dictationLabel") { thinking ->
                    Text(if (thinking) { if (en) "Thinking…" else "Обрабатываю…" }
                        else if (en) "Listening…" else "Слушаю…", color = c.textSecondary.orNext { ink }, fontSize = 16.sp)
                }
                Text("0:" + seconds.toString().padStart(2, '0') + " / 0:40", color = c.textMuted.orNext { ink }, fontSize = 12.sp)
            }
            // The newest words stay visible: the start of a long phrase is cut off.
            if (heard.isNotEmpty()) Text(if (heard.length > 90) "…" + heard.takeLast(90) else heard,
                color = c.textPrimary, fontSize = 15.sp, maxLines = 2, modifier = Modifier.padding(horizontal = 8.dp))
            else if (lang != null && ai.vetro.OnDeviceSpeech.canOffer(lang)) Text(
                if (en) "Show words as you speak: download ${ai.vetro.OnDeviceSpeech.DOWNLOAD_MB} MB"
                else "Слова на экране, пока говорите: скачать ${ai.vetro.OnDeviceSpeech.DOWNLOAD_MB} МБ",
                color = c.textSecondary.orNext { ink }, fontSize = 14.sp,
                modifier = Modifier.clickable {
                    ai.vetro.OnDeviceSpeech.download { error ->
                        notify(if (error == null) { if (en) "Speech model downloaded" else "Модель речи скачана" }
                            else if (en) "Could not download the speech model" else "Не удалось скачать модель речи")
                    }
                }.padding(horizontal = 8.dp, vertical = 4.dp))
            else if (ai.vetro.OnDeviceSpeech.downloading) Text(
                if (en) "Downloading the speech model…" else "Скачиваю модель речи…",
                color = c.textMuted.orNext { ink }, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 8.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically) {
                if (!processing) {
                    VetroIconAction(Icons.Outlined.Mic, if (en) "Finish dictation" else "Завершить диктовку", finish,
                        Modifier.background(c.actionFill, CircleShape), tint = c.onActionFill, size = 46.dp, iconSize = 24.dp, shape = CircleShape)
                }
                VetroIconAction(Icons.Outlined.Close, if (en) "Discard recording" else "Отменить диктовку", cancel,
                    Modifier.background(c.card.orNext { idle }, CircleShape), size = 46.dp, iconSize = 22.dp, shape = CircleShape)
            }
        }
    }
}

private val spectrum = listOf(Color(0xFF4FF7C0), Color(0xFF4ACFFD), Color(0xFF8390FF),
    Color(0xFFEC68DF), Color(0xFFFF7167), Color(0xFFFFCA65))

@Composable
private fun VoiceWave(level: () -> Float, processing: Boolean, dark: Boolean, tones: DesignTones?, modifier: Modifier) {
    // The new design has one light in the whole picture: the wave warms up in the middle, like the window of the house.
    val spectrum = remember(tones) { if (tones == null) spectrum else listOf(60, 80, 90).map { tones.main[it] } + tones.accent[90] + listOf(90, 60).map { tones.main[it] } }
    val samples = remember { FloatArray(32) }
    var phase by remember { mutableFloatStateOf(0f) }
    val trail by animateFloatAsState(if (processing) 1f else 0f, MotionTokens.springSurface(), label = "dictationTrail")
    LaunchedEffect(processing) {
        var last = withFrameNanos { it }
        var shift = 0f
        while (isActive) {
            val now = withFrameNanos { it }
            val dt = ((now - last) / 1e9f).coerceIn(0f, .08f)
            last = now
            shift += dt
            if (shift >= .038f) {
                samples.copyInto(samples, 1, 0, samples.lastIndex)
                shift %= .038f
            }
            val target = if (processing) 0f else level()
            samples[0] += (target - samples[0]) * (1f - exp(-dt / if (target > samples[0]) .036f else .18f))
            phase += dt
        }
    }
    Canvas(modifier) {
        val t = phase
        val step = 3.6.dp.toPx()
        val width = size.width
        val bottom = size.height - 1.5.dp.toPx()
        val crest = 25.dp.toPx()
        val tail = trail.coerceIn(0f, 1f)
        val pulse = .5f + .34f * sin(t * 3f)
        val peaks = FloatArray(5) { i -> .08f + .21f*i + .055f*sin(t*(1.2f+i*.33f)+i*3f) }
        val levels = FloatArray(5) { i -> samples[abs(i - 2)*6 + (if (i < 2) 3 else 0)] }
        for (i in peaks.indices) {
            val radius = min(width * .26f, 110.dp.toPx())
            val center = Offset(width * peaks[i], bottom + radius * .52f)
            val tint = spectrum[i].copy(alpha = (.1f + levels[i]*.48f)*(1f-tail))
            drawCircle(Brush.radialGradient(listOf(tint, Color.Transparent), center, radius), radius, center)
        }
        for (col in 0..(width / step).toInt()) {
            val x = col * step
            val u = x / width
            val hue = ((u + .055f*sin(t*2f+u*5f)).coerceIn(0f,.999f)) * spectrum.lastIndex
            val tint = lerp(spectrum[hue.toInt()], spectrum[hue.toInt()+1], hue % 1f)
            var h = 0f
            for (i in peaks.indices) {
                val d = (u-peaks[i]) / (.065f + .018f*cos(i*7f+t))
                h += levels[i]*exp(-d*d*.5f)
            }
            val sparkle = .5f + .5f * sin(col*117.3f + t*8f)
            val d = (u-pulse)*12f
            val amplitude = (1f-tail) * h * (.88f+.12f*sin(t*5 + u*38)) + tail*.22f*exp(-d*d)
            val energy = amplitude.coerceIn(0f,1f)
            val rows = 1.1f + (crest/step) * energy * (1.25f + .7f*sparkle)
            if (energy > .28f && sparkle > .84f) {
                val height = (rows + 1f + 3f * sparkle) * step
                drawCircle(tint.copy(alpha = energy * (sparkle - .84f) * 3.5f), step*.16f,
                    Offset(x, bottom-height))
            }
            val bright = tones?.ink ?: if (dark) Color.White else Color(0xFF124061)
            for (row in 0..ceil(rows).toInt()) {
                val y = row/rows
                val alpha = (1f-y).coerceIn(0f,1f) * (.25f+.75f*energy) * (1f-tail+tail*exp(-d*d))
                if (alpha < .025f) continue
                drawCircle(lerp(tint, bright, (1f-y)*energy*.88f).copy(alpha=alpha), step*(.21f+.15f*alpha),
                    Offset(x, bottom-row*step))
            }
        }
    }
}
