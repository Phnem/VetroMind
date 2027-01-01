package ai.vetro.ui.design

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.layout.positionInRoot
import kotlin.math.abs
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.isSpecified
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.isSpecified
import org.jetbrains.skia.Bitmap
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * One text as a person sees it in a picture. [contrast] is the least one between the text and what lies around its lines in
 * the finished picture, glass and landscape included; null when something covers the text or it has dissolved at an edge.
 */
internal class Reading(
    val text: String, val sizes: Set<Float>, val contrast: Float?,
    /** The text ends with an ellipsis. */
    val cut: Boolean,
    /** A word that did not fit its line and was torn in two. */
    val torn: String?,
    private val colors: String,
) {
    override fun toString() = "«${text.take(48).replace('\n', ' ')}» ${sizes.joinToString("/")} sp, " +
        (contrast?.let { "${(it * 100).roundToInt() / 100f}:1" } ?: "covered") + (if (cut) ", cut" else "") + (torn?.let { ", torn $it" } ?: "") + " $colors"
}

@OptIn(ExperimentalComposeUiApi::class)
internal fun ImageComposeScene.readings(picture: Bitmap): List<Reading> = buildList {
    fun visit(node: SemanticsNode) {
        val layouts = mutableListOf<TextLayoutResult>()
        node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
        layouts.firstOrNull()?.takeIf { it.layoutInput.text.isNotBlank() }?.let { add(read(node, it, picture)) }
        node.children.forEach(::visit)
    }
    semanticsOwners.forEach { visit(it.unmergedRootSemanticsNode) }
}

/** Where a finger goes for a control: the middle of the first node that is called [label] or shows it. */
@OptIn(ExperimentalComposeUiApi::class)
internal fun ImageComposeScene.place(label: String): Offset {
    fun find(node: SemanticsNode): SemanticsNode? {
        val config = node.config
        if (config.getOrNull(SemanticsProperties.ContentDescription)?.any { it == label } == true ||
            config.getOrNull(SemanticsProperties.Text)?.any { it.text == label } == true) return node
        return node.children.firstNotNullOfOrNull(::find)
    }
    return checkNotNull(semanticsOwners.toList().asReversed().firstNotNullOfOrNull { find(it.unmergedRootSemanticsNode) }) { "Nothing is called $label" }
        .boundsInRoot.center
}

private fun read(node: SemanticsNode, layout: TextLayoutResult, picture: Bitmap): Reading {
    val style = layout.layoutInput.style
    val spans = layout.layoutInput.text.spanStyles
    // The place of the letters themselves, inside of the paddings that belong to the text.
    val at = node.layoutInfo.coordinates.positionInRoot()
    val seen = node.boundsInRoot
    val around = mutableListOf<Pair<Float, String>>()
    for (line in 0 until layout.lineCount) {
        val top = at.y + layout.getLineTop(line)
        val bottom = at.y + layout.getLineBottom(line)
        if (top < seen.top - 1f || bottom > seen.bottom + 1f) continue
        val from = max(at.x + layout.getLineLeft(line), seen.left).roundToInt().coerceIn(0, picture.width - 1)
        val to = min(at.x + layout.getLineRight(line), seen.right).roundToInt().coerceIn(from, picture.width - 1)
        val rows = top.roundToInt()..<bottom.roundToInt()
        // What begins outside of the picture is a page that lies under the one on top.
        if (rows.isEmpty() || rows.first < 0 || rows.last >= picture.height || from == to || at.x < 0f) continue
        val ink = spans.firstOrNull { it.item.color.isSpecified && it.start <= layout.getLineStart(line) && it.end >= layout.getLineEnd(line) }
            ?.item?.color ?: style.color
        // The letters of a field are drawn one by one; the text below them is there for the keyboard only.
        if (ink.alpha == 0f) continue
        // Few glyphs reach the first and the last row of a line: most of what is there is the ground the text stands on.
        // The ground changes along the line, so each quarter is asked on its own and the worst one counts.
        val ground = listOf(rows.first, rows.last).flatMap { y ->
            (from..to).map { Color(picture.getColor(it, y)) }.chunked((to - from) / 4 + 1) { it.sortedBy(Color::luminance)[it.size / 2] }
        }
        val worst = ground.minBy { contrast(ink.compositeOver(it), it) }
        if (rows.any { y -> (from..to).any { Color(picture.getColor(it, y)).between(worst, ink.compositeOver(worst)) > .6f } })
            around += contrast(ink.compositeOver(worst), worst) to "${hex(ink)} on ${hex(worst)} at ${at.x.roundToInt()},${top.roundToInt()}"
    }
    val sizes = (spans.map { it.item.fontSize } + style.fontSize).filter { it.isSpecified }.map { it.value }.toSet()
    // Skia never reports an ellipsis itself, but then the last line ends before the text does.
    val cut = layout.getLineEnd(layout.lineCount - 1, visibleEnd = true) < layout.layoutInput.text.text.trimEnd().length
    val text = layout.layoutInput.text.text
    val tear = (0 until layout.lineCount - 1).map { layout.getLineEnd(it) }.firstOrNull { it in 1..<text.length && text[it - 1].isLetter() && text[it].isLetter() }
    val torn = tear?.let { text.take(it).takeLastWhile(Char::isLetter) + "|" + text.drop(it).takeWhile(Char::isLetter) }
    val least = around.minByOrNull { it.first }
    return Reading(text, sizes, least?.first, cut, torn, least?.second.orEmpty())
}

/** How far this colour has come on the way [from] the ground [to] the ink; 0 for a colour that is not on that way. */
private fun Color.between(from: Color, to: Color): Float {
    val way = floatArrayOf(to.red - from.red, to.green - from.green, to.blue - from.blue)
    val step = floatArrayOf(red - from.red, green - from.green, blue - from.blue)
    val length = way.sumOf { it * it.toDouble() }.toFloat()
    if (length < .0004f) return 1f
    val share = (way[0] * step[0] + way[1] * step[1] + way[2] * step[2]) / length
    return if ((0..2).all { abs(step[it] - share * way[it]) < .08f }) share else 0f
}

private fun hex(color: Color) = "#" + color.toArgb().toUInt().toString(16).padStart(8, '0')
