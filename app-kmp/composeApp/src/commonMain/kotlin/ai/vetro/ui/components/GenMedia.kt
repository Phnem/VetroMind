package ai.vetro.ui.components

import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.PendingQuote
import ai.vetro.copyPicture
import ai.vetro.model.GenBlock
import ai.vetro.model.GenProgress
import ai.vetro.model.SpaceFile
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.videoPoster
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.sin

// A photo or a video the assistant makes. While it is being made the card is a dark plate of the final proportions
// with slow waves and rising dots in the accent colour; when the file is ready the plate dissolves into it.

/** What a card shows: the live job, or the saved block of a finished one. */
internal class GenShot(
    val aspect: Float,
    val video: Boolean,
    val prompt: String,
    val seed: Long,
    val path: String?,
    val live: GenProgress?,
    val saved: GenBlock?,
)

internal fun GenProgress.shot() = GenShot(aspect, isVideo, prompt, seed, path?.takeIf { it.isNotBlank() }, this, null)
internal fun GenBlock.shot() = GenShot(aspect, isVideo, prompt, seed, path.takeIf { it.isNotBlank() }, null, this)

/** How far along the whole job is, 0..1. Null while nobody can tell (preparing, downloading the engine or the model). */
internal fun genOverall(g: GenProgress): Float? = when (g.stage) {
    "loading" -> .12f * (g.progress ?: 0f)
    "encoding" -> .12f
    "sampling" -> .15f + .75f * (g.progress ?: 0f)
    "decoding" -> .90f + .07f * (g.progress ?: 0f)
    "saving" -> .98f
    "done" -> 1f
    else -> null
}.takeIf { g.status == "run" || g.status == "done" }

internal fun genTitle(g: GenProgress): String = g.detail.takeIf { it.isNotBlank() } ?: when (g.stage) {
    "download" -> "Скачиваю"
    "loading" -> "Загружаю модель"
    "encoding" -> "Читаю описание"
    "sampling" -> if (g.isVideo) "Снимаю" else "Рисую"
    "decoding" -> "Собираю результат"
    "saving" -> "Сохраняю"
    "done" -> "Готово"
    else -> "Готовлю"
}

private const val TAU = (2 * PI).toFloat()
private fun frac(x: Float) = x - floor(x)

private val plate = Color(0xFF0B0E13)

/** The accent of the app, lifted a little on the light theme so it still shows on the dark plate. */
@Composable
private fun genAccent(): Color {
    val colors = LocalVetroColors.current
    return if (colors.isDark) colors.accentDecorative else lerp(colors.accentDecorative, Color.White, .3f)
}

/** A steady pseudo-random number in 0..1 for each [i] and [salt], so the dots scatter but never jump between frames. */
private fun scatter(i: Int, salt: Float) = frac(sin(i * 12.9898f + salt * 78.233f) * 43758.547f)

private class Tool(val icon: ImageVector, val label: String, val danger: Boolean = false, val act: () -> Unit)

@Composable
internal fun GenMediaCard(shot: GenShot) {
    val colors = LocalVetroColors.current
    val chat = LocalChatActions.current
    val message = LocalMessage.current
    val space = message.space
    val files = rememberFileActions(space)
    val scope = rememberCoroutineScope()
    val live = shot.live
    val path = shot.path
    val finished = path != null && (live == null || live.status == "done")
    val broken = live != null && (live.status == "error" || live.status == "cancelled")

    val picture = if (finished && !shot.video) rememberPicture("gen/$space/$path") { it.spaceBytes(space, path!!) } else null
    val poster = if (finished && shot.video) rememberPoster("gen/$space/$path", files, path!!) else null
    val ready = finished && (picture?.picture != null || poster?.done == true)
    val reveal by animateFloatAsState(
        if (ready) 1f else 0f,
        tween(if (live != null) 1300 else 450, easing = FastOutSlowInEasing), label = "genReveal",
    )
    val overall = live?.let(::genOverall)
    val level by animateFloatAsState(overall ?: .08f, tween(700, easing = FastOutSlowInEasing), label = "genLevel")
    var confirming by remember { mutableStateOf(false) }

    Column(Modifier.fillMaxWidth(), verticalArrangement = spacedBy(6.dp)) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val width = minOf(maxWidth, 560.dp, 460.dp * shot.aspect)
            Box(Modifier.width(width).aspectRatio(shot.aspect).clip(RoundedCornerShape(18.dp)).background(plate)) {
                // The result, under the plate.
                val open = if (path != null && ready) Modifier.clickable(remember { MutableInteractionSource() }, null) {
                    files.open(SpaceFile(path, mime = mimeFor(path)))
                } else Modifier
                val image = picture?.picture ?: poster?.bitmap
                if (image != null) Image(image, shot.prompt, Modifier.fillMaxSize().then(open), contentScale = ContentScale.Crop)
                else if (ready) Box(Modifier.fillMaxSize().then(open))
                if (ready && shot.video) PlayBadge(Modifier.align(Alignment.Center))

                // The plate: waves, dots, the numbers.
                if (reveal < .999f) Box(Modifier.matchParentSize().graphicsLayer { alpha = 1f - reveal }) {
                    GenWaves(level, Modifier.matchParentSize())
                    when {
                        broken -> Text(
                            if (live?.status == "cancelled") "Остановлено" else live?.error?.takeIf { it.isNotBlank() } ?: "Не получилось создать",
                            Modifier.align(Alignment.Center).padding(24.dp), color = Color.White.copy(.82f), fontSize = 14.sp, textAlign = TextAlign.Center,
                        )
                        live != null -> GenNumbers(live, overall, Modifier.align(Alignment.BottomCenter))
                        else -> Unit
                    }
                }

                // Download, change, copy, delete.
                if (shot.live == null && ready && path != null) {
                    val file = SpaceFile(path, mime = mimeFor(path))
                    val tools = if (confirming) listOf(
                        Tool(MindIcons.Check, "Да, удалить", danger = true) {
                            confirming = false
                            val client = chat.client
                            if (client == null) chat.notify("Нет связи с компьютером")
                            else scope.launch {
                                runCatching { client.deleteGenerated(space, path) }
                                    .onSuccess { chat.notify(if (shot.video) "Видео удалено" else "Картинка удалена"); chat.refresh() }
                                    .onFailure { chat.notify(it.message ?: "Не получилось удалить") }
                            }
                        },
                        Tool(MindIcons.Close, "Не удалять") { confirming = false },
                    ) else listOfNotNull(
                        Tool(MindIcons.Download, "Скачать") { files.download(file) },
                        Tool(MindIcons.Edit, "Изменить") {
                            chat.quote(PendingQuote(
                                messageId = message.id.orEmpty(), excerpt = shot.prompt.trim().take(1200),
                                section = if (shot.video) "Видео" else "Изображение",
                                contextSnippet = "gen:$path|seed:${shot.seed}",
                            ))
                            chat.notify("Напишите, что изменить")
                        },
                        if (shot.video) null else Tool(MindIcons.Copy, "Копировать картинку") {
                            scope.launch {
                                val ok = withContext(Dispatchers.IO) { runCatching { copyPicture(files.copy(file), file.mime) }.getOrDefault(false) }
                                chat.notify(if (ok) "Картинка скопирована" else "Не получилось скопировать")
                            }
                        },
                        Tool(MindIcons.Trash, "Удалить") { confirming = true },
                    )
                    Row(
                        Modifier.align(Alignment.TopEnd).padding(8.dp).graphicsLayer { alpha = reveal }
                            .background(Color.Black.copy(.5f), RoundedCornerShape(50)).padding(horizontal = 3.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (confirming) Text("Удалить?", Modifier.padding(start = 10.dp, end = 2.dp), color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                        for (tool in tools) VetroIconAction(
                            tool.icon, tool.label, tool.act, tint = if (tool.danger) Color(0xFFFF7A70) else Color.White,
                            size = 34.dp, iconSize = 17.dp, shape = CircleShape,
                        )
                    }
                }
            }
        }
        val saved = shot.saved
        if (saved != null && ready) {
            val seconds = if (saved.isVideo && saved.fps > 0) " · ${"%.1f".format(saved.frames.toFloat() / saved.fps)} с" else ""
            val took = if (saved.ms > 0) " · создано за ${saved.ms / 1000} с" else ""
            Text("${saved.width}×${saved.height}$seconds$took", color = colors.textMuted, fontSize = 12.sp)
        }
    }
}

@Composable
private fun PlayBadge(modifier: Modifier) {
    Box(modifier.size(56.dp).background(Color.Black.copy(.45f), CircleShape), contentAlignment = Alignment.Center) {
        Icon(Icons.Outlined.PlayArrow, "Воспроизвести", Modifier.size(30.dp), tint = Color.White)
    }
}

@Composable
private fun GenNumbers(g: GenProgress, overall: Float?, modifier: Modifier) {
    val shown = overall ?: if (g.stage == "download") g.progress else null
    Box(modifier.fillMaxWidth().background(Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(.55f))))) {
        Column(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 28.dp, bottom = 14.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            if (shown != null) Text("${(shown * 100).toInt().coerceIn(0, 100)}%", color = Color.White, fontSize = 30.sp, fontWeight = FontWeight.SemiBold)
            Text(genTitle(g), color = Color.White.copy(.78f), fontSize = 13.sp, textAlign = TextAlign.Center, maxLines = 2)
        }
        if (shown != null) {
            val accent = genAccent()
            Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(3.dp).background(Color.White.copy(.12f))) {
                val width by animateFloatAsState(shown.coerceIn(0f, 1f), tween(500), label = "genBar")
                Box(Modifier.fillMaxWidth(width).fillMaxHeight().background(Brush.horizontalGradient(listOf(accent, lerp(accent, Color.White, .8f)))))
            }
        }
    }
}

/** Slow waves in shades of the accent colour that grow lighter toward white, and dots that drift up through them. */
@Composable
private fun GenWaves(level: Float, modifier: Modifier) {
    val accent = genAccent()
    val t by rememberInfiniteTransition(label = "genWaves").animateFloat(
        0f, 1f, infiniteRepeatable(tween(12_000, easing = LinearEasing)), label = "phase",
    )
    Canvas(modifier) {
        val w = size.width
        val h = size.height
        drawRect(Brush.verticalGradient(listOf(Color(0xFF06080B), Color(0xFF111620))))
        drawRect(Brush.radialGradient(
            listOf(accent.copy(.20f), Color.Transparent),
            center = Offset(w * (.5f + .12f * sin(TAU * t)), h * (.25f + .6f * level)), radius = w * .75f,
        ))
        for (layer in 0 until 4) {
            val shade = lerp(accent, Color.White, layer / 3f * .85f)
            val base = h * (.90f - .52f * level) + layer * h * .03f
            val amp = h * (.028f + .012f * layer)
            val turns = 1.1f + .45f * layer
            val drift = (if (layer % 2 == 0) 1 else -1) * (1 + layer)
            val step = w / 56f
            val path = Path().apply {
                moveTo(0f, h)
                var x = 0f
                while (x <= w + step) {
                    lineTo(x, base + amp * sin(TAU * (x / w * turns + t * drift)))
                    x += step
                }
                lineTo(w + step, h)
                close()
            }
            drawPath(path, Brush.verticalGradient(
                listOf(shade.copy(alpha = .55f - .07f * layer), shade.copy(alpha = .05f)), startY = base - amp, endY = h,
            ))
        }
        for (i in 0 until 46) {
            val rx = scatter(i, 1f)
            val ry = scatter(i, 2f)
            val y = frac(ry - t * (1 + i % 2)) * h
            val x = rx * w + sin(TAU * (t * (1 + i % 3) + rx)) * w * .015f
            val twinkle = .5f + .5f * sin(TAU * (t * 2 + ry))
            val edge = (1f - abs(y / h - .5f) * 1.8f).coerceIn(0f, 1f)
            drawCircle(
                lerp(accent, Color.White, scatter(i, 3f) * .9f).copy(alpha = (.2f + .65f * twinkle) * edge),
                radius = (1.2f + scatter(i, 4f) * 2.6f) * density, center = Offset(x, y),
            )
        }
    }
}

private class Poster(val bitmap: ImageBitmap?, val done: Boolean)

private val posters = object : LinkedHashMap<String, ImageBitmap>(8, .75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, ImageBitmap>) = size > 8
}

/** The first frame of a video, where the device can read one. [Poster.done] is true once it is known whether there is one. */
@Composable
private fun rememberPoster(key: String, files: FileActions, path: String): Poster =
    produceState(Poster(posters[key], posters[key] != null), key) {
        if (value.done) return@produceState
        val frame = runCatching { videoPoster(files.copy(SpaceFile(path, mime = mimeFor(path)))) }.getOrNull()
        if (frame != null) posters[key] = frame
        value = Poster(frame, true)
    }.value
