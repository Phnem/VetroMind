package ai.vetro.ui.design

import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.animation.core.Animatable
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import ai.vetro.ui.components.Orb
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.shape.RoundedCornerShape as FoundationCornerShape

/** Cards of the new design. */
internal val PaneShape = FoundationCornerShape(24.dp)
private val RowShape = FoundationCornerShape(16.dp)

/** Its children one below the other with a hairline between them; the first [skip] of them belong together. */
@Composable
internal fun Ruled(modifier: Modifier = Modifier, skip: Int = 0, content: @Composable () -> Unit) {
    val line = LocalDesignTones.current.hairline
    var cuts by remember { mutableStateOf(emptyList<Int>()) }
    Layout(content, modifier.drawBehind {
        val inset = 16.dp.toPx()
        cuts.forEach { drawRect(line, Offset(inset, it - .5f), Size(size.width - 2 * inset, 1f)) }
    }) { rows, constraints ->
        val bodies = rows.map { it.measure(constraints.copy(minHeight = 0)) }
        val places = ArrayList<Int>(bodies.size)
        var y = 0
        bodies.forEachIndexed { i, body ->
            // Something folded away has no height and no line of its own.
            if (body.height > 0 && y > 0 && i > skip) places += y
            y += body.height
        }
        cuts = places
        layout(bodies.maxOfOrNull { it.width } ?: constraints.minWidth, y.coerceIn(constraints.minHeight, constraints.maxHeight)) {
            var at = 0
            bodies.forEach { it.placeRelative(0, at); at += it.height }
        }
    }
}

/** Rows of one kind on one pane of glass, instead of a stack of cards. */
@Composable
internal fun NextList(modifier: Modifier = Modifier, title: String? = null, note: String? = null, content: @Composable () -> Unit) {
    val tones = LocalDesignTones.current
    val headed = title != null || note != null
    Ruled(modifier.fillMaxWidth().pane(PaneShape).clip(PaneShape).padding(top = if (headed) 0.dp else 8.dp, bottom = 8.dp), skip = if (headed) 1 else 0) {
        if (headed) Column(Modifier.fillMaxWidth().padding(start = 16.dp, top = 16.dp, end = 16.dp, bottom = 8.dp)) {
            if (title != null) Text(title, color = tones.ink, fontSize = TextRole.Body.size, fontWeight = FontWeight.SemiBold)
            if (note != null) Text(note, color = tones.inkSoft, fontSize = TextRole.Caption.size)
        }
        content()
    }
}

/**
 * One row of a [NextList]: what it is, a word about it, and a control or an arrow at the end. A [status] shares the line
 * with the title, so that the note below has the whole width.
 */
@Composable
internal fun NextRow(
    title: String, modifier: Modifier = Modifier, note: String? = null, icon: ImageVector? = null,
    lit: Boolean = false, arrow: Boolean = false, enabled: Boolean = true,
    status: (@Composable () -> Unit)? = null, end: (@Composable RowScope.() -> Unit)? = null,
    // Last, so that a block after the call is the tap: taken for content it would run on every composition.
    onClick: (() -> Unit)? = null,
) {
    val tones = LocalDesignTones.current
    // What lights up under the finger lies inside the pane and is concentric with it.
    val place = modifier.fillMaxWidth().padding(horizontal = 8.dp)
    Row((if (onClick == null) place else place.pressable(RowShape, enabled, fill = if (lit) tones.active else Color.Transparent, onClick = onClick))
        .fillMaxWidth().heightIn(min = 56.dp).padding(8.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        if (icon != null) Icon(icon, null, Modifier.size(20.dp), if (lit) tones.ink else tones.inkSoft)
        Column(Modifier.weight(1f)) {
            SideBySide(Arrangement.SpaceBetween, Modifier.fillMaxWidth()) {
                Text(title, color = tones.ink, fontSize = TextRole.Body.size, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                status?.invoke()
            }
            if (!note.isNullOrBlank()) Text(note, color = tones.inkSoft, fontSize = TextRole.Caption.size)
        }
        end?.invoke(this)
        if (arrow) Icon(MindIcons.Right, null, Modifier.size(16.dp), tones.inkSoft)
    }
}

/** A figure whose digits roll to their new values, each one on its own spring. */
@Composable
internal fun RollingText(
    text: String, modifier: Modifier = Modifier, role: TextRole = TextRole.Display, color: Color = LocalDesignTones.current.ink,
    weight: FontWeight = FontWeight.SemiBold,
) = Row(modifier.clearAndSetSemantics { this.text = AnnotatedString(text) }) {
    text.forEachIndexed { i, letter ->
        // Counted from the end, so that 9 turning into 10 rolls the last digit and adds one before it.
        key(text.length - i) {
            if (!letter.isDigit()) Text(letter.toString(), color = color, fontSize = role.size, fontWeight = weight)
            else AnimatedContent(letter, transitionSpec = {
                val up = if (targetState > initialState) 1 else -1
                (slideInVertically(MotionTokens.glide()) { up * it } + fadeIn(MotionTokens.easeEnter())) togetherWith
                    (slideOutVertically(MotionTokens.glide()) { -up * it } + fadeOut(MotionTokens.easeExit())) using SizeTransform(clip = false)
            }, label = "digit") { Text(it.toString(), color = color, fontSize = role.size, fontWeight = weight) }
        }
    }
}

/**
 * Content dissolves before it reaches what floats at the upper and the lower edge, instead of showing between it: [top] and
 * [bottom] are the px kept for that, and the content fades out over the first [fade] of them.
 */
internal fun Modifier.dissolving(top: () -> Float = { 0f }, bottom: () -> Float = { 0f }, fade: Dp = 32.dp): Modifier =
    graphicsLayer { compositingStrategy = if (top() > 0f || bottom() > 0f) CompositingStrategy.Offscreen else CompositingStrategy.Auto }
        .drawWithContent {
            drawContent()
            val above = top()
            val below = bottom()
            val soft = fade.toPx()
            val shades = listOf(Color.Transparent, Color.Black)
            if (above > 0f) drawRect(Brush.verticalGradient(shades, (above - soft).coerceAtLeast(0f), above), size = Size(size.width, above), blendMode = BlendMode.DstIn)
            val edge = size.height - below
            if (below > 0f) drawRect(Brush.verticalGradient(shades.reversed(), edge, edge + soft), Offset(0f, edge), Size(size.width, below), blendMode = BlendMode.DstIn)
        }

/** Something arriving on a page: it rises into its place, each one a moment after the one before, on a spring of its own. */
@Composable
internal fun Modifier.entering(order: Int): Modifier {
    val rise = remember { Animatable(0f) }
    val light = remember { Animatable(0f) }
    LaunchedEffect(Unit) {
        delay(order.coerceIn(0, MotionTokens.StaggerMaxItems) * MotionTokens.StaggerMillis.toLong())
        launch { light.animateTo(1f, MotionTokens.easeEnter(MotionTokens.DurationStandardMillis)) }
        rise.animateTo(1f, MotionTokens.present())
    }
    return graphicsLayer {
        alpha = light.value
        translationY = (1f - rise.value) * 24.dp.toPx()
    }
}

/** Something small that pops up beside what called it: it grows from [origin], overshoots a little and settles. */
@Composable
internal fun Modifier.blooming(origin: TransformOrigin): Modifier {
    val grown = remember { Animatable(0f) }
    LaunchedEffect(Unit) { grown.animateTo(1f, MotionTokens.bloom()) }
    return graphicsLayer {
        val at = grown.value
        scaleX = .6f + .4f * at
        scaleY = scaleX
        alpha = (at * 2.2f).coerceIn(0f, 1f)
        transformOrigin = origin
    }
}

/** True below a dock: the page dissolves before it reaches the dock, and no half-covered text is left beside it. */
internal val LocalDockBelow = staticCompositionLocalOf { false }

/**
 * A page with a large title, like on iOS: once the title has been scrolled away, its small copy settles at the top and
 * the content dissolves below it. [title] is null for pages whose header never scrolls.
 */
@Composable
internal fun TitledPage(title: String?, modifier: Modifier = Modifier, back: (() -> Unit)? = null, content: @Composable () -> Unit) {
    // The page below is the same in both designs, so that switching between them keeps its scroll position.
    val travel = LocalTravel.current.takeIf { isNext && title != null }
    val density = LocalDensity.current
    val gone by remember(travel, density) { derivedStateOf { travel != null && travel.px > with(density) { 48.dp.toPx() } } }
    val small by animateFloatAsState(if (gone) 1f else 0f, MotionTokens.springSurface(), label = "smallTitle")
    val dock = isNext && LocalDockBelow.current
    val keyboard = WindowInsets.ime
    Box(modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().then(if (travel == null && !dock) Modifier else Modifier.dissolving(
            top = { with(density) { (small * 80.dp.toPx()).coerceAtLeast(0f) } },
            // The keyboard covers the dock, and the field in use stands right above it.
            bottom = { if (dock && keyboard.getBottom(density) == 0) with(density) { 96.dp.toPx() } else 0f }))) { content() }
        if (title != null && travel != null && small > .01f) Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 16.dp).graphicsLayer {
            alpha = small.coerceIn(0f, 1f)
            translationY = (1f - small) * 16.dp.toPx()
        }, Alignment.Center) {
            if (back != null) Orb(MindIcons.Left, if (vetroStrings().langCode == "en") "Back" else "Назад", Modifier.align(Alignment.CenterStart), onClick = back)
            Text(title, Modifier.padding(horizontal = 56.dp), LocalDesignTones.current.ink, TextRole.Body.size, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}
