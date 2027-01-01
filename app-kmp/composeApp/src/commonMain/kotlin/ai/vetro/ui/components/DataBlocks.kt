package ai.vetro.ui.components

import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.copyToClipboard
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.*

@Composable
internal fun ProgressTrack(value: Float, modifier: Modifier = Modifier) {
    val c = LocalVetroColors.current
    val shown by animateFloatAsState(value.coerceIn(0f, 1f), MotionTokens.springObject(), label = "track")
    Box(modifier.height(5.dp).clip(CircleShape).background(c.inset).drawBehind {
        drawRoundRect(c.accentDecorative, size = Size(size.width * shown, size.height), cornerRadius = CornerRadius(size.height / 2))
    })
}

/** A tick inside a circle or box of the given radius. */
internal fun DrawScope.tick(center: Offset, r: Float, color: Color, alpha: Float = 1f) = drawPath(
    Path().apply {
        moveTo(center.x - r * .44f, center.y + r * .03f)
        lineTo(center.x - r * .11f, center.y + r * .36f)
        lineTo(center.x + r * .47f, center.y - r * .31f)
    }, color, alpha, Stroke(1.9.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
)

internal val inkOnAccent @Composable get() = (if (LocalVetroColors.current.isDark) Color(0xFF10202A) else Color.White).orNext { onAction }

@Composable
internal fun CheckRow(checked: Boolean, text: String, modifier: Modifier = Modifier, fades: Boolean = false, onChange: ((Boolean) -> Unit)?) {
    val c = LocalVetroColors.current
    val ink = inkOnAccent
    val fill by animateColorAsState(if (checked) c.accentDecorative else c.accentDecorative.copy(alpha = 0f), MotionTokens.tweenFast(), label = "check")
    val mark by animateFloatAsState(if (checked) 1f else 0f, MotionTokens.springSnappy(), label = "mark")
    Row(
        modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(12.dp), hoverColor = c.fillHover, pressColor = c.fillPressed, pressedScale = .99f,
            enabled = onChange != null) { onChange?.invoke(!checked) }
            .semantics(mergeDescendants = true) { role = Role.Checkbox; toggleableState = androidx.compose.ui.state.ToggleableState(checked) }
            .heightIn(min = 40.dp).padding(horizontal = 4.dp, vertical = 8.dp),
        horizontalArrangement = spacedBy(11.dp),
    ) {
        Box(Modifier.padding(top = 1.dp).size(21.dp).background(fill, RoundedCornerShape(7.dp)).drawBehind {
            val on = mark.coerceIn(0f, 1f)
            if (on < 1f) drawRoundRect(c.textMuted, cornerRadius = CornerRadius(7.dp.toPx()), style = Stroke(1.5.dp.toPx()), alpha = 1f - on)
            if (on > 0f) tick(center, size.width / 2 * mark, ink, on)
        })
        InlineText(text, Modifier.weight(1f), color = if (checked && fades) c.textMuted else c.textPrimary)
    }
}

// ---- Table: also the comparison matrix ----

private val yes = setOf("✓", "✔", "✔️", "✅", "☑")
private val no = setOf("✗", "✘", "✕", "✖", "❌", "×")
private val number = Regex("""^[~≈<>+−-]?\s*[$€₽]?\d[\d\s.,]*\s*(%|[\p{L}/°]{1,6})?$""")

@Composable
internal fun TableView(table: TableBlock) {
    val c = LocalVetroColors.current
    val aligns = remember(table) {
        table.aligns.mapIndexed { i, a ->
            val column = table.rows.map { it[i].replace("**", "") }.filter { it.isNotBlank() }
            when {
                a != Align.Start -> a
                column.isNotEmpty() && column.all { it in yes || it in no } -> Align.Center
                column.isNotEmpty() && column.all(number::matches) -> Align.End
                else -> Align.Start
            }
        }
    }
    val shape = RoundedCornerShape(16.dp)
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) { if (copied) { kotlinx.coroutines.delay(1600); copied = false } }
    val scroll = rememberScrollState()
    Box(Modifier.fillMaxWidth().clip(shape).background(c.inset, shape)) {
        BoxWithConstraints {
            val room = constraints.maxWidth
            Box(Modifier.horizontalScroll(scroll)) { Grid(table, aligns, room) }
        }
        // A wide table keeps the button's place at its own right edge, so it never covers a heading.
        if (!scroll.canScrollForward) VetroIconAction(if (copied) MindIcons.Check else MindIcons.Copy, "Копировать таблицу", {
            copyToClipboard((listOf(table.header) + table.rows).joinToString("\n") { row -> row.joinToString("\t") { it.replace("**", "").replace("`", "") } })
            copied = true
        }, Modifier.align(Alignment.TopEnd).padding(3.dp).background(c.surfaceRaised, CircleShape), size = 34.dp, iconSize = 15.dp,
            tint = if (copied) c.onSuccess else c.textMuted, shape = CircleShape)
    }
}

/** Columns take the width of their content; a row has one height. Wide tables scroll sideways. */
@Composable
private fun Grid(table: TableBlock, aligns: List<Align>, room: Int) {
    val c = LocalVetroColors.current
    val columns = table.header.size
    val rows = remember(table) { listOf(table.header) + table.rows }
    val bounds = remember(table) { IntArray(rows.size) }
    val cap = with(LocalDensity.current) { 250.dp.roundToPx() }
    Layout(
        content = {
            rows.forEachIndexed { r, row ->
                row.forEachIndexed { i, cell -> Cell(cell, aligns[i], header = r == 0, first = i == 0, last = i == columns - 1) }
            }
        },
        modifier = Modifier.drawBehind {
            drawRect(c.fillPressed, size = Size(size.width, bounds[0].toFloat()))
            var y = 0f
            bounds.dropLast(1).forEachIndexed { r, h ->
                y += h
                if (r > 0) drawLine(c.separator, Offset(14.dp.toPx(), y), Offset(size.width - 14.dp.toPx(), y), 1f)
            }
        },
    ) { cells, _ ->
        val widths = IntArray(columns) { i -> rows.indices.maxOf { cells[it * columns + i].maxIntrinsicWidth(Constraints.Infinity) }.coerceAtMost(cap) }
        val spare = room - widths.sum()
        if (spare > 0) for (i in widths.indices) widths[i] += spare / columns
        val placed = rows.indices.map { r ->
            val line = cells.subList(r * columns, (r + 1) * columns)
            val height = line.indices.maxOf { line[it].minIntrinsicHeight(widths[it]) }
            bounds[r] = height
            line.mapIndexed { i, cell -> cell.measure(Constraints.fixed(widths[i], height)) }
        }
        layout(widths.sum(), bounds.sum()) {
            var y = 0
            placed.forEachIndexed { r, line ->
                var x = 0
                line.forEachIndexed { i, cell -> cell.place(x, y); x += widths[i] }
                y += bounds[r]
            }
        }
    }
}

@Composable
private fun Cell(text: String, align: Align, header: Boolean, first: Boolean, last: Boolean) {
    val c = LocalVetroColors.current
    val glyph = text.replace("**", "").trim()
    val best = !header && glyph.isNotEmpty() && text.startsWith("**") && text.endsWith("**") && glyph !in yes && glyph !in no
    Box(Modifier.padding(start = if (first) 14.dp else 10.dp, end = if (last) 44.dp else 10.dp, top = 10.dp, bottom = 10.dp),
        contentAlignment = when (align) { Align.Start -> Alignment.CenterStart; Align.Center -> Alignment.Center; Align.End -> Alignment.CenterEnd }) {
        if (glyph in yes || glyph in no) {
            val good = glyph in yes
            Box(Modifier.size(24.dp).background(if (good) c.successSurface else c.dangerSurface, CircleShape)
                .semantics { contentDescription = if (good) "да" else "нет" }, contentAlignment = Alignment.Center) {
                Icon(if (good) MindIcons.Check else MindIcons.Close, null, Modifier.size(13.dp), tint = if (good) c.onSuccess else c.onDanger)
            }
        } else InlineText(text, if (best) Modifier.background(c.accentSoft, RoundedCornerShape(8.dp)).padding(horizontal = 7.dp, vertical = 1.dp) else Modifier,
            size = if (header) 13f else 14f, color = if (header) c.textSecondary else c.textPrimary,
            weight = if (header) FontWeight.SemiBold else null,
            align = when (align) { Align.Start -> TextAlign.Start; Align.Center -> TextAlign.Center; Align.End -> TextAlign.End })
    }
}

// ---- Plan or history ----

@Composable
internal fun TimelineView(items: List<TimelineItem>) {
    val c = LocalVetroColors.current
    val ink = inkOnAccent
    Column(Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(18.dp)).padding(horizontal = 16.dp, vertical = 14.dp)) {
        items.forEachIndexed { i, item ->
            val last = i == items.lastIndex
            Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = spacedBy(13.dp)) {
                Canvas(Modifier.width(20.dp).fillMaxHeight()) {
                    val dot = Offset(size.width / 2, 10.dp.toPx())
                    if (!last) drawLine(if (item.state == "done") c.accentDecorative.copy(.55f) else c.textQuaternary,
                        dot + Offset(0f, 13.dp.toPx()), Offset(dot.x, size.height - 3.dp.toPx()), 2.dp.toPx(), StrokeCap.Round)
                    when (item.state) {
                        "done" -> { drawCircle(c.accentDecorative, 9.dp.toPx(), dot); tick(dot, 9.dp.toPx(), ink) }
                        "now" -> { drawCircle(c.accentSoft, 10.dp.toPx(), dot); drawCircle(c.accentDecorative, 5.dp.toPx(), dot) }
                        else -> drawCircle(c.textMuted, 6.dp.toPx(), dot, style = Stroke(1.6.dp.toPx()))
                    }
                }
                Column(Modifier.weight(1f).padding(bottom = if (last) 0.dp else 16.dp), verticalArrangement = spacedBy(1.dp)) {
                    if (item.time.isNotBlank()) Text(item.time + if (item.state == "now") " · сейчас" else "", fontSize = 12.sp,
                        color = if (item.state == "now") c.accentText else c.textMuted, fontWeight = FontWeight.Medium)
                    InlineText(item.text, color = if (item.state == "next") c.textSecondary else c.textPrimary)
                }
            }
        }
    }
}
