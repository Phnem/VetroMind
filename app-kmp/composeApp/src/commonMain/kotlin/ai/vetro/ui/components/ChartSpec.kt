package ai.vetro.ui.components

import kotlinx.serialization.json.*
import kotlin.math.*

internal data class ChartSeries(val name: String, val values: List<Double?>)
internal data class ChartSpec(val type: String, val title: String, val unit: String, val labels: List<String>, val series: List<ChartSeries>)

/** Accepts the app's own shape and the ones models copy from chart libraries. */
internal fun parseChart(raw: String): ChartSpec? = runCatching {
    val root = blockJson.parseToJsonElement(raw.trim()).jsonObject
    val data = root["data"] as? JsonObject ?: root
    fun text(e: JsonElement?) = (e as? JsonPrimitive)?.contentOrNull.orEmpty()
    fun value(e: JsonElement?): Double? = when (e) {
        is JsonPrimitive -> e.doubleOrNull ?: e.contentOrNull?.replace(" ", "")?.replace(',', '.')?.toDoubleOrNull()
        is JsonObject -> value(e["value"] ?: e["y"])
        else -> null
    }
    fun numbers(e: JsonElement?) = (e as? JsonArray)?.map(::value).orEmpty()
    val listed = (data["series"] ?: data["datasets"]) as? JsonArray
    val points = data["values"] as? JsonArray ?: listed ?: root["data"] as? JsonArray
    val series = listed?.filterIsInstance<JsonObject>()?.mapIndexed { i, s ->
        ChartSeries(text(s["name"] ?: s["label"]).ifBlank { "Ряд ${i + 1}" }, numbers(s["values"] ?: s["data"]))
    }?.filter { s -> s.values.any { it != null } }?.ifEmpty { null } ?: listOf(ChartSeries("", numbers(points)))
    if (series.none { s -> s.values.any { it != null } }) return null
    val named = ((data["labels"] ?: data["categories"]) as? JsonArray)?.map(::text)
        ?: points?.map { p -> (p as? JsonObject)?.let { text(it["label"] ?: it["name"] ?: it["x"]) }.orEmpty() }
    val type = when (text(root["type"] ?: root["kind"]).lowercase()) {
        "pie", "donut", "doughnut" -> "pie"
        "line", "area", "spline" -> "line"
        else -> "bar"
    }
    ChartSpec(type, text(root["title"]), text(root["unit"] ?: root["units"]),
        List(series.maxOf { it.values.size }) { named?.getOrNull(it)?.ifBlank { null } ?: "${it + 1}" }, series)
}.getOrNull()

internal fun formatValue(v: Double): String {
    val a = abs(v)
    return when {
        a >= 1e9 -> trimmed(v / 1e9) + " млрд"
        a >= 1e6 -> trimmed(v / 1e6) + " млн"
        a >= 10_000 -> "%,d".format(java.util.Locale.ROOT, v.roundToLong()).replace(',', '\u00A0')
        else -> trimmed(v)
    }.replace('-', '−')
}

private fun trimmed(v: Double) = (if (abs(v) >= 100) "%.0f" else if (abs(v) >= 1) "%.1f" else "%.2f").format(java.util.Locale.ROOT, v)
    .let { if ('.' in it) it.trimEnd('0').trimEnd('.') else it }.replace('.', ',')

/** Round tick values that cover the data. Bars always start at zero. */
internal fun ticks(min: Double, max: Double, zero: Boolean, count: Int = 4): List<Double> {
    val low = if (zero || min >= 0 && min <= max * .5) min(0.0, min) else min
    val high = if (zero) max(0.0, max) else max
    val span = (high - low).takeIf { it > 0 } ?: max(abs(high), 1.0)
    val rough = span / count
    val power = 10.0.pow(floor(log10(rough)))
    val step = listOf(1.0, 2.0, 2.5, 5.0, 10.0).first { it * power >= rough * .999 } * power
    val start = floor(low / step + 1e-9) * step
    val marks = mutableListOf(start)
    while (marks.size < 2 || marks.last() < high - step * 1e-6) marks += start + step * marks.size
    return marks
}
