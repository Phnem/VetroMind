package ai.vetro

import ai.vetro.ui.components.*
import ai.vetro.ui.glass.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.*
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.*
import androidx.compose.foundation.interaction.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.MoreHoriz
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.*
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import kotlin.math.roundToInt

// Collection NavGraph: the departing surface recedes under the incoming page.
internal fun collectionTransition(forward: Boolean): ContentTransform {
    val spec = if (forward) {
        slideInHorizontally(MotionTokens.sheetPresent()) { it } togetherWith
            scaleOut(MotionTokens.sheetPresent(), targetScale = .92f)
    } else {
        scaleIn(MotionTokens.tweenStandard(), initialScale = .92f) togetherWith
            slideOutHorizontally(MotionTokens.tweenStandard()) { it }
    }
    spec.targetContentZIndex = if (forward) 1f else -1f
    return spec
}

private sealed interface DockId {
    data class Page(val section: NavSection) : DockId
    data object More : DockId
}

/**
 * Collection-style dock: one capsule with the pages and a "..." slot, plus a separate round
 * search bubble. Pages that do not fit in the capsule live behind "...".
 */
/** Order of the swipeable pages on a phone: the dock's own pages first, then the ones behind "...". */
internal val PhoneSections = listOf(
    NavSection.Chat, NavSection.System, NavSection.Settings,
    NavSection.Models, NavSection.Cloud, NavSection.Pipelines,
)

/**
 * Swipe between screens like the Vetro Collection workspace: the page with the larger index slides over
 * its neighbour, which sinks back (scale, parallax, dim) instead of travelling along with the finger.
 */
@Composable
internal fun SectionPager(
    active: NavSection,
    onActive: (NavSection) -> Unit,
    historyVisible: Boolean,
    onHistory: (Boolean) -> Unit,
    history: @Composable () -> Unit,
    content: @Composable (NavSection) -> Unit,
) {
    // One pager owns the entire swipe. History is page 0, left of Chat, without a dock item:
    // swipe right from Chat to open it, swipe left to go back.
    val target = when (active) {
        NavSection.Chat -> if (historyVisible) 0 else 1
        else -> PhoneSections.indexOf(active) + 1
    }
    val pager = androidx.compose.foundation.pager.rememberPagerState(target) { PhoneSections.size + 1 }
    val focus = androidx.compose.ui.platform.LocalFocusManager.current
    PageBack(active == NavSection.Chat && historyVisible) { onHistory(false) }
    LaunchedEffect(target) {
        if (pager.targetPage != target) pager.animateScrollToPage(target, animationSpec = MotionTokens.sheetPresent())
    }
    LaunchedEffect(pager) {
        snapshotFlow { pager.settledPage }.collect { page ->
            if (page == 0) focus.clearFocus()
            onHistory(page == 0)
            onActive(PhoneSections[(page - 1).coerceAtLeast(0)])
        }
    }
    // Position on screen in page widths: 0 centred, +1 waiting on the right, -1 gone to the left.
    fun offsetOf(index: Int) = (index - pager.currentPage) - pager.currentPageOffsetFraction
    // How far a neighbour covers this page: history comes over Chat from the left, each later page from the right.
    fun depthOf(index: Int): Float {
        val offset = offsetOf(index)
        val covered = index > 0 && (offset < 0f || index == 1 && offset > 0f)
        return if (covered) kotlin.math.abs(offset).coerceAtMost(1f) else 0f
    }
    androidx.compose.foundation.pager.HorizontalPager(
        state = pager, modifier = Modifier.fillMaxSize(), beyondViewportPageCount = 1, overscrollEffect = null,
    ) { index ->
        Box(Modifier.fillMaxSize()
            // History lies on top of Chat although its index is lower.
            .zIndex(if (index == 0) 1f else 0f)
            .graphicsLayer {
                val depth = depthOf(index)
                if (depth > 0f) {
                    val scale = 1f - .06f * depth
                    scaleX = scale; scaleY = scale
                    // A fully covered page must no longer intercept touches in transparent areas.
                    translationX = if (depth < 1f) -offsetOf(index) * size.width * .75f else 0f
                }
            }
            .drawWithContent {
                drawContent()
                val depth = depthOf(index)
                if (depth > 0f) drawRect(Color.Black, alpha = .28f * depth)
            }) {
            if (index == 0) history() else content(PhoneSections[index - 1])
        }
    }
}

@Composable
internal fun MobileNavigation(
    selected: NavSection, select: (NavSection) -> Unit, newChat: () -> Unit, search: () -> Unit,
    backdrop: VetroBackdropState, modifier: Modifier, startOpen: Boolean = false,
) {
    var more by remember { mutableStateOf(startOpen) }
    var origin by remember { mutableStateOf<Rect?>(null) }
    var container by remember { mutableStateOf<Rect?>(null) }
    val s = vetroStrings()
    val en = s.langCode == "en"
    val primary = listOf(NavSection.Chat, NavSection.System, NavSection.Settings)
    val overflow = listOf(NavSection.Models, NavSection.Cloud, NavSection.Pipelines)
    Box(modifier.fillMaxSize().onGloballyPositioned { container = it.boundsInRoot() }) {
        DockMoreMenu(
            expanded = more, origin = origin, container = container, backdrop = backdrop, onDismiss = { more = false },
            rows = listOf(MoreRow(MindIcons.Edit, s.newChat, false) { newChat() }) + overflow.map { item ->
                MoreRow(item.icon, if (item == NavSection.Models && !en) "Магазин моделей" else item.localizedTitle(s), selected == item) { select(item) }
            },
        )
        VetroFloatingCapsuleDock(
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 16.dp),
            items = primary.map { DockId.Page(it) as DockId to it.icon } + (DockId.More to Icons.Rounded.MoreHoriz),
            selected = if (more || selected in overflow) DockId.More else DockId.Page(selected),
            onSelect = { id ->
                when (id) {
                    is DockId.Page -> { more = false; select(id.section) }
                    DockId.More -> more = !more
                }
            },
            onItemBounds = { id, bounds -> if (id == DockId.More) origin = bounds },
            backdrop = backdrop,
            description = { id -> when (id) {
                is DockId.Page -> id.section.localizedTitle(s)
                DockId.More -> if (en) "More" else "Ещё"
            } },
            actionIcon = MindIcons.Search,
            actionDescription = if (en) "Search" else "Поиск", onActionClick = search,
        )
    }
}

internal class MoreRow(val icon: ImageVector, val text: String, val active: Boolean, val click: () -> Unit)

/**
 * The "..." menu grows out of its dock slot (Collection's TtmMenu): one glass shell expands from the slot's
 * bounds to the menu rectangle on a spring while a scrim fades in, and the rows appear one after another,
 * nearest-to-the-button first. Closing is the same motion backwards, without a bounce.
 */
@Composable
private fun DockMoreMenu(
    expanded: Boolean, origin: Rect?, container: Rect?, backdrop: VetroBackdropState,
    rows: List<MoreRow>, onDismiss: () -> Unit,
) {
    val c = LocalVetroColors.current
    val density = androidx.compose.ui.platform.LocalDensity.current
    val shell by androidx.compose.animation.core.animateFloatAsState(
        if (expanded) 1f else 0f,
        if (expanded) MotionTokens.menuPop() else MotionTokens.sheetDismissForced(), label = "dockMore",
    )
    val scrim by androidx.compose.animation.core.animateFloatAsState(
        if (expanded) (if (c.isDark) .42f else .22f) else 0f, MotionTokens.tweenStandard(), label = "dockMoreScrim",
    )
    if (!expanded && shell <= .01f) return
    if (origin == null || container == null) return
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().drawBehind { drawRect(Color.Black, alpha = scrim) }
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = onDismiss))
        val menuW = with(density) { 240.dp.toPx() }
        val rowH = with(density) { 52.dp.toPx() }
        val pad = with(density) { 8.dp.toPx() }
        val menuH = rowH * rows.size + pad * 2
        val gap = with(density) { 12.dp.toPx() }
        val right = origin.right.coerceAtMost(container.right - with(density) { 12.dp.toPx() })
        val target = Rect(right - menuW, origin.top - gap - menuH, right, origin.top - gap)
        fun bounds(): Rect {
            val p = shell
            return Rect(
                lerp(origin.left, target.left, p), lerp(origin.top, target.top, p),
                lerp(origin.right, target.right, p), lerp(origin.bottom, target.bottom, p),
            ).translate(-container.left, -container.top)
        }
        val shape = RoundedCornerShape(26.dp)
        Box(
            Modifier
                .layout { measurable, _ ->
                    val b = bounds()
                    val w = b.width.roundToInt().coerceAtLeast(1)
                    val h = b.height.roundToInt().coerceAtLeast(1)
                    val placeable = measurable.measure(Constraints.fixed(w, h))
                    layout(w, h) { placeable.place(b.left.roundToInt(), b.top.roundToInt()) }
                }
                .clip(shape).vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Dock, c.isDark),
            contentAlignment = Alignment.BottomEnd,
        ) {
            Column(
                Modifier.requiredSize(with(density) { menuW.toDp() }, with(density) { menuH.toDp() })
                    .padding(vertical = 8.dp)
                    .graphicsLayer {
                        alpha = ((shell - .25f) / .45f).coerceIn(0f, 1f)
                        val k = (.82f + .18f * shell.coerceIn(0f, 1f))
                        scaleX = k; scaleY = k
                        transformOrigin = androidx.compose.ui.graphics.TransformOrigin(1f, 1f)
                    },
            ) {
                rows.forEachIndexed { index, row ->
                    Box(Modifier.graphicsLayer {
                        val fromBottom = rows.lastIndex - index
                        val start = .45f + minOf(.07f, (.97f - .45f - .22f) / (rows.size - 1).coerceAtLeast(1)) * fromBottom
                        val reveal = ((shell - start) / .22f).coerceIn(0f, 1f)
                        alpha = reveal
                        translationY = (1f - reveal) * 10.dp.toPx()
                    }) { MenuAction(row.icon, row.text, row.active) { onDismiss(); row.click() } }
                }
            }
        }
    }
}

private fun lerp(a: Float, b: Float, t: Float) = a + (b - a) * t

@Composable
internal fun MenuAction(icon: ImageVector, text: String, active: Boolean = false, click: () -> Unit) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().heightIn(min = 50.dp)
        .background(if (active) c.fillSelected else Color.Transparent, CircleShape)
        .vetroClickable(shape = CircleShape, onClick = click).padding(horizontal = 16.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, null, tint = c.textPrimary, modifier = Modifier.size(21.dp))
        Text(text, color = c.textPrimary, fontSize = 15.sp)
    }
}

/** A menu row with a chevron that unfolds its children in place. */
@Composable
internal fun MenuGroup(icon: ImageVector, text: String, content: @Composable ColumnScope.() -> Unit) {
    val c = LocalVetroColors.current
    var open by remember { mutableStateOf(false) }
    val turn by androidx.compose.animation.core.animateFloatAsState(if (open) 180f else 0f, MotionTokens.springObject(), label = "chevron")
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth().heightIn(min = 50.dp).vetroClickable(shape = CircleShape, onClick = { open = !open })
            .padding(horizontal = 16.dp, vertical = 9.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, null, tint = c.textPrimary, modifier = Modifier.size(21.dp))
            Text(text, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            Icon(MindIcons.Down, if (open) "−" else "+", tint = c.textMuted,
                modifier = Modifier.size(17.dp).graphicsLayer { rotationZ = turn })
        }
        AnimatedVisibility(open, enter = expandVertically(MotionTokens.springSurface()) + fadeIn(MotionTokens.easeEnter()),
            exit = shrinkVertically(MotionTokens.springExit()) + fadeOut(MotionTokens.easeExit())) {
            Column(Modifier.padding(start = 24.dp), content = content)
        }
    }
}

@Composable
internal fun SubMenuAction(text: String, click: () -> Unit) {
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).vetroClickable(shape = CircleShape, onClick = click)
        .padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Spacer(Modifier.size(5.dp).background(c.textMuted, CircleShape))
        Text(text, color = c.textPrimary, fontSize = 14.sp, maxLines = 1)
    }
}

@Composable
internal fun DesktopBubbles(
    modifier: Modifier, active: NavSection, select: (NavSection) -> Unit,
    newChat: () -> Unit, search: () -> Unit, pair: (() -> Unit)?,
) {
    val hover = remember { MutableInteractionSource() }
    val open by hover.collectIsHoveredAsState()
    val dark = LocalVetroColors.current.isDark
    val width by animateDpAsState(if (open) 212.dp else 48.dp, MotionTokens.sheetPresent(), label = "rail")
    val s = vetroStrings()
    Column(modifier.width(width).hoverable(hover).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(9.dp)) {
        @Composable fun bubble(icon: ImageVector, label: String, selected: Boolean = false, click: () -> Unit) {
            val fill by androidx.compose.animation.animateColorAsState(when {
                selected && dark -> Color.White
                selected -> Color(0xFF101216)
                dark -> Color(0xFF293342)
                else -> Color.White.copy(.9f)
            }, label = "railFill")
            val ink = if (dark == selected) Color(0xFF141619) else Color.White
            Row(Modifier.height(48.dp).fillMaxWidth().background(fill, CircleShape)
                .vetroClickable(shape = CircleShape, hoverColor = ink.copy(.09f), onClick = click),
                verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
                    Icon(icon, label, tint = ink, modifier = Modifier.size(22.dp))
                }
                if (width > 52.dp) Text(label, maxLines = 1, softWrap = false, fontSize = 14.sp, color = ink)
            }
        }
        bubble(MindIcons.Edit, s.newChat, click = newChat)
        bubble(MindIcons.Search, if (s.langCode == "en") "Search" else "Поиск", click = search)
        NavSection.entries.forEach { item -> bubble(item.icon, item.localizedTitle(s), item == active) { select(item) } }
        if (pair != null) bubble(MindIcons.Scan, s.pairDevice, click = pair)
    }
}
