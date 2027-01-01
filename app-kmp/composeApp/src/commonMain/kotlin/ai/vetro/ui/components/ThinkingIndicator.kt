package ai.vetro.ui.components

import ai.vetro.ui.design.Text
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.*
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.*

private const val TAU = (2 * PI).toFloat()
private fun wave(t: Float, shift: Float = 0f) = (sin((t + shift) * TAU) + 1) / 2

/** Each one draws itself for a moment [t] of an endless two-second loop, in [ink] at full strength and fainter where it rests. */
private val indicators: List<DrawScope.(t: Float, ink: Color) -> Unit> = listOf(
    // Three dots pass a hop along
    { t, ink -> repeat(3) { i ->
        val hop = max(0f, sin((t * 2 - i * .13f) * TAU))
        drawCircle(ink, size.height * .13f, Offset(size.width * (.2f + .3f * i), size.height * (.66f - .34f * hop)), alpha = .45f + .55f * hop)
    } },
    // Equaliser
    { t, ink -> repeat(4) { i ->
        val h = size.height * (.22f + .62f * wave(t * 2, i * .19f))
        drawLine(ink, Offset(size.width * (.17f + .22f * i), (size.height - h) / 2), Offset(size.width * (.17f + .22f * i), (size.height + h) / 2), size.width * .11f, StrokeCap.Round)
    } },
    // Two moons on one orbit
    { t, ink ->
        drawCircle(ink, size.width * .36f, alpha = .16f, style = Stroke(size.width * .07f))
        repeat(2) { i -> val a = (t + i * .5f) * TAU; drawCircle(ink, size.width * (.12f - .03f * i), center + Offset(cos(a), sin(a)) * (size.width * .36f)) }
    },
    // Spark that breathes
    { t, ink ->
        val r = size.width * (.3f + .16f * wave(t * 1.5f))
        rotate(t * 90f) {
            drawPath(Path().apply {
                moveTo(center.x, center.y - r)
                repeat(4) { i ->
                    val a = -PI.toFloat() / 2 + (i + 1) * PI.toFloat() / 2
                    quadraticTo(center.x, center.y, center.x + cos(a) * r, center.y + sin(a) * r)
                }
                close()
            }, ink)
        }
    },
    // Figure eight with a tail
    { t, ink -> repeat(9) { i ->
        val a = (t - i * .022f) * TAU
        drawCircle(ink, size.width * (.1f - .007f * i), center + Offset(sin(a) * size.width * .4f, sin(2 * a) * size.height * .22f), alpha = 1f - i * .1f)
    } },
    // Tiles lighting up around a square
    { t, ink -> repeat(9) { i ->
        val order = listOf(0, 1, 2, 5, 8, 7, 6, 3).indexOf(i)
        val glow = if (order < 0) .2f else 1f - ((t * 8 - order + 8) % 8) / 8
        val s = size.width * .22f
        drawRoundRect(ink, Offset(size.width * (.11f + .28f * (i % 3)), size.height * (.11f + .28f * (i / 3))), Size(s, s), CornerRadius(s * .3f), alpha = .16f + .84f * glow * glow)
    } },
    // Pendulum row
    { t, ink -> repeat(5) { i ->
        val y = size.height * (.5f + .3f * sin((t * 1.5f - i * .1f) * TAU))
        drawCircle(ink, size.width * .075f, Offset(size.width * (.12f + .19f * i), y), alpha = .5f + .5f * wave(t * 1.5f, -i * .1f))
    } },
    // Arc that chases its own end
    { t, ink ->
        val box = Size(size.width * .76f, size.height * .76f)
        val sweep = 40f + 230f * wave(t)
        drawArc(ink, t * 720f - sweep / 2, sweep, false, Offset(size.width * .12f, size.height * .12f), box, style = Stroke(size.width * .11f, cap = StrokeCap.Round))
    },
    // Ripples
    { t, ink -> repeat(3) { i ->
        val p = (t + i / 3f) % 1f
        drawCircle(ink, size.width * (.08f + .4f * p), alpha = (1 - p) * (1 - p), style = Stroke(size.width * .07f))
    } },
    // Lines being written
    { t, ink -> repeat(3) { i ->
        val p = ((t * 1.4f - i * .22f + 1f) % 1f * 1.6f).coerceAtMost(1f)
        val y = size.height * (.25f + .25f * i)
        val full = size.width * (if (i == 2) .5f else .78f)
        drawLine(ink, Offset(size.width * .11f, y), Offset(size.width * .11f + full, y), size.height * .1f, StrokeCap.Round, alpha = .16f)
        drawLine(ink, Offset(size.width * .11f, y), Offset(size.width * .11f + full * p, y), size.height * .1f, StrokeCap.Round)
    } },
)

private val phrases = mapOf(
    "starting" to listOf("Готовлю модель", "Поднимаю модель", "Загружаю веса"),
    "reading" to listOf("Читаю запрос", "Изучаю вводные", "Вникаю в задачу"),
    "thinking" to listOf("Думаю", "Взвешиваю варианты", "Прикидываю решение", "Проверяю догадку", "Собираю мысль"),
    "writing" to listOf("Пишу", "Формулирую", "Складываю ответ"),
    "tool" to listOf("Работаю", "Выполняю шаг", "Делаю"),
)

/** The word for a state. It changes with [turn], so a long wait does not look frozen. */
internal fun thinkingPhrase(status: String, turn: Int): String = phrases[status].orEmpty().ifEmpty { phrases.getValue("thinking") }.let { it[turn.mod(it.size)] }

/** A small living sign next to a word. [seed] picks which of the ten is shown, so a new stage looks new. */
@Composable
internal fun ThinkingIndicator(label: String, seed: Int, modifier: Modifier = Modifier, detail: String? = null) {
    val c = LocalVetroColors.current
    val still = rememberCoroutineScope().coroutineContext[MotionDurationScale]?.scaleFactor == 0f
    val loop = rememberInfiniteTransition(label = "thinking")
    val t = loop.animateFloat(0f, 1f, infiniteRepeatable(tween(2400, easing = LinearEasing)), label = "t")
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(11.dp)) {
        AnimatedContent(seed.mod(indicators.size), transitionSpec = { fadeIn(MotionTokens.easeEnter()) togetherWith fadeOut(MotionTokens.easeExit()) }, label = "which") { which ->
            Canvas(Modifier.size(24.dp)) { indicators[which](this, if (still) .2f else t.value, c.accentDecorative) }
        }
        AnimatedContent(label, transitionSpec = {
            (slideInVertically(MotionTokens.springSurface()) { it / 3 } + fadeIn(MotionTokens.easeEnter())) togetherWith fadeOut(MotionTokens.easeExit())
        }, label = "word") { Text(it, color = c.textSecondary, fontSize = 14.sp) }
        if (detail != null) Text(detail, color = c.textMuted, fontSize = 13.sp)
    }
}
