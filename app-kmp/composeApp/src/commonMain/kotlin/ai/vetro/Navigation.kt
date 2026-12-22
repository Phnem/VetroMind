package ai.vetro

import ai.vetro.ui.components.*
import ai.vetro.ui.glass.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.*
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.*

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

/** False on a page that is composed but not the one on screen, so that it leaves Back alone. */
internal val LocalPageActive = compositionLocalOf { true }

/** The pages of a phone, in the dock's order. They swipe; history lies to the left of Chat. */
internal val PhoneSections = listOf(NavSection.Chat, NavSection.System, NavSection.Settings, NavSection.Models)

/** Sections opened from the history menu. They cover the pages and Back returns to what was underneath. */
internal val PhoneOverlays = listOf(NavSection.Cloud, NavSection.Pipelines)

@Composable
internal fun rememberSectionPagerState(active: NavSection, historyVisible: Boolean): PagerState {
    // Page 0 is history; an overlay has no page of its own and keeps the one underneath.
    val first = if (active in PhoneSections && active != NavSection.Chat) PhoneSections.indexOf(active) + 1
        else if (historyVisible) 0 else 1
    return rememberPagerState(first) { PhoneSections.size + 1 }
}

/** How much of the screen the history menu covers: 0 on Chat, 1 when it is fully open. */
internal fun historyCover(pager: PagerState): Float =
    (1f - pager.currentPage - pager.currentPageOffsetFraction).coerceIn(0f, 1f)

/**
 * Keeps the dock where it is while the history menu slides over it, exactly like the chat underneath: the covered
 * part is not drawn and the rest is dimmed. Nothing is removed, so the dock is simply there when the menu leaves.
 */
internal fun Modifier.underHistory(cover: () -> Float): Modifier = this
    // A fully covered dock must not take the taps meant for the menu's bottom buttons.
    .offset { if (cover() >= .999f) IntOffset(constraintsOffscreen, 0) else IntOffset.Zero }
    .graphicsLayer { compositingStrategy = if (cover() > 0f) CompositingStrategy.Offscreen else CompositingStrategy.Auto }
    .drawWithContent {
        val covered = cover()
        if (covered <= 0f) drawContent()
        else clipRect(left = size.width * covered) {
            this@drawWithContent.drawContent()
            drawRect(Color.Black, alpha = .28f * covered, blendMode = BlendMode.SrcAtop)
        }
    }

private const val constraintsOffscreen = -100_000

/**
 * Swipe between screens like the Vetro Collection workspace: the page with the larger index slides over
 * its neighbour, which sinks back (scale, parallax, dim) instead of travelling along with the finger.
 * The history menu is different: it covers Chat like a side menu, and Chat does not move at all.
 */
@Composable
internal fun SectionPager(
    active: NavSection,
    onActive: (NavSection) -> Unit,
    historyVisible: Boolean,
    onHistory: (Boolean) -> Unit,
    history: @Composable () -> Unit,
    pager: PagerState = rememberSectionPagerState(active, historyVisible),
    content: @Composable (NavSection) -> Unit,
) {
    val overlay = active.takeIf { it in PhoneOverlays }
    val target = when {
        overlay != null -> pager.currentPage
        active == NavSection.Chat -> if (historyVisible) 0 else 1
        else -> PhoneSections.indexOf(active) + 1
    }
    val focus = LocalFocusManager.current
    val covered by rememberUpdatedState(overlay != null)
    fun under() = PhoneSections[(pager.currentPage - 1).coerceAtLeast(0)]
    // Screens register their own Back handlers later and so take it first.
    PageBack(overlay != null) { onActive(under()) }
    PageBack(overlay == null && active != NavSection.Chat) { onActive(NavSection.Chat) }
    PageBack(overlay == null && active == NavSection.Chat && historyVisible) { onHistory(false) }
    LaunchedEffect(target, overlay) {
        if (overlay == null && pager.targetPage != target) {
            pager.animateScrollToPage(target, animationSpec = MotionTokens.sheetPresent())
        } else if (overlay != null) focus.clearFocus()
    }
    LaunchedEffect(pager) {
        snapshotFlow { pager.settledPage }.collect { page ->
            if (covered) return@collect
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
        val hidden = index > 0 && (offset < 0f || index == 1 && offset > 0f)
        return if (hidden) kotlin.math.abs(offset).coerceAtMost(1f) else 0f
    }
    Box(Modifier.fillMaxSize()) {
        HorizontalPager(
            state = pager, modifier = Modifier.fillMaxSize(), beyondViewportPageCount = 1, overscrollEffect = null,
        ) { index ->
            Box(Modifier.fillMaxSize()
                // History lies on top of Chat although its index is lower.
                .zIndex(if (index == 0) 1f else 0f)
                .graphicsLayer {
                    val depth = depthOf(index)
                    val offset = offsetOf(index)
                    if (index == 1 && offset > 0f) {
                        // Under the history menu Chat stays put; fully covered, it leaves the screen and its touches.
                        translationX = if (depth < 1f) -offset * size.width else 0f
                    } else if (depth > 0f) {
                        val scale = 1f - .06f * depth
                        scaleX = scale; scaleY = scale
                        // A fully covered page must no longer intercept touches in transparent areas.
                        translationX = if (depth < 1f) -offset * size.width * .75f else 0f
                    }
                }
                .drawWithContent {
                    drawContent()
                    val depth = depthOf(index)
                    if (depth > 0f) drawRect(Color.Black, alpha = .28f * depth)
                }) {
                // Only the page on screen may answer Back: its neighbours are composed too.
                CompositionLocalProvider(LocalPageActive provides (overlay == null && pager.settledPage == index)) {
                    if (index == 0) history() else content(PhoneSections[index - 1])
                }
            }
        }
        var shown by remember { mutableStateOf(overlay ?: PhoneOverlays.first()) }
        if (overlay != null) shown = overlay
        AnimatedVisibility(
            visible = overlay != null,
            enter = slideInHorizontally(MotionTokens.sheetPresent()) { it },
            exit = slideOutHorizontally(MotionTokens.tweenStandard()) { it },
        ) {
            // Touches must not fall through to the pages underneath.
            Box(Modifier.fillMaxSize().pointerInput(Unit) { detectTapGestures { } }) {
                CompositionLocalProvider(LocalPageActive provides (overlay != null)) { content(shown) }
            }
        }
    }
}

@Composable
internal fun MobileNavigation(
    selected: NavSection, select: (NavSection) -> Unit, search: () -> Unit,
    backdrop: VetroBackdropState, modifier: Modifier,
) {
    val s = vetroStrings()
    val en = s.langCode == "en"
    Box(modifier.fillMaxSize()) {
        VetroFloatingCapsuleDock(
            modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 16.dp),
            items = PhoneSections.map { it to it.icon },
            selected = selected,
            onSelect = select,
            backdrop = backdrop,
            description = { it.localizedTitle(s) },
            actionIcon = MindIcons.Search,
            actionDescription = if (en) "Search" else "Поиск", onActionClick = search,
        )
    }
}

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
