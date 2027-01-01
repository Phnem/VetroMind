package ai.vetro.ui.components

import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.NextMenu
import ai.vetro.ui.design.NextMenuItem
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.model.SpaceFile
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroColors
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** The sheet a file is read on: one tone per app theme, never pure black. */
@Composable
internal fun VetroColors.reading(): VetroColors = if (isNext) this else copy(canvas = if (isDark) Color(0xFF111111) else Color(0xFFFFFFFF))

/** A menu that stands apart from the card it opens over: its own tone, a hairline and a shadow. */
@Composable
internal fun VetroMenu(open: Boolean, close: () -> Unit, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    if (isNext) return NextMenu(open, close, modifier, content)
    val c = LocalVetroColors.current
    val hairline = with(LocalDensity.current) { 1f.toDp() }
    DropdownMenu(open, close, modifier, shape = RoundedCornerShape(22.dp), containerColor = c.menu, tonalElevation = 0.dp, shadowElevation = 14.dp,
        border = BorderStroke(hairline, c.rim), content = content)
}

@Composable
internal fun VetroMenuItem(item: FileMenuItem, close: () -> Unit) {
    if (isNext) return NextMenuItem(item.title, item.icon, { close(); item.act() })
    val c = LocalVetroColors.current
    DropdownMenuItem({ Text(item.title, color = c.textPrimary, fontSize = 14.sp) }, { close(); item.act() },
        leadingIcon = { Icon(item.icon, null, Modifier.size(18.dp), tint = c.textSecondary) })
}

/** Long files are laid out piece by piece, cut at line ends. */
internal fun readingPieces(text: String, size: Int = 1600): List<String> {
    val out = mutableListOf<String>()
    var from = 0
    while (from < text.length) {
        var to = (from + size).coerceAtMost(text.length)
        if (to < text.length) {
            val line = text.indexOf('\n', to)
            to = if (line in to..(to + size * 4)) line + 1 else text.lastIndexOf(' ', to).takeIf { it > from }?.plus(1) ?: to
        }
        // The break between two pieces is the gap between two items.
        out += text.substring(from, to).removeSuffix("\n").removeSuffix("\r")
        from = to
    }
    return out
}

internal fun readingPlace(state: LazyListState): Float {
    val info = state.layoutInfo
    val first = info.visibleItemsInfo.firstOrNull() ?: return 0f
    if (!state.canScrollBackward) return 0f
    if (!state.canScrollForward) return 1f
    val passed = (info.viewportStartOffset + info.beforeContentPadding - first.offset).coerceAtLeast(0).toFloat()
    if (info.totalItemsCount == 1) return (passed / (first.size - (info.viewportEndOffset - info.viewportStartOffset - info.beforeContentPadding - info.afterContentPadding)).coerceAtLeast(1)).coerceIn(0f, 1f)
    return ((first.index + passed / first.size.coerceAtLeast(1)) / info.totalItemsCount).coerceIn(0f, 1f)
}

private suspend fun goTo(state: LazyListState, place: Float) {
    val info = state.layoutInfo
    if (place >= .995f) { state.scrollToItem((info.totalItemsCount - 1).coerceAtLeast(0), Int.MAX_VALUE / 2); return }
    if (info.totalItemsCount == 1) {
        val item = info.visibleItemsInfo.firstOrNull() ?: return
        val view = info.viewportEndOffset - info.viewportStartOffset - info.beforeContentPadding - info.afterContentPadding
        state.scrollToItem(0, (place * (item.size - view)).roundToInt().coerceAtLeast(0)); return
    }
    val at = place * info.totalItemsCount
    val index = at.toInt().coerceIn(0, info.totalItemsCount - 1)
    val height = info.visibleItemsInfo.map { it.size }.average().takeIf { !it.isNaN() } ?: 0.0
    state.scrollToItem(index, ((at - index) * height).roundToInt())
}

private var readingSize by mutableIntStateOf(17)

/** Reads a text file inside the app, laid out like the reader of Vetro Collection. */
@Composable
internal fun TextReader(file: SpaceFile, text: String, actions: FileActions, close: () -> Unit) {
    val c = LocalVetroColors.current
    val state = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val kind = kindOf(file)
    val table = remember(text) { if (file.name.endsWith(".csv", true)) csv(text) else null }
    val formatted = file.name.endsWith(".md", true) || table != null
    var source by remember { mutableStateOf(false) }
    val plain = source || !formatted && kind != FileKind.Code
    val pieces = remember(text, plain) { if (plain) readingPieces(text) else emptyList() }
    var controls by remember { mutableStateOf(true) }
    LaunchedEffect(state) {
        // Reading on hides the controls, going back or reaching an end brings them up.
        snapshotFlow { Triple(state.isScrollInProgress && state.lastScrolledForward, state.isScrollInProgress && state.lastScrolledBackward, state.canScrollForward && state.canScrollBackward) }
            .distinctUntilChanged().collect { (on, back, middle) -> if (!middle || back) controls = true else if (on) controls = false }
    }
    Box(Modifier.fillMaxSize().background(c.canvas)) {
        SelectionContainer {
            LazyColumn(state = state, modifier = Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally,
                contentPadding = WindowInsets.safeDrawing.asPaddingValues().let { safe ->
                    PaddingValues(start = 20.dp, end = 20.dp, top = safe.calculateTopPadding() + 84.dp, bottom = safe.calculateBottomPadding() + 104.dp)
                }) {
                if (plain) items(pieces) { piece ->
                    Text(piece, color = c.textPrimary, fontSize = readingSize.sp, lineHeight = (readingSize * 1.55f).sp, modifier = Modifier.widthIn(max = 720.dp).fillMaxWidth())
                } else item {
                    Box(Modifier.widthIn(max = if (table != null || kind == FileKind.Code) 980.dp else 720.dp).fillMaxWidth()) {
                        when {
                            table != null -> TableView(table)
                            kind == FileKind.Code -> VetroCodeBlockCard(file.name.substringAfterLast('.'), text)
                            else -> VetroMessageRenderer(text)
                        }
                    }
                }
            }
        }
        ReaderBar(file, actions, close, Modifier.align(Alignment.TopCenter), if (!formatted) null
            else FileMenuItem(if (source) "Показать оформление" else "Показать исходник", MindIcons.Code) { source = !source })
        val scrolls by remember { derivedStateOf { state.canScrollForward || state.canScrollBackward } }
        AnimatedVisibility(controls && (scrolls || plain), Modifier.align(Alignment.BottomCenter),
            enter = slideInVertically(MotionTokens.springSurface()) { it } + fadeIn(MotionTokens.easeEnter()),
            exit = slideOutVertically(MotionTokens.springExit()) { it } + fadeOut(MotionTokens.easeExit())) {
            Box(Modifier.fillMaxWidth().background(Brush.verticalGradient(0f to c.canvas.copy(alpha = 0f), .34f to c.canvas))
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom)).padding(start = 20.dp, end = 20.dp, top = 34.dp, bottom = 14.dp), contentAlignment = Alignment.Center) {
                Row(Modifier.widthIn(max = 560.dp).fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = spacedBy(12.dp)) {
                    if (scrolls) {
                        val place by remember { derivedStateOf { readingPlace(state) } }
                        PlaceSlider(place, Modifier.weight(1f)) { scope.launch { goTo(state, it) } }
                        Text("${(place * 100).roundToInt()} %", color = c.textSecondary, fontSize = 13.sp, textAlign = TextAlign.End, modifier = Modifier.width(44.dp))
                    } else Spacer(Modifier.weight(1f))
                    if (plain) SizeButton()
                }
            }
        }
    }
}

/** Close on the left, the name in the middle, everything else behind the bubble on the right. */
@Composable
internal fun ReaderBar(file: SpaceFile, actions: FileActions, close: () -> Unit, modifier: Modifier = Modifier, extra: FileMenuItem? = null) {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    Row(modifier.fillMaxWidth().background(Brush.verticalGradient(0f to c.canvas, .78f to c.canvas, 1f to c.canvas.copy(alpha = 0f)))
        .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)).padding(start = 14.dp, end = 14.dp, top = 8.dp, bottom = 18.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Bubble { VetroIconAction(MindIcons.Close, "Закрыть", close, size = 46.dp, iconSize = 18.dp, shape = CircleShape) }
        Column(Modifier.weight(1f).padding(horizontal = 12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(file.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Text(listOfNotNull(kindOf(file).title, file.size.takeIf { it > 0 }?.let(::formatSize)).joinToString(" · "), color = c.textMuted, fontSize = 12.sp, maxLines = 1)
        }
        Box {
            Bubble { VetroIconAction(Icons.Outlined.MoreVert, "Действия с файлом ${file.name}", { open = true }, size = 46.dp, iconSize = 20.dp, shape = CircleShape) }
            VetroMenu(open, { open = false }) { (listOfNotNull(extra) + actions.menu(file, reading = true)).forEach { VetroMenuItem(it) { open = false } } }
        }
    }
}

@Composable
private fun Bubble(content: @Composable () -> Unit) {
    val c = LocalVetroColors.current
    val hairline = with(LocalDensity.current) { 1f.toDp() }
    Box(Modifier.background(c.menu, CircleShape).border(hairline, c.rim, CircleShape)) { content() }
}

@Composable
private fun SizeButton() {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    Box {
        Box(Modifier.size(46.dp).background(c.actionFill.orNext { active }, CircleShape).vetroClickable(CircleShape) { open = true }.semantics { contentDescription = "Размер текста" }, contentAlignment = Alignment.Center) {
            Text("Aa", color = c.onActionFill.orNext { ink }, fontSize = 17.sp, fontWeight = FontWeight.Medium)
        }
        VetroMenu(open, { open = false }) {
            Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Step("A", 14, "Мельче", readingSize > 13) { readingSize-- }
                Text("$readingSize", color = c.textSecondary, fontSize = 14.sp, textAlign = TextAlign.Center, modifier = Modifier.width(34.dp))
                Step("A", 22, "Крупнее", readingSize < 28) { readingSize++ }
            }
        }
    }
}

@Composable
private fun Step(label: String, size: Int, hint: String, enabled: Boolean, act: () -> Unit) {
    val c = LocalVetroColors.current
    Box(Modifier.size(48.dp).vetroClickable(CircleShape, hoverColor = c.fillHover, pressColor = c.fillPressed, enabled = enabled, onClick = act).semantics { contentDescription = hint }, contentAlignment = Alignment.Center) {
        Text(label, color = if (enabled) c.textPrimary else c.textQuaternary, fontSize = size.sp, fontWeight = FontWeight.Medium)
    }
}

/** The capsule with ticks from the book reader: filled up to the thumb. */
@Composable
private fun PlaceSlider(place: Float, modifier: Modifier, seek: (Float) -> Unit) {
    val c = LocalVetroColors.current
    val go by rememberUpdatedState(seek)
    var held by remember { mutableFloatStateOf(-1f) }
    val shown = if (held >= 0f) held else place
    val fill = c.actionFill.orNext { main[80] }
    Canvas(modifier.height(28.dp).semantics {
        contentDescription = "Место в файле"
        progressBarRangeInfo = ProgressBarRangeInfo(place, 0f..1f)
        setProgress { go(it); true }
    }.pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown()
            down.consume()
            val radius = size.height / 2f
            fun at(x: Float) = ((x - radius) / (size.width - 2 * radius).coerceAtLeast(1f)).coerceIn(0f, 1f).also { held = it; go(it) }
            at(down.position.x)
            while (true) {
                val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                change.consume()
                if (!change.pressed) break
                at(change.position.x)
            }
            held = -1f
        }
    }) {
        val radius = size.height / 2f
        val thumb = radius + shown * (size.width - 2 * radius)
        drawRoundRect(c.canvas, cornerRadius = CornerRadius(radius))
        clipPath(Path().apply { addRoundRect(RoundRect(Rect(Offset.Zero, size), CornerRadius(radius))) }) {
            drawRect(c.inset)
            drawRect(fill, size = Size(thumb, size.height))
            for (i in 1..11) {
                val x = size.width * i / 12f
                drawLine(if (x < thumb) c.onActionFill.copy(alpha = .4f) else c.textPrimary.copy(alpha = .2f), Offset(x, size.height * .3f), Offset(x, size.height * .7f), 2.dp.toPx(), StrokeCap.Round)
            }
        }
        drawCircle(c.canvas, radius + 1.dp.toPx(), Offset(thumb, radius))
        drawCircle(fill, radius - 2.dp.toPx(), Offset(thumb, radius))
    }
}
