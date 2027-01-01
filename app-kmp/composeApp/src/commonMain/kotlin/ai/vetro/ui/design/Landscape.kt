package ai.vetro.ui.design

import androidx.compose.runtime.Immutable
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt

/*
 * The hero of the new design: a lake at dusk after Levitan's "Above Eternal Peace", with a house on the headland.
 * It is calculated once from the palette and nothing else, so it can never bring in a colour that is not a token.
 * Lengths are in units of one dp on a phone; x grows from the house, y from the horizon.
 */

/** What the camera sees. */
@Immutable
internal data class Sight(
    /** Position along the panorama, 0..1. */
    val pan: Float,
    /** Height of the horizon as a share of the window. */
    val horizon: Float,
    /** How much page tone lies over the landscape, 0..1. Text over it needs calm. */
    val veil: Float = 0f,
    /** How far the landscape has scrolled away, px. Negative when it is pulled down. */
    val lift: Float = 0f,
)

@Immutable
internal class LandscapeArt private constructor(val sky: ImageBitmap, val water: ImageBitmap) {
    companion object {
        private val day = lazy { paint(DayTones) }
        private val night = lazy { paint(NightTones) }

        /** Takes a moment the first time: call it off the main thread. */
        fun of(dark: Boolean): LandscapeArt {
            Shore.prepare()
            return (if (dark) night else day).value
        }

        /** The picture if it has been painted already. */
        fun ready(dark: Boolean): LandscapeArt? = (if (dark) night else day).takeIf { it.isInitialized() }?.value

        private fun paint(tones: DesignTones) = LandscapeArt(paintSky(tones), paintWater(tones))
    }
}

/** The share of the window the sky picture takes; no horizon lies lower. */
internal const val SKY_SHARE = .46f
private const val HOUSE_AT = .335f
private const val ISLET_AT = .80f

/** [window] is the whole landscape in px, [soft] the way it looks through matte glass. */
internal fun DrawScope.drawLandscape(
    art: LandscapeArt, tones: DesignTones, window: Size, sight: Sight, lamp: Float, soft: Boolean = false,
) {
    if (sight.veil >= .985f) return drawRect(tones.page, size = window)
    val wide = window.width / density
    val unit = density * (wide / 390f).coerceIn(1f, 1.6f)
    val full = window.width / (.45f + .27f * (wide - 390f) / 890f).coerceIn(.45f, .80f)
    val left = -(full - window.width) * sight.pan
    val level = window.height * sight.horizon - sight.lift
    // Pulled down past the top, the sky stretches instead of letting an edge show.
    val skyHeight = max(window.height * SKY_SHARE, level)
    val waterHeight = window.height * .5f
    val quality = if (soft) FilterQuality.Low else FilterQuality.Medium

    translate(left, level - skyHeight) {
        drawImage(art.sky, dstSize = IntSize(full.roundToInt(), skyHeight.roundToInt() + 1), filterQuality = quality)
    }
    translate(left, level) {
        drawImage(art.water, dstSize = IntSize(full.roundToInt(), waterHeight.roundToInt()), filterQuality = quality)
    }
    val night = tones.isDark
    if (!soft) withTransform({ translate(left, level); scale(unit, unit, Offset.Zero) }) {
        drawPath(Shore.far, if (night) lerp(tones.ground, tones.main[10], .5f) else tones.main[50], alpha = if (night) .75f else .55f)
        drawPath(Shore.near, if (night) tones.ground else tones.main[70], alpha = if (night) .9f else .55f)
    }
    withTransform({ translate(left + full * ISLET_AT, level); scale(unit, unit, Offset.Zero) }) {
        if (!soft) drawPath(Shore.islet, if (night) lerp(tones.ground, tones.main[10], .3f) else lerp(tones.main[60], tones.main[70], .4f))
    }
    withTransform({ translate(left + full * HOUSE_AT, level); scale(unit, unit, Offset.Zero) }) {
        val ink = if (night) tones.ground else lerp(tones.main[70], tones.main[80], .55f)
        drawImage(Shore.mirror, dstOffset = Shore.mirrorAt, dstSize = Shore.mirrorSize,
            alpha = if (night) .42f else .24f, colorFilter = ColorFilter.tint(ink), filterQuality = FilterQuality.Low)
        if (lamp > 0f) drawGlow(tones, lamp * if (soft) .8f else 1f)
        if (soft) {
            drawImage(Shore.haze, dstOffset = Shore.hazeAt, dstSize = Shore.hazeSize,
                colorFilter = ColorFilter.tint(ink), filterQuality = FilterQuality.Low)
        } else {
            drawPath(Shore.headland, ink)
            val dark = if (night) tones.main[40] else tones.main[60]
            val lit = if (night) tones.accent[100] else lerp(tones.accent[20], tones.accent[40], .4f)
            val pane = lerp(dark, lit, lamp.coerceIn(0f, 1f))
            for (x in Shore.panes) drawRect(pane, Offset(x, Shore.paneTop), Size(3.2f, 4.2f))
        }
        if (lamp > 0f) drawImage(Shore.streak, dstOffset = Shore.streakAt, dstSize = Shore.streakSize,
            alpha = (lamp * if (night) .62f else .40f).coerceIn(0f, 1f),
            colorFilter = ColorFilter.tint(if (night) tones.accent[100] else tones.accent[60]), filterQuality = FilterQuality.Low)
    }
    if (sight.veil > 0f) drawRect(tones.page, size = window, alpha = sight.veil.coerceIn(0f, 1f))
}

private fun DrawScope.drawGlow(tones: DesignTones, lamp: Float) {
    val night = tones.isDark
    val radius = if (night) 96f else 60f
    val color = if (night) tones.accent[100] else tones.accent[50]
    val peak = (if (night) .36f else .34f) * lamp.coerceIn(0f, 1f)
    val stops = Array(7) { i -> (i / 6f).let { it to color.copy(alpha = peak * (1f - it).pow(2.2f)) } }
    withTransform({ translate(0f, -10f); scale(1f, 1f / 1.2f, Offset.Zero) }) {
        drawCircle(Brush.radialGradient(*stops, center = Offset.Zero, radius = radius), radius, Offset.Zero)
    }
}

// --- The pictures ---

private const val SKY_W = 576
private const val SKY_H = 224
private const val WATER_W = 576
private const val WATER_H = 160

private fun paintSky(tones: DesignTones): ImageBitmap {
    val m = Array(6) { Rgb(tones.main[(it + 1) * 10]) }
    val g = Rgb(tones.ground)
    val night = tones.isDark
    val base = if (night) Ramp(0f to g.mix(m[0], .65f), .5f to m[0].mix(m[1], .65f), .9f to m[2].mix(m[3], .2f), 1f to m[3])
        else Ramp(0f to m[1].mix(m[2], .55f), .45f to m[1].mix(m[2], .2f), .85f to m[0].mix(g, .4f), 1f to g)
    val cloud = if (night) m[0].mix(g, .25f) else m[2].mix(m[3], .25f)
    val edge = if (night) m[3].mix(m[4], .2f) else g
    val dusk = if (night) m[3].mix(m[4], .5f) else g
    val pixels = IntArray(SKY_W * SKY_H)
    for (row in 0 until SKY_H) {
        val y = (row + .5f) / SKY_H
        // Seen from the ground, bands of cloud get thinner towards the horizon.
        val far = 1f / (1.12f - y)
        val above = y - .030f
        val farAbove = 1f / (1.12f - above)
        val glow = exp(-((y - .93f) / .13f).pow(2))
        val ground = base.at(y)
        for (col in 0 until SKY_W) {
            val x = (col + .5f) / SKY_W
            val warp = fbm(x * 3.2f, y * 2f, 7, 3) - .5f
            val across = x * 4.2f * (.55f + .45f * far) + warp * 1.1f
            val n = fbm(across, y * 3f + far * 1.35f + warp * .9f, 11, 5)
            val bank = fbm(x * 2f + 3f, y * 2.2f + far * .55f, 23, 3)
            val c = smooth(.38f, .66f, n * .62f + bank * .38f)
            val lit = smooth(0f, .16f, fbm(across, above * 3f + farAbove * 1.35f + warp * .9f, 11, 5) - n + .06f)
            pixels[row * SKY_W + col] = if (night) ground.mix(cloud, c * .72f * (1f - .35f * glow))
                .mix(edge, lit * (1f - c * .5f) * .30f).mix(dusk, glow * .22f).argb()
            else ground.mix(cloud, c * .62f * (1f - .55f * glow))
                .mix(edge, lit * (1f - c * .6f) * .55f).mix(dusk, glow * .55f).argb()
        }
    }
    return pixelsToImage(pixels, SKY_W, SKY_H)
}

private fun paintWater(tones: DesignTones): ImageBitmap {
    val m = Array(4) { Rgb(tones.main[(it + 1) * 10]) }
    val night = tones.isDark
    val base = if (night) Ramp(0f to m[2], .16f to m[1], .6f to m[0], 1f to m[0])
        else Ramp(0f to m[1].mix(m[2], .5f), .18f to m[1], .6f to m[0], 1f to m[0])
    val shine = if (night) m[3] else Rgb(tones.ground)
    val pixels = IntArray(WATER_W * WATER_H)
    for (row in 0 until WATER_H) {
        val y = (row + .5f) / WATER_H
        val far = 1f / (y + .045f)
        val fade = if (night) .42f * exp(-y * 3.2f) else .65f * exp(-y * 2.6f)
        val ground = base.at(y)
        for (col in 0 until WATER_W) {
            val x = (col + .5f) / WATER_W
            val s = fbm(x * 5f + 2f, far * 1.15f, 31, 3)
            val r = fbm(x * 26f, far * 3.1f, 41, 2)
            pixels[row * WATER_W + col] = ground.mix(shine, smooth(.50f, .72f, s * .7f + r * .3f) * fade).argb()
        }
    }
    return pixelsToImage(pixels, WATER_W, WATER_H)
}

/** A tile of very fine black and white specks. It hides banding and does not shift the tone. */
private val grainBrush by lazy {
    val side = 128
    val random = kotlin.random.Random(0x5E7B0)
    val pixels = IntArray(side * side) { (random.nextInt(256) shl 24) or if (random.nextBoolean()) 0xFFFFFF else 0 }
    ShaderBrush(ImageShader(pixelsToImage(pixels, side, side), TileMode.Repeated, TileMode.Repeated))
}

internal fun DrawScope.drawGrain(alpha: Float) = drawRect(grainBrush, alpha = alpha)

// --- The shore ---

private object Shore {
    fun prepare() { headland; far; near; islet; haze; mirror; streak }

    /** Distant hills over the whole width of the panorama. */
    val far by lazy { hills(51, 74f, 15f, 0f) }
    val near by lazy { hills(57, 41f, 8f, -.6f) }

    private fun hills(seed: Int, wave: Float, height: Float, lift: Float) = Path().apply {
        moveTo(0f, .9f)
        for (i in 0..620) {
            val x = i * 2f
            val rise = ((fbm(x / wave, .5f, seed, 4) - .42f) * 2.4f).coerceIn(0f, 1f) *
                smooth(.02f, .2f, fbm(x / 230f, .2f, seed + 3, 2) - .35f)
            lineTo(x, lift - rise * height)
        }
        lineTo(1240f, .9f)
        close()
    }

    /** How high the headland stands at [x], 0..1: a long slope on the left, a short drop on the right. */
    private fun body(x: Float): Float {
        val t = x / 150f
        return if (t < 0f) (1f - abs(t / 1.9f).pow(2.2f)).coerceIn(0f, 1f) else (1f - abs(t / .86f).pow(1.9f)).coerceIn(0f, 1f)
    }
    private fun crest(x: Float): Float {
        val b = body(x)
        return 14f - 23f * b.pow(.9f) - (fbm((x + 290f) / 34f, .3f, 71, 3) - .5f) * 6f * sqrt(b)
    }
    private fun foot(x: Float): Float {
        val b = sqrt(body(x))
        return 14f + 13f * b + (fbm((x + 290f) / 13f, .7f, 77, 2) - .5f) * 3f * b
    }

    private val trees = listOf(-196 to 9, -187 to 13, -176 to 10, -150 to 8, -112 to 12, -103 to 17, -96 to 13, -88 to 20,
        -79 to 15, -71 to 24, -63 to 18, -54 to 27, -46 to 19, -38 to 22, -30 to 14, 24 to 13, 31 to 20, 38 to 15, 46 to 11, 62 to 8)

    private fun fir(x: Float, base: Float, height: Float, half: Float, seed: Int): List<Offset> {
        val tiers = 5
        val right = ArrayList<Offset>()
        for (i in 1..tiers) {
            val y = base - height * (1f - i / tiers.toFloat()).pow(1.05f)
            val w = half * (i / tiers.toFloat()).pow(.9f) * (.86f + .28f * hash(i, seed * 7 + 3, seed))
            right += Offset(w, y)
            if (i < tiers) right += Offset(w * .52f, y - height * .015f)
        }
        val lean = .9f + .2f * hash(3, seed * 7 + 3, seed)
        return listOf(Offset(x, base - height)) + right.map { Offset(x + it.x, it.y) } +
            right.asReversed().map { Offset(x - it.x * lean, it.y) }
    }

    /** Every solid shape of the headland as a closed outline: ground, firs, house, chimney. */
    private val outlines: List<List<Offset>> by lazy {
        buildList {
            val xs = (-285..129).map { it.toFloat() }
            add(xs.map { Offset(it, crest(it)) } + xs.asReversed().map { Offset(it, foot(it)) })
            trees.forEachIndexed { i, (dx, height) ->
                add(fir(dx.toFloat(), crest(dx.toFloat()) + 2f, height.toFloat(), height * .27f + 1.2f, i + 1))
            }
            val y = sill
            add(listOf(Offset(-8.5f, y), Offset(-8.5f, y - 8.5f), Offset(-10.5f, y - 7.6f), Offset(-3.8f, y - 15.5f),
                Offset(3.8f, y - 15.5f), Offset(10.5f, y - 7.6f), Offset(8.5f, y - 8.5f), Offset(8.5f, y)))
            add(listOf(Offset(2.2f, y - 18.5f), Offset(4.4f, y - 18.5f), Offset(4.4f, y - 11.5f), Offset(2.2f, y - 11.5f)))
        }
    }
    private val sill by lazy { crest(0f) + 1.5f }
    val panes = floatArrayOf(-4.2f, 1f)
    val paneTop by lazy { sill - 6.6f }

    val headland by lazy { Path().apply { outlines.forEach { outline(it) } } }

    val islet by lazy {
        Path().apply {
            fun high(x: Float) = (1f - (x / 46f) * (x / 46f)).coerceIn(0f, 1f)
            val xs = (-46..46 step 2).map { it.toFloat() }
            outline(xs.map { Offset(it, 6f - 9f * sqrt(high(it))) } + xs.asReversed().map { Offset(it, 6f + 3f * sqrt(high(it))) })
            listOf(-22 to 7, -14 to 11, -7 to 8, 4 to 13, 11 to 9, 19 to 6).forEachIndexed { i, (dx, height) ->
                outline(fir(dx.toFloat(), 7f - 9f * sqrt(high(dx.toFloat())), height.toFloat(), height * .26f + .8f, i + 40))
            }
        }
    }

    private fun Path.outline(points: List<Offset>) {
        points.forEachIndexed { i, p -> if (i == 0) moveTo(p.x, p.y) else lineTo(p.x, p.y) }
        close()
    }

    // The same shore out of focus, for glass and for the water. One pixel is three units.
    private const val CELL = 3
    val hazeAt = IntOffset(-330, -60)
    val hazeSize = IntSize(501, 120)
    private val coverage: Array<FloatArray> by lazy {
        val boxes = outlines.map { shape ->
            floatArrayOf(shape.minOf { it.x }, shape.minOf { it.y }, shape.maxOf { it.x }, shape.maxOf { it.y })
        }
        fun solid(x: Float, y: Float) = outlines.indices.any { i ->
            val b = boxes[i]
            x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3] && inside(outlines[i], x, y)
        }
        Array(hazeSize.height / CELL) { row ->
            FloatArray(hazeSize.width / CELL) { col ->
                var hits = 0
                for (sy in 0..1) for (sx in 0..1) {
                    if (solid(hazeAt.x + (col + .25f + sx * .5f) * CELL, hazeAt.y + (row + .25f + sy * .5f) * CELL)) hits++
                }
                hits / 4f
            }
        }
    }
    val haze by lazy { mask(blur(coverage, 2, 3)) }

    private const val MIRROR_AXIS = 27f
    val mirrorAt = IntOffset(-330, 24)
    val mirrorSize = IntSize(501, 69)
    val mirror by lazy {
        val source = blur(coverage, 1, 1)
        mask(Array(mirrorSize.height / CELL) { row ->
            val y = mirrorAt.y + (row + .5f) * CELL
            // Water shows the shore upside down and a little flattened, and loses it with the distance.
            val from = (MIRROR_AXIS - (y - MIRROR_AXIS) / .8f - hazeAt.y) / CELL - .5f
            val fade = (1f - (y - MIRROR_AXIS) / 64f).coerceIn(0f, 1f)
            FloatArray(hazeSize.width / CELL) { col ->
                val at = floor(from).toInt()
                val a = source.getOrNull(at)?.get(col) ?: 0f
                val b = source.getOrNull(at + 1)?.get(col) ?: 0f
                (a + (b - a) * (from - at)) * fade
            }
        })
    }

    val streakAt = IntOffset(-14, 30)
    val streakSize = IntSize(28, 104)
    val streak by lazy {
        mask(Array(streakSize.height * 3) { row ->
            val y = streakAt.y + (row + .5f) / 3f
            val along = (y - 30f) / 104f
            val half = 3.1f * (1f + along * 1.9f) * (1f + .45f * sin(y / 2.1f))
            val broken = .35f + .65f * sin(y / 1.55f).pow(2)
            FloatArray(streakSize.width * 3) { col ->
                val x = streakAt.x + (col + .5f) / 3f
                (1f - abs(x - sin(y / 6.5f) * 1.3f) / half).coerceIn(0f, 1f) * (1f - along).coerceIn(0f, 1f).pow(1.6f) * broken
            }
        })
    }

    private fun mask(rows: Array<FloatArray>): ImageBitmap {
        val w = rows[0].size
        return pixelsToImage(IntArray(rows.size * w) {
            ((rows[it / w][it % w].coerceIn(0f, 1f) * 255f).roundToInt() shl 24) or 0xFFFFFF
        }, w, rows.size)
    }

    private fun blur(source: Array<FloatArray>, radius: Int, passes: Int): Array<FloatArray> {
        var at = source
        val w = source[0].size
        repeat(passes) {
            val across = Array(at.size) { y -> FloatArray(w) { x -> mean(x, radius, w) { i -> at[y][i] } } }
            at = Array(at.size) { y -> FloatArray(w) { x -> mean(y, radius, across.size) { i -> across[i][x] } } }
        }
        return at
    }

    private inline fun mean(at: Int, radius: Int, count: Int, value: (Int) -> Float): Float {
        var sum = 0f
        for (i in at - radius..at + radius) if (i in 0 until count) sum += value(i)
        return sum / (2 * radius + 1)
    }

    private fun inside(shape: List<Offset>, x: Float, y: Float): Boolean {
        var odd = false
        var j = shape.lastIndex
        for (i in shape.indices) {
            val a = shape[i]
            val b = shape[j]
            if ((a.y > y) != (b.y > y) && x < (b.x - a.x) * (y - a.y) / (b.y - a.y) + a.x) odd = !odd
            j = i
        }
        return odd
    }
}

// --- Noise ---

private fun hash(x: Int, y: Int, seed: Int): Float {
    var n = x * 374761393 + y * 668265263 + seed * 1274126177
    n = (n xor (n ushr 13)) * 1274126177
    return ((n xor (n ushr 16)) and 0xFFFF) / 65535f
}

private fun noise(x: Float, y: Float, seed: Int): Float {
    val ix = floor(x).toInt()
    val iy = floor(y).toInt()
    val fx = x - ix
    val fy = y - iy
    val u = fx * fx * fx * (fx * (fx * 6f - 15f) + 10f)
    val v = fy * fy * fy * (fy * (fy * 6f - 15f) + 10f)
    val a = hash(ix, iy, seed)
    val b = hash(ix + 1, iy, seed)
    val c = hash(ix, iy + 1, seed)
    val d = hash(ix + 1, iy + 1, seed)
    return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

private fun fbm(x: Float, y: Float, seed: Int, octaves: Int): Float {
    var sum = 0f
    var total = 0f
    var weight = .5f
    var scale = 1f
    for (i in 0 until octaves) {
        sum += weight * noise(x * scale, y * scale, seed + i)
        total += weight
        weight *= .5f
        scale *= 2f
    }
    return sum / total
}

private fun smooth(from: Float, to: Float, x: Float): Float = ((x - from) / (to - from)).coerceIn(0f, 1f).let { it * it * (3f - 2f * it) }

private class Rgb(val r: Float, val g: Float, val b: Float) {
    constructor(color: Color) : this(color.red, color.green, color.blue)
    fun mix(to: Rgb, share: Float) = Rgb(r + (to.r - r) * share, g + (to.g - g) * share, b + (to.b - b) * share)
    fun argb(): Int = (0xFF shl 24) or (byte(r) shl 16) or (byte(g) shl 8) or byte(b)
    private fun byte(v: Float) = (v.coerceIn(0f, 1f) * 255f).roundToInt()
}

private class Ramp(private vararg val stops: Pair<Float, Rgb>) {
    fun at(t: Float): Rgb {
        val next = stops.indexOfFirst { it.first > t }
        if (next < 0) return stops.last().second
        if (next == 0) return stops.first().second
        val (from, a) = stops[next - 1]
        val (to, b) = stops[next]
        return a.mix(b, (t - from) / (to - from))
    }
}
