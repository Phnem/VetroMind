package ai.vetro.ui.components

import ai.vetro.SoundPlayer
import ai.vetro.model.ShowBlock
import ai.vetro.model.ShowPack
import ai.vetro.model.ShowState
import ai.vetro.model.SpaceFile
import ai.vetro.model.StepsSummary
import ai.vetro.net.VetroHostClient
import ai.vetro.openSound
import ai.vetro.soundWantsWav
import ai.vetro.speechLang
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.card
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.screens.CollectionSheet
import ai.vetro.ui.screens.LocalSheetDismiss
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.motion.vetroClickable
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/*
 * "Two hosts": an answer retold as a conversation and read aloud by two voices. The host does the work; here are the
 * button under the answer, the sheet that offers the voices, the pill with the stage and the player in the chat.
 */

private const val FAST_ENOUGH = 15.0
private const val LONG_ENOUGH = 180
private const val BLOCKS_ENOUGH = 4
private const val BLOCK_WORDS = 12

private val fence = Regex("(?s)```.*?(?:```|$)")
private val stepsFence = Regex("""(?ms)^```vetro-steps\n(.*?)\n```""")
private val word = Regex("""\p{L}[\p{L}\p{N}'’-]*""")
private val cloudModel = Regex("^(api|vast|runpod|tpu|colab):")

/** Whether an answer is worth a conversation, and its model fast enough to write one. Otherwise there is no button. */
internal fun worthShow(content: String, modelId: String?): Boolean {
    if ("```vetro-show" in content) return false
    val quick = modelId != null && cloudModel.containsMatchIn(modelId) || (answerSpeed(content) ?: 0.0) > FAST_ENOUGH
    if (!quick) return false
    val blocks = fence.replace(readable(content), "\n\n").split(Regex("\n\\s*\n"))
        .map { block -> block.lines().filterNot { it.trimStart().startsWith("#") || it.trimStart().startsWith("|") }.joinToString("\n") }
        .map { word.findAll(it).count() }
    return blocks.sum() >= LONG_ENOUGH || blocks.count { it >= BLOCK_WORDS } >= BLOCKS_ENOUGH
}

private fun answerSpeed(content: String): Double? = stepsFence.find(content)
    ?.let { runCatching { blockJson.decodeFromString<StepsSummary>(it.groupValues[1]).tps }.getOrNull() }

/** The one recording that sounds. A second one started pauses nothing by itself: it takes the place of the first. */
@Stable
internal class ShowPlayer(private val scope: CoroutineScope) {
    var path by mutableStateOf<String?>(null); private set
    var loading by mutableStateOf(false); private set
    var playing by mutableStateOf(false); private set
    var position by mutableLongStateOf(0L); private set
    var length by mutableLongStateOf(0L); private set
    private var sound: SoundPlayer? = null
    private var work: Job? = null

    fun toggle(block: ShowBlock, client: VetroHostClient?, failed: (String?) -> Unit) {
        val ready = sound
        if (block.path == path && (ready != null || loading)) {
            if (ready == null) return close()
            if (ready.playing) return pause()
            if (ready.position >= ready.length - 60) ready.seek(0)
            ready.play()
            return follow(ready)
        }
        close()
        if (client == null) return failed(null)
        path = block.path
        length = block.ms
        loading = true
        work = scope.launch {
            try {
                val bytes = if (soundWantsWav) client.showAudio(block.chat, block.path) else client.spaceBytes(block.chat, block.path)
                val opened = openSound(bytes)
                // The chat may have been left while the recording was on its way.
                if (path != block.path) return@launch opened.close()
                sound = opened
                length = opened.length
                opened.play()
                loading = false
                follow(opened)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                close()
                failed(e.message)
            }
        }
    }

    private fun follow(now: SoundPlayer) {
        work = scope.launch {
            // The sound card starts a moment after it was asked to.
            playing = true
            delay(150)
            while (sound === now && now.playing) {
                position = now.position
                delay(60)
            }
            if (sound === now) {
                position = now.position
                playing = false
            }
        }
    }

    fun pause() {
        sound?.pause()
        playing = false
    }

    fun seek(to: Long) {
        sound?.seek(to)
        position = to
    }

    fun close() {
        work?.cancel()
        sound?.close()
        sound = null; path = null; loading = false; playing = false; position = 0
    }
}

/** What the host is doing about a conversation, and what the person is asked before it starts. */
@Stable
internal class ShowDesk(private val scope: CoroutineScope, private val notify: (String) -> Unit, private val finished: (ShowState) -> Unit) {
    class Offer(val chat: String, val message: String, val pack: ShowPack)

    val player = ShowPlayer(scope)
    var client by mutableStateOf<VetroHostClient?>(null); private set
    var job by mutableStateOf<ShowState?>(null); private set
    var offer by mutableStateOf<Offer?>(null)
    var stopping by mutableStateOf(false); private set
    private var asking = false
    private var watch: Job? = null

    /** The link to the host came or went. A conversation started earlier, or on another device, is picked up. */
    suspend fun link(host: VetroHostClient?) {
        client = host ?: return
        val now = try { host.show() } catch (e: CancellationException) { throw e } catch (_: Exception) { return }
        if (now?.active == true || job != null && now != null) { job = now; follow(host) } else job = null
    }

    fun ask(chat: String, message: String, lang: String) {
        val host = client ?: return
        if (asking) return
        asking = true
        scope.launch {
            try {
                val pack = host.showPack(lang)
                if (pack.status == "ready") begin(host, chat, message, lang) else offer = Offer(chat, message, pack)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                notify(e.message.orEmpty())
            } finally {
                asking = false
            }
        }
    }

    /** The voices have arrived: what was asked for starts by itself. */
    fun accept(taken: Offer) = ask(taken.chat, taken.message, taken.pack.lang)

    private suspend fun begin(host: VetroHostClient, chat: String, message: String, lang: String) {
        job = host.startShow(chat, message, lang)
        stopping = false
        follow(host)
    }

    private fun follow(host: VetroHostClient) {
        watch?.cancel()
        watch = scope.launch {
            while (true) {
                val now = job ?: return@launch
                if (!now.active) break
                delay(700)
                try {
                    val fresh = host.show()
                    // The host was restarted meanwhile: it does not remember the work.
                    if (fresh == null || fresh.id != now.id) { job = null; return@launch }
                    job = fresh
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    delay(2000)
                }
            }
            val end = job ?: return@launch
            job = null
            stopping = false
            if (end.status == "error") notify(end.error.orEmpty())
            if (end.status == "done") finished(end)
        }
    }

    fun stop() {
        val host = client ?: return
        val now = job ?: return
        if (stopping) return
        stopping = true
        scope.launch {
            try { host.stopShow(now.id) }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { stopping = false; notify(e.message.orEmpty()) }
        }
    }
}

/** The button under an answer, next to "copy". */
@Composable
internal fun ShowButton(desk: ShowDesk, content: String, modelId: String?) {
    val message = LocalMessage.current
    val id = message.id ?: return
    if (desk.client == null || desk.job?.messageId == id) return
    val strings = vetroStrings()
    if (!remember(content, modelId) { worthShow(content, modelId) }) return
    VetroIconAction(MindIcons.Hosts, if (strings.langCode == "en") "Two hosts" else "Разговор двух ведущих",
        { desk.ask(message.space, id, speechLang(fence.replace(readable(content), ""), strings.langCode)) },
        size = 28.dp, iconSize = 16.dp, tint = LocalVetroColors.current.textMuted)
}

@Composable
internal fun ShowPackSheet(desk: ShowDesk, offer: ShowDesk.Offer, notify: (String) -> Unit) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    var pack by remember(offer) { mutableStateOf(offer.pack) }
    var pending by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val client = desk.client
    fun size(bytes: Long) = formatSize(bytes).let { if (en) it.replace(',', '.').replace("ГБ", "GB").replace("МБ", "MB").replace("КБ", "KB").replace("Б", "B") else it }
    CollectionSheet(if (en) "Two hosts" else "Разговор двух ведущих", { if (desk.offer === offer) desk.offer = null }) {
        val dismiss = LocalSheetDismiss.current
        fun act(block: suspend (VetroHostClient) -> Unit) {
            if (pending || client == null) return
            pending = true
            scope.launch {
                try { block(client) }
                catch (e: CancellationException) { throw e }
                catch (e: Exception) { notify(e.message.orEmpty()) }
                finally { pending = false }
            }
        }
        LaunchedEffect(pack.status) {
            while (pack.status == "downloading") {
                delay(500)
                try { client?.let { pack = it.showPack(pack.lang) } }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { delay(2000) }
            }
            if (pack.status == "ready") { desk.accept(offer); dismiss() }
        }
        val russian = pack.lang == "ru"
        if (pack.status == "downloading") {
            val share = (pack.downloaded.toFloat() / pack.total.coerceAtLeast(1)).coerceIn(0f, .999f)
            Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
                Text(if (en) "Downloading voices…" else "Скачиваю голоса…", color = c.textPrimary)
                Text("${(share * 100).toInt()}%", color = c.textPrimary)
            }
            ProgressTrack(share, Modifier.fillMaxWidth())
            Text("${size(pack.downloaded)} / ${size(pack.total)}   ·   ${size(pack.speed)}/${if (en) "s" else "с"}", color = c.textSecondary, fontSize = 13.sp)
            VetroSecondaryButton(if (en) "Cancel" else "Отменить", { act { it.cancelShowPack(pack.lang); dismiss() } },
                Modifier.fillMaxWidth(), enabled = !pending, height = 46.dp)
        } else {
            Text(
                if (en) "Two hosts discuss this answer, and the recording appears under it. This needs the ${if (russian) "Russian" else "English"} voice pack."
                else "Двое ведущих обсудят этот ответ, запись появится под ним. Для этого нужен пакет голосов: ${if (russian) "русский" else "английский"}.",
                color = c.textSecondary, lineHeight = 21.sp,
            )
            Text(
                size((pack.total - pack.downloaded).coerceAtLeast(0)) + "   ·   " + when {
                    pack.baseReady -> if (en) "voices only, the speech model is already here" else "только голоса, модель речи уже скачана"
                    else -> if (en) "${pack.quant}, chosen for this PC" else "${pack.quant}, подобрано для этого ПК"
                },
                color = c.textPrimary, fontSize = 14.sp,
            )
            pack.error?.let { Text(it, color = c.danger, fontSize = 14.sp) }
            VetroPrimaryButton(
                when {
                    pack.error != null -> if (en) "Retry" else "Повторить"
                    else -> if (en) "Download" else "Скачать"
                }, { act { pack = it.startShowPack(pack.lang) } }, Modifier.fillMaxWidth(), enabled = !pending, height = 48.dp,
            )
            VetroSecondaryButton(if (en) "Not now" else "Не сейчас", dismiss, Modifier.fillMaxWidth(), height = 44.dp)
        }
    }
}

/** Floats over the chat while a conversation is being made: the stage, and a stop button inside the progress ring. */
@Composable
internal fun ShowPill(desk: ShowDesk, modifier: Modifier = Modifier) {
    val c = LocalVetroColors.current
    val en = vetroStrings().langCode == "en"
    val job = desk.job
    // The pill keeps its words while it slides away.
    var last by remember { mutableStateOf(job ?: ShowState()) }
    LaunchedEffect(job) { if (job != null) last = job }
    AnimatedVisibility(
        job != null, modifier,
        enter = fadeIn(tween(MotionTokens.EaseEnterMillis)) + slideInVertically(MotionTokens.barReveal()) { -it },
        exit = fadeOut(tween(MotionTokens.EaseExitMillis)) + slideOutVertically(MotionTokens.springExit()) { -it },
    ) {
        val now = job ?: last
        Row(
            Modifier.card(CircleShape, c.surfaceElevated.copy(alpha = .97f)).heightIn(min = 44.dp).padding(start = 18.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(6.dp),
        ) {
            val words = when {
                desk.stopping -> if (en) "Stopping…" else "Останавливаю…"
                now.stage == "script" -> if (en) "1 of 3 · Writing the script" else "1 из 3 · Обработка"
                now.stage == "voice" -> (if (en) "2 of 3 · Voicing" else "2 из 3 · Озвучка") + if (now.lines > 0) "  ${now.line}/${now.lines}" else ""
                else -> if (en) "3 of 3 · Packing" else "3 из 3 · Упаковка"
            }
            Text(words, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = c.textPrimary, fontSize = 13.sp, maxLines = 1)
            StopRing(now.progress, !desk.stopping, if (en) "Stop" else "Остановить", desk::stop)
        }
    }
}

/** The arc is as long as the work is done; it also turns, so a long step does not look like a stuck one. */
@Composable
private fun StopRing(progress: Float, enabled: Boolean, label: String, stop: () -> Unit) {
    val c = LocalVetroColors.current
    val share by animateFloatAsState(progress.coerceIn(.06f, 1f), MotionTokens.springObject(), label = "showShare")
    val turn by rememberInfiniteTransition(label = "showTurn").animateFloat(0f, 360f, infiniteRepeatable(tween(2400, easing = LinearEasing)), label = "turn")
    Box(Modifier.size(44.dp).vetroClickable(shape = CircleShape, enabled = enabled, onClick = stop)
        .semantics { contentDescription = label; stateDescription = "${(progress * 100).toInt()}%" }, Alignment.Center) {
        Canvas(Modifier.size(28.dp).graphicsLayer { rotationZ = turn }) {
            val line = Stroke(2.5.dp.toPx(), cap = StrokeCap.Round)
            val box = Size(size.width - line.width, size.height - line.width)
            val at = Offset(line.width / 2, line.width / 2)
            drawArc(c.textMuted.copy(alpha = .28f), 0f, 360f, false, at, box, style = line)
            drawArc(c.accentText, -90f, 360f * share, false, at, box, style = line)
        }
        Canvas(Modifier.size(9.dp)) { drawRoundRect(c.textPrimary, cornerRadius = CornerRadius(2.dp.toPx())) }
    }
}

/** The finished recording under its answer. */
@Composable
internal fun ShowCard(block: ShowBlock) {
    val c = LocalVetroColors.current
    val chat = LocalChatActions.current
    val en = vetroStrings().langCode == "en"
    val scope = rememberCoroutineScope()
    val files = rememberFileActions(block.chat)
    val own = remember { ShowPlayer(scope) }
    val player = chat.shows?.player ?: own
    val mine = player.path == block.path
    var confirming by remember { mutableStateOf(false) }
    val length = (if (mine) player.length else block.ms).coerceAtLeast(1)
    val at = if (mine) player.position.coerceIn(0, length) else 0
    fun lost(reason: String?) = chat.notify(reason ?: if (en) "No link to the PC" else "Нет связи с компьютером")

    Column(Modifier.widthIn(max = 460.dp).fillMaxWidth().card(RoundedCornerShape(if (isNext) 24.dp else 18.dp), c.surfaceElevated)
        .padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(10.dp)) {
            val sounding = mine && player.playing
            VetroIconAction(if (sounding) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                if (sounding) { if (en) "Pause" else "Пауза" } else if (en) "Play" else "Слушать",
                { player.toggle(block, chat.client, ::lost) }, size = 48.dp, iconSize = 30.dp, shape = CircleShape,
                enabled = !(mine && player.loading))
            Column(Modifier.weight(1f)) {
                Text(if (en) "Two hosts" else "Два ведущих", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
                Text(when {
                    mine && player.loading -> if (en) "Loading…" else "Загрузка…"
                    mine -> "${clock(at)} / ${clock(length)}"
                    else -> clock(length)
                }, color = c.textSecondary, fontSize = 13.sp)
            }
            if (confirming) {
                VetroIconAction(MindIcons.Check, if (en) "Yes, delete" else "Да, удалить", {
                    confirming = false
                    val client = chat.client
                    if (client == null) lost(null) else scope.launch {
                        try {
                            client.deleteGenerated(block.chat, block.path)
                            if (player.path == block.path) player.close()
                            chat.notify(if (en) "Recording deleted" else "Запись удалена")
                            chat.refresh()
                        } catch (e: CancellationException) { throw e }
                        catch (e: Exception) { lost(e.message) }
                    }
                }, size = 36.dp, iconSize = 18.dp, tint = c.danger)
                VetroIconAction(MindIcons.Close, if (en) "Keep" else "Не удалять", { confirming = false }, size = 36.dp, iconSize = 17.dp, tint = c.textMuted)
            } else {
                VetroIconAction(MindIcons.Download, if (en) "Download" else "Скачать", { files.download(SpaceFile(block.path, mime = mimeFor(block.path))) },
                    size = 36.dp, iconSize = 18.dp, tint = c.textMuted)
                VetroIconAction(MindIcons.Trash, if (en) "Delete" else "Удалить", { confirming = true }, size = 36.dp, iconSize = 18.dp, tint = c.textMuted)
            }
        }
        ReaderSlider(at.toFloat(), { if (mine) player.seek(it.toLong()) }, 0f..length.toFloat(), label = if (en) "Position" else "Место в записи")
    }
}

internal fun clock(ms: Long): String = "${ms / 60_000}:" + (ms / 1000 % 60).toString().padStart(2, '0')
