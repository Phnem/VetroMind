package ai.vetro.ui.components

import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.BarChart
import androidx.compose.material.icons.outlined.TableRows
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import kotlin.math.*

// Checked for colour-blind separation in exactly this order, so the order never changes.
private val seriesLight = listOf(0xFF257DE0, 0xFFF47230, 0xFF00B894, 0xFFF2A600, 0xFFEE7FAC, 0xFF008A17, 0xFF6A4CE2, 0xFFEC4647).map(::Color)
private val seriesDark = listOf(0xFF338CED, 0xFFE76624, 0xFF00A888, 0xFFD28E05, 0xFFE24D8B, 0xFF0AAC23, 0xFF9887EF, 0xFFEB6263).map(::Color)

@Composable
internal fun ChartCard(spec: ChartSpec) {
    val c = LocalVetroColors.current
    val palette = if (c.isDark) seriesDark else seriesLight
    var asTable by remember { mutableStateOf(false) }
    val shown = spec.series.take(palette.size)
    Column(Modifier.fillMaxWidth().background(c.inset, RoundedCornerShape(18.dp)).padding(start = 16.dp, end = 10.dp, top = 8.dp, bottom = 14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(spec.title.ifBlank { "График" }, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (spec.unit.length > 8) Text(spec.unit, color = c.textMuted, fontSize = 12.sp)
            }
            VetroIconAction(if (asTable) Icons.Outlined.BarChart else Icons.Outlined.TableRows,
                if (asTable) "Показать график" else "Показать таблицей", { asTable = !asTable }, size = 40.dp, iconSize = 18.dp, shape = CircleShape)
        }
        Box(Modifier.padding(end = 6.dp)) {
            if (asTable) TableView(remember(spec) {
                TableBlock(listOf("") + spec.series.map { it.name.ifBlank { spec.unit.ifBlank { "Значение" } } },
                    spec.labels.mapIndexed { i, l -> listOf(l) + spec.series.map { s -> s.values.getOrNull(i)?.let(::formatValue) ?: "–" } },
                    List(spec.series.size + 1) { if (it == 0) Align.Start else Align.End })
            }) else if (spec.type == "pie") PieChart(spec, palette)
            else BoxWithConstraints {
                val crowded = spec.type == "bar" && spec.labels.size > 1 && spec.labels.maxOf { it.length } * 7.2f * spec.labels.size > maxWidth.value - 46
                if (crowded) BarRows(spec, palette) else AxisChart(spec, palette)
            }
        }
        if (shown.size > 1 && spec.type != "pie" && !asTable) FlowRow(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            shown.forEachIndexed { i, s ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Key(palette[i])
                    Text(s.name, color = c.textSecondary, fontSize = 12.sp)
                }
            }
            if (spec.series.size > shown.size) Text("ещё ${spec.series.size - shown.size} в таблице", color = c.textMuted, fontSize = 12.sp)
        }
    }
}

@Composable
private fun Key(color: Color) = Box(Modifier.size(9.dp).background(color, RoundedCornerShape(3.dp)))

private fun unit(spec: ChartSpec) = spec.unit.takeIf { it.isNotBlank() && it.length <= 8 }?.let { "\u00A0$it" }.orEmpty()

@Composable
private fun rememberGrowth(spec: ChartSpec) = remember(spec) { Animatable(0f) }.also { LaunchedEffect(spec) { it.animateTo(1f, MotionTokens.largeSurfaceEnter()) } }

/** Line and column charts. Moving the mouse, touching or dragging picks a position; every series is read at once. */
@Composable
private fun AxisChart(spec: ChartSpec, palette: List<Color>) {
    val c = LocalVetroColors.current
    val measurer = rememberTextMeasurer()
    val small = TextStyle(color = c.textMuted, fontSize = 11.sp, fontFeatureSettings = "tnum")
    val shown = spec.series.take(palette.size)
    val bars = spec.type == "bar"
    val marks = remember(spec) { shown.flatMap { it.values }.filterNotNull().let { ticks(it.min(), it.max(), zero = bars) } }
    val low = marks.first()
    val high = marks.last()
    val axis = remember(spec, c) { marks.map { measurer.measure(formatValue(it), small) } }
    val names = remember(spec, c) { spec.labels.map { measurer.measure(it, small, overflow = TextOverflow.Ellipsis, maxLines = 1) } }
    val grow = rememberGrowth(spec)
    var picked by remember(spec) { mutableStateOf<Int?>(null) }
    val count = spec.labels.size
    val left = axis.maxOf { it.size.width } + with(LocalDensity.current) { 8.dp.roundToPx() }
    BoxWithConstraints(Modifier.fillMaxWidth().semantics {
        contentDescription = spec.title + ". " + shown.joinToString("; ") { s ->
            s.name + " " + s.values.mapIndexedNotNull { i, v -> v?.let { spec.labels[i] + " " + formatValue(it) } }.joinToString(", ")
        }
    }) {
        val width = constraints.maxWidth
        val slot = (width - left).toFloat() / count
        Canvas(Modifier.fillMaxWidth().height(210.dp).pointerInput(spec, width) {
            awaitPointerEventScope {
                while (true) {
                    val event = awaitPointerEvent()
                    when (event.type) {
                        PointerEventType.Move, PointerEventType.Enter, PointerEventType.Press ->
                            picked = ((event.changes.first().position.x - left) / slot).toInt().coerceIn(0, count - 1)
                        PointerEventType.Exit -> picked = null
                    }
                }
            }
        }) {
            val bottom = size.height - 24.dp.toPx()
            val top = 8.dp.toPx()
            fun y(v: Double) = bottom - ((v - low) / (high - low)).toFloat() * (bottom - top)
            marks.forEachIndexed { i, v ->
                drawLine(if (v == 0.0) c.textQuaternary else c.separator, Offset(left.toFloat(), y(v)), Offset(size.width, y(v)), 1f)
                drawText(axis[i], topLeft = Offset(left - 8.dp.toPx() - axis[i].size.width, y(v) - axis[i].size.height / 2))
            }
            picked?.let { i ->
                val x = left + (i + .5f) * slot
                if (bars) drawRoundRect(c.fillHover, Offset(left + i * slot, top), Size(slot, bottom - top), CornerRadius(8.dp.toPx()))
                else drawLine(c.textMuted, Offset(x, top), Offset(x, bottom), 1.dp.toPx())
            }
            // Labels that would touch are skipped evenly.
            val every = ceil((names.maxOf { it.size.width } + 8.dp.toPx()) / slot).toInt().coerceAtLeast(1)
            names.forEachIndexed { i, n ->
                if (i % every == 0) drawText(n, topLeft = Offset(
                    (left + (i + .5f) * slot - n.size.width / 2).coerceIn(left.toFloat(), (size.width - n.size.width).coerceAtLeast(left.toFloat())), bottom + 8.dp.toPx()))
            }
            if (bars) drawBars(shown, palette, left.toFloat(), slot, y(0.0), ::y, grow.value, picked)
            else drawLines(shown, palette, left.toFloat(), slot, ::y, grow.value.coerceIn(0f, 1f), picked, c.surface)
        }
        picked?.let { i ->
            Tip(spec.labels[i], shown.mapIndexedNotNull { s, row -> row.values.getOrNull(i)?.let { Triple(palette[s], row.name, formatValue(it) + unit(spec)) } },
                x = (left + (i + .5f) * slot).roundToInt(), room = width)
        }
    }
}

private fun DrawScope.drawBars(series: List<ChartSeries>, palette: List<Color>, left: Float, slot: Float, zero: Float, y: (Double) -> Float, grow: Float, picked: Int?) {
    val gap = 2.dp.toPx()
    val bar = ((slot * .72f - gap * (series.size - 1)) / series.size).coerceIn(2f, 34.dp.toPx())
    val group = bar * series.size + gap * (series.size - 1)
    val r = CornerRadius(min(4.dp.toPx(), bar / 2))
    series.forEachIndexed { s, row ->
        row.values.forEachIndexed { i, v ->
            if (v != null) {
                val x = left + slot * (i + .5f) - group / 2 + s * (bar + gap)
                val end = zero + (y(v) - zero) * grow
                val box = Rect(x, min(end, zero), x + bar, max(end, zero))
                drawPath(Path().apply { addRoundRect(RoundRect(box, r)) },
                    palette[s], alpha = if (picked == null || picked == i) 1f else .45f)
            }
        }
    }
}

private fun DrawScope.drawLines(series: List<ChartSeries>, palette: List<Color>, left: Float, slot: Float, y: (Double) -> Float, shown: Float, picked: Int?, surface: Color) {
    series.forEachIndexed { s, row ->
        val path = Path()
        var open = false
        val points = row.values.mapIndexed { i, v -> v?.let { Offset(left + slot * (i + .5f), y(it)) } }
        for (p in points) {
            if (p != null) if (open) path.lineTo(p.x, p.y) else path.moveTo(p.x, p.y)
            open = p != null
        }
        drawPath(path, palette[s], alpha = shown, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
        points.forEachIndexed { i, p ->
            if (p != null && (points.size <= 12 || i == picked)) {
                val r = if (i == picked) 5.5.dp.toPx() else 4.dp.toPx()
                drawCircle(surface, r + 2.dp.toPx(), p, alpha = shown)
                drawCircle(palette[s], r, p, alpha = shown)
            }
        }
    }
}

@Composable
private fun Tip(title: String, rows: List<Triple<Color, String, String>>, x: Int, room: Int) {
    val c = LocalVetroColors.current
    val shape = RoundedCornerShape(12.dp)
    Layout(content = {
        Column(Modifier.background(c.canvas, shape).background(c.fillPressed, shape).padding(horizontal = 11.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(title, color = c.textSecondary, fontSize = 11.sp)
            rows.forEach { (color, name, value) ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Key(color)
                    Text(value, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    if (name.isNotBlank()) Text(name, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 130.dp))
                }
            }
        }
    }) { items, _ ->
        val box = items.first().measure(Constraints(maxWidth = room))
        val gap = 14.dp.roundToPx()
        // Beside the finger, never under it.
        layout(0, 0) { box.place(if (x + gap + box.width <= room) x + gap else (x - gap - box.width).coerceAtLeast(0), 0) }
    }
}

/** Columns whose names do not fit side by side turn into rows. */
@Composable
private fun BarRows(spec: ChartSpec, palette: List<Color>) {
    val c = LocalVetroColors.current
    val shown = spec.series.take(palette.size)
    val top = shown.flatMap { it.values }.filterNotNull().maxOf { abs(it) }.takeIf { it > 0 } ?: 1.0
    val grow = rememberGrowth(spec)
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        spec.labels.forEachIndexed { i, label ->
            Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Text(label, color = c.textSecondary, fontSize = 13.sp)
                shown.forEachIndexed { s, row ->
                    val v = row.values.getOrNull(i)
                    if (v != null) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Box(Modifier.weight(1f).height(10.dp).drawBehind {
                            val r = CornerRadius(size.height / 2)
                            val bar = Rect(0f, 0f, (abs(v) / top).toFloat() * size.width * grow.value, size.height)
                            drawPath(Path().apply { addRoundRect(RoundRect(bar, r)) }, palette[s])
                        })
                        Text(formatValue(v) + unit(spec), color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.End,
                            maxLines = 1, modifier = Modifier.widthIn(min = 52.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun PieChart(spec: ChartSpec, palette: List<Color>) {
    val c = LocalVetroColors.current
    val slices = remember(spec) {
        val all = spec.series.first().values.mapIndexedNotNull { i, v -> v?.takeIf { it > 0 }?.let { spec.labels[i] to it } }
        if (all.size <= 7) all else all.sortedByDescending { it.second }.let { big -> big.take(6) + ("Другое" to big.drop(6).sumOf { it.second }) }
    }
    if (slices.isEmpty()) return
    val total = slices.sumOf { it.second }
    var picked by remember(spec) { mutableStateOf<Int?>(null) }
    val grow = rememberGrowth(spec)
    fun share(v: Double) = formatValue(v / total * 100) + "%"
    val ring = @Composable {
        Box(Modifier.size(158.dp).pointerInput(spec) {
            awaitPointerEventScope {
                while (true) {
                    val e = awaitPointerEvent()
                    if (e.type != PointerEventType.Move && e.type != PointerEventType.Press && e.type != PointerEventType.Exit) continue
                    val p = e.changes.first().position - Offset(size.width / 2f, size.height / 2f)
                    val angle = (Math.toDegrees(atan2(p.x, -p.y).toDouble()) + 360) % 360
                    var sum = 0.0
                    picked = if (e.type == PointerEventType.Exit || p.getDistance() !in size.width * .28f..size.width * .52f) null
                        else slices.indexOfFirst { sum += it.second / total * 360; angle <= sum }.takeIf { it >= 0 }
                }
            }
        }, contentAlignment = Alignment.Center) {
            Canvas(Modifier.fillMaxSize()) {
                val stroke = 22.dp.toPx()
                val side = size.width - stroke - 6.dp.toPx()
                val gap = if (slices.size > 1) Math.toDegrees((2.dp.toPx() / (side / 2)).toDouble()).toFloat() else 0f
                var at = -90f
                slices.forEachIndexed { i, (_, v) ->
                    val sweep = (v / total * 360).toFloat() * grow.value
                    drawArc(palette[i], at + gap / 2, (sweep - gap).coerceAtLeast(.6f), false, Offset((size.width - side) / 2, (size.height - side) / 2), Size(side, side),
                        style = Stroke(if (picked == i) stroke + 5.dp.toPx() else stroke), alpha = if (picked == null || picked == i) 1f else .5f)
                    at += sweep
                }
            }
            val now = picked?.let(slices::getOrNull)
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.width(96.dp)) {
                Text(if (now != null) share(now.second) else formatValue(total), color = c.textPrimary, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, maxLines = 1)
                Text(now?.first ?: spec.unit.ifBlank { "всего" }, color = c.textMuted, fontSize = 11.sp, maxLines = 2, textAlign = TextAlign.Center, overflow = TextOverflow.Ellipsis)
            }
        }
    }
    val legend = @Composable { modifier: Modifier ->
        Column(modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
            slices.forEachIndexed { i, (name, v) ->
                Row(Modifier.fillMaxWidth().vetroClickable(RoundedCornerShape(10.dp), hoverColor = c.fillHover, pressedScale = .99f) { picked = if (picked == i) null else i }
                    .padding(horizontal = 8.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Key(palette[i])
                    Text(name, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                    Text(formatValue(v), color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Text(share(v), color = c.textMuted, fontSize = 12.sp, textAlign = TextAlign.End, modifier = Modifier.widthIn(min = 40.dp))
                }
            }
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        if (maxWidth < 400.dp) Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) { ring(); legend(Modifier.fillMaxWidth()) }
        else Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(18.dp)) { ring(); legend(Modifier.weight(1f)) }
    }
}
