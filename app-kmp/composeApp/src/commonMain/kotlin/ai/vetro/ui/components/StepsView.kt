package ai.vetro.ui.components

import ai.vetro.model.AgentRun
import ai.vetro.model.AgentStep
import ai.vetro.model.SpaceFile
import ai.vetro.model.StepsSummary
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private fun iconOf(kind: String): ImageVector = when (kind) {
    "say" -> MindIcons.Chat
    "think" -> MindIcons.Spark
    "read" -> MindIcons.File
    "list" -> Icons.Outlined.FolderOpen
    "search" -> MindIcons.Search
    "write" -> Icons.Outlined.NoteAdd
    "edit" -> MindIcons.Edit
    "delete" -> MindIcons.Trash
    "command" -> Icons.Outlined.Terminal
    "web" -> Icons.Outlined.Public
    "ask" -> Icons.Outlined.Quiz
    "compact", "forget" -> Icons.Outlined.Compress
    "engine" -> MindIcons.System
    else -> MindIcons.Check
}

internal fun formatDuration(ms: Long): String = when {
    ms < 950 -> "%.1f с".format(java.util.Locale.ROOT, ms / 1000.0).replace('.', ',')
    ms < 60_000 -> "${(ms + 500) / 1000} с"
    ms < 3_600_000 -> "${ms / 60_000} мин" + (ms % 60_000 / 1000).let { if (it > 0) " $it с" else "" }
    else -> "${ms / 3_600_000} ч ${ms % 3_600_000 / 60_000} мин"
}

internal fun plural(n: Int, one: String, few: String, many: String) = when {
    n % 100 in 11..14 -> many
    n % 10 == 1 -> one
    n % 10 in 2..4 -> few
    else -> many
}

/** What is happening right now: finished steps as chips on a rail, then the living line. */
@Composable
internal fun LiveSteps(run: AgentRun, think: String, writing: Boolean) {
    val c = LocalVetroColors.current
    var all by remember(run.id) { mutableStateOf(false) }
    val steps = run.steps
    val hidden = if (all) 0 else (steps.size - 5).coerceAtLeast(0)
    Column {
        if (hidden > 0) Text("Ещё $hidden ${plural(hidden, "шаг", "шага", "шагов")} выше", color = c.accentText, fontSize = 13.sp,
            modifier = Modifier.vetroClickable(CircleShape, hoverColor = c.fillHover) { all = true }.padding(horizontal = 8.dp, vertical = 7.dp))
        steps.drop(hidden).forEachIndexed { i, step ->
            key(step.id) { Appear { StepRow(step, last = i + hidden == steps.lastIndex) } }
        }
        if (run.status != "waiting" && !run.finished) {
            // The sign changes with every stage and once in a while during a long one.
            var turn by remember { mutableIntStateOf(0) }
            LaunchedEffect(run.id) { while (true) { kotlinx.coroutines.delay(9_000); turn++ } }
            val stage = run.status + steps.size
            Column(Modifier.padding(top = if (steps.isEmpty()) 2.dp else 9.dp, start = 2.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val reading = run.usage.reading?.takeIf { run.status == "reading" && it > 0f }
                ThinkingIndicator(thinkingPhrase(if (writing) "writing" else run.status, turn + steps.size), seed = run.id.hashCode() / 7 + stage.hashCode() / 3 + turn,
                    detail = reading?.let { "${(it * 100).toInt()}%" })
                if (reading != null) ProgressTrack(reading, Modifier.width(170.dp))
                if (think.isNotBlank() && !writing) ThoughtPeek(think)
            }
        }
    }
}

/** The end of the model's reasoning, opened in full on a tap. */
@Composable
private fun ThoughtPeek(text: String) {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    val scroll = rememberScrollState()
    LaunchedEffect(text, open) { if (open) scroll.scrollTo(scroll.maxValue) }
    Box(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(14.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .995f) { open = !open }
        .background(c.inset, RoundedCornerShape(14.dp)).padding(horizontal = 13.dp, vertical = 10.dp)) {
        if (open) Text(text.trim(), color = c.textSecondary, fontSize = 13.sp, lineHeight = 19.sp, modifier = Modifier.heightIn(max = 260.dp).verticalScroll(scroll))
        else Text(text.trim().let { if (it.length > 220) it.takeLast(220).substringAfter(' ') else it }.replace('\n', ' '), color = c.textMuted, fontSize = 13.sp, lineHeight = 19.sp, maxLines = 2, overflow = TextOverflow.StartEllipsis)
    }
}

@Composable
internal fun Appear(content: @Composable () -> Unit) {
    var shown by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { shown = true }
    val move by animateFloatAsState(if (shown) 0f else 1f, MotionTokens.springObject(), label = "appear")
    val light by animateFloatAsState(if (shown) 1f else 0f, MotionTokens.easeEnter(), label = "appearLight")
    Box(Modifier.graphicsLayer { translationY = move * 8.dp.toPx(); alpha = light }) { content() }
}

@Composable
private fun StepRow(step: AgentStep, last: Boolean) {
    val c = LocalVetroColors.current
    val files = rememberFileActions(LocalMessage.current.space)
    val more = step.detail.isNotBlank() || !step.diff.isNullOrBlank()
    var open by remember { mutableStateOf(false) }
    var sheet by remember { mutableStateOf(false) }
    val failed = step.status == "fail"
    if (step.kind == "say") {
        Box(Modifier.padding(vertical = 5.dp)) { InlineText(step.title.ifBlank { step.detail }, color = c.textPrimary) }
        return
    }
    Row(Modifier.height(IntrinsicSize.Min)) {
        Box(Modifier.width(30.dp).fillMaxHeight().drawBehind {
            if (!last) drawLine(c.textQuaternary.copy(alpha = c.textQuaternary.alpha * .6f), Offset(size.width / 2, 33.dp.toPx()), Offset(size.width / 2, size.height + 3.dp.toPx()), 1.5.dp.toPx())
        }, contentAlignment = Alignment.TopCenter) {
            Box(Modifier.padding(top = 5.dp).size(26.dp).background(if (failed) c.dangerSurface else c.inset, CircleShape), contentAlignment = Alignment.Center) {
                Icon(if (failed) MindIcons.Close else iconOf(step.kind), null, Modifier.size(14.dp), tint = if (failed) c.onDanger else if (step.status == "run") c.accentText else c.textSecondary)
            }
        }
        Column(Modifier.weight(1f).padding(start = 7.dp, bottom = 2.dp)) {
            Row(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(12.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .99f,
                enabled = more || step.path != null) { if (more) open = !open else sheet = true }
                .heightIn(min = 36.dp).padding(horizontal = 6.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(step.title, color = if (failed) c.onDanger else if (step.status == "skip") c.textMuted else c.textPrimary, fontSize = 14.sp, lineHeight = 19.sp,
                    modifier = Modifier.weight(1f, fill = false), maxLines = if (open) 8 else 2, overflow = TextOverflow.Ellipsis)
                if (step.ms >= 100 && step.status != "run") Text(formatDuration(step.ms), color = c.textMuted, fontSize = 12.sp)
                if (more) Chevron(open)
            }
            Reveal(open) {
                Column(Modifier.padding(start = 6.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!step.diff.isNullOrBlank()) Box(Modifier.clip(RoundedCornerShape(14.dp)).background(c.codeBackground)) { DiffLines(step.diff, 200) }
                    if (step.detail.isNotBlank()) Text(step.detail.trim(), color = c.textSecondary, fontSize = 12.5.sp, lineHeight = 18.5.sp,
                        fontFamily = if (step.kind in setOf("command", "read", "list", "search")) FontFamily.Monospace else null,
                        modifier = Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(14.dp)).heightIn(max = 280.dp).verticalScroll(rememberScrollState()).padding(12.dp))
                    if (step.path != null && step.kind != "delete") VetroSecondaryButton(step.path.substringAfterLast('/'), { sheet = true }, icon = MindIcons.File, height = 36.dp)
                }
            }
        }
    }
    if (sheet && step.path != null) FileSheet(SpaceFile(step.path, mime = mimeFor(step.path)), files) { sheet = false }
}

@Composable
internal fun Chevron(open: Boolean) {
    val turn by animateFloatAsState(if (open) 180f else 0f, MotionTokens.springSnappy(), label = "chevron")
    Icon(MindIcons.Down, if (open) "Свернуть" else "Подробнее", Modifier.size(13.dp).graphicsLayer { rotationZ = turn }, tint = LocalVetroColors.current.textMuted)
}

@Composable
internal fun Reveal(open: Boolean, content: @Composable () -> Unit) = AnimatedVisibility(open,
    enter = expandVertically(MotionTokens.springSurface()) + fadeIn(MotionTokens.easeEnter(delayMillis = MotionTokens.ContentRevealDelayMillis)),
    exit = shrinkVertically(MotionTokens.springExit()) + fadeOut(MotionTokens.easeExit())) { content() }

/** One line above the finished report; the steps themselves are a tap away. */
@Composable
internal fun StepsSummaryView(summary: StepsSummary) {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    val work = summary.steps.filter { it.kind != "think" && it.kind != "say" }
    val title = when {
        summary.status == "cancelled" -> "Остановлено"
        work.isEmpty() -> "Ответ готов"
        else -> "${plural(work.size, "Выполнен", "Выполнено", "Выполнено")} ${work.size} ${plural(work.size, "шаг", "шага", "шагов")}"
    }
    val facts = listOfNotNull(formatDuration(summary.ms).takeIf { summary.ms > 0 },
        summary.tps?.takeIf { it > 0 }?.let { "%.1f ток/с".format(java.util.Locale.ROOT, it).replace('.', ',') },
        summary.compactions.takeIf { it > 0 }?.let { "контекст сжат" })
    Column {
        Row(Modifier.vetroClickable(CircleShape, hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .985f, enabled = summary.steps.isNotEmpty()) { open = !open }
            .background(c.inset, CircleShape).heightIn(min = 34.dp).padding(horizontal = 12.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            Text(facts.joinToString("  ·  "), color = c.textMuted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            if (summary.steps.isNotEmpty()) Chevron(open)
        }
        Reveal(open) { Column(Modifier.padding(top = 8.dp)) { summary.steps.forEachIndexed { i, step -> StepRow(step, last = i == summary.steps.lastIndex) } } }
    }
}
