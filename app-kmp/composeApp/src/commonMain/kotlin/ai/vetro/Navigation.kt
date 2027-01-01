package ai.vetro

import ai.vetro.ui.design.NextMenuItem
import ai.vetro.ui.design.NextMenuPart
import ai.vetro.ui.design.NextRail
import ai.vetro.ui.design.RailItem
import ai.vetro.ui.design.isNext
import androidx.compose.foundation.pager.PagerDefaults
import kotlin.math.roundToInt
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.components.*
import ai.vetro.ui.glass.*
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.*
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.*
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.*
import androidx.compose.foundation.interaction.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.*
import kotlinx.coroutines.launch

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

/** The same change in the new design: the sections are places on one panorama, so the page goes along with the camera. */
internal fun panoramaTransition(forward: Boolean): ContentTransform {
    val side = if (forward) 1 else -1
    return (slideInHorizontally(MotionTokens.push()) { side * it / 10 } + fadeIn(MotionTokens.easeEnter(220, 60))) togetherWith
        (slideOutHorizontally(MotionTokens.push()) { -side * it / 10 } + fadeOut(MotionTokens.easeExit(120)))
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

/** In the new design the dock dives below the edge while history comes in, and back up with a finger. */
internal fun Modifier.divesUnderHistory(cover: () -> Float): Modifier =
    offset { IntOffset(0, (cover() * 160.dp.toPx()).roundToInt()) }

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
    /** How far the page on screen has been taken away by Back, 0..1; the dock follows it. */
    peel: Animatable<Float, AnimationVector1D> = remember { Animatable(0f) },
    /** Where a page over the sections is, see [PageSlide]. */
    over: Animatable<Float, AnimationVector1D> = remember { Animatable(if (active in PhoneOverlays) 0f else 1f) },
    content: @Composable (NavSection) -> Unit,
) {
    val next = isNext
    val overlay = active.takeIf { it in PhoneOverlays }
    val target = when {
        overlay != null -> pager.currentPage
        active == NavSection.Chat -> if (historyVisible) 0 else 1
        else -> PhoneSections.indexOf(active) + 1
    }
    val focus = LocalFocusManager.current
    val covered by rememberUpdatedState(overlay != null)
    fun under() = PhoneSections[(pager.currentPage - 1).coerceAtLeast(0)]
    val scope = rememberCoroutineScope()
    val peeling by remember { derivedStateOf { peel.value > 0f } }
    // Back from a section or from the history menu: that page leaves under the finger and shows Chat beneath.
    // Screens register their own Back handlers later and so take it first.
    PageBackGesture(overlay == null && (active != NavSection.Chat || historyVisible),
        drag = { peel.snapTo(it * BACK_FOLLOW) },
        cancel = { scope.launch { peel.animateTo(0f, if (next) MotionTokens.push() else MotionTokens.springSurface()) } },
        back = {
            scope.launch {
                try {
                    peel.animateTo(1f, if (next) MotionTokens.retire() else MotionTokens.tweenStandard())
                    pager.scrollToPage(1)
                    if (active == NavSection.Chat) onHistory(false) else onActive(NavSection.Chat)
                } finally {
                    peel.snapTo(0f)
                }
            }
        })
    LaunchedEffect(target, overlay) {
        if (overlay == null && pager.targetPage != target) {
            pager.animateScrollToPage(target, animationSpec = if (next) MotionTokens.push() else MotionTokens.sheetPresent())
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
    var shown by remember { mutableStateOf(overlay ?: PhoneOverlays.first()) }
    if (overlay != null) shown = overlay
    PageSlide(open = overlay != null, close = { onActive(under()) }, shift = over, page = { content(shown) }, base = {
        HorizontalPager(
            state = pager, modifier = Modifier.fillMaxSize(),
            // While Back takes a page away, Chat has to be there under it, however far it is.
            beyondViewportPageCount = if (peeling) PhoneSections.size else 1,
            overscrollEffect = if (next) rememberOverscrollEffect() else null,
            flingBehavior = if (next) PagerDefaults.flingBehavior(pager, snapAnimationSpec = MotionTokens.push())
                else PagerDefaults.flingBehavior(pager),
        ) { index ->
            Box(Modifier.fillMaxSize()
                // History lies on top of Chat although its index is lower.
                .zIndex(when {
                    next -> 0f
                    !peeling -> if (index == 0) 1f else 0f
                    index == pager.currentPage -> 2f
                    else -> if (index == 1) 0f else -1f
                })
                .graphicsLayer {
                    val depth = depthOf(index)
                    val offset = offsetOf(index)
                    val away = peel.value
                    if (next) {
                        // Pages stand side by side on the panorama. Back brings Chat in from its own side.
                        if (away > 0f) when (index) {
                            pager.currentPage -> translationX = (if (index == 0) -away else away) * size.width
                            1 -> translationX = (if (pager.currentPage == 0) 1f - away else away - 1f) * size.width - offset * size.width
                            else -> alpha = 0f
                        }
                        return@graphicsLayer
                    }
                    if (away > 0f) {
                        when (index) {
                            // The page on screen leaves the way it came: history to the left, the rest to the right.
                            pager.currentPage -> translationX = (if (index == 0) -away else away) * size.width
                            1 -> {
                                translationX = -offset * size.width
                                scaleX = .94f + .06f * away; scaleY = scaleX
                            }
                            else -> alpha = 0f
                        }
                        movingCorners(index == pager.currentPage)
                        return@graphicsLayer
                    }
                    if (index == 1 && offset > 0f) {
                        // Under the history menu Chat stays put; fully covered, it leaves the screen and its touches.
                        translationX = if (depth < 1f) -offset * size.width else 0f
                    } else if (depth > 0f) {
                        val scale = 1f - .06f * depth
                        scaleX = scale; scaleY = scale
                        // A fully covered page must no longer intercept touches in transparent areas.
                        translationX = if (depth < 1f) -offset * size.width * .75f else 0f
                    }
                    movingCorners(kotlin.math.abs(offset) > .001f && !(index == 1 && offset > 0f))
                }
                .drawWithContent {
                    drawContent()
                    if (next) return@drawWithContent
                    val away = peel.value
                    val depth = if (away <= 0f) depthOf(index)
                        else if (index == 1 && pager.currentPage != 1) 1f - away else 0f
                    if (depth > 0f) drawRect(Color.Black, alpha = .28f * depth)
                }) {
                // Only the page on screen may answer Back: its neighbours are composed too.
                CompositionLocalProvider(LocalPageActive provides (overlay == null && pager.settledPage == index)) {
                    if (index == 0) history() else content(PhoneSections[index - 1])
                }
            }
        }
    })
}

@Composable
internal fun MobileNavigation(
    selected: NavSection, select: (NavSection) -> Unit, search: () -> Unit,
    backdrop: VetroBackdropState, modifier: Modifier,
    /** Where the pages are, as an index into [PhoneSections]; the dock's pill moves with them. */
    position: (() -> Float)? = null,
) {
    val s = vetroStrings()
    val en = s.langCode == "en"
    Box(modifier.fillMaxSize().safeDrawingPadding()) {
        VetroFloatingCapsuleDock(
            position = position,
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
    if (isNext) return NextMenuItem(text, icon, click, lit = active)
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().heightIn(min = 50.dp)
        .background(if (active) c.fillSelected else Color.Transparent, CircleShape)
        .vetroClickable(shape = CircleShape, onClick = click).padding(horizontal = 16.dp, vertical = 9.dp),
        horizontalArrangement = spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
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
        if (isNext) NextMenuItem(text, icon, { open = !open }) {
            Icon(MindIcons.Down, null, Modifier.size(16.dp).graphicsLayer { rotationZ = turn }, c.textSecondary)
        } else Row(Modifier.fillMaxWidth().heightIn(min = 50.dp).vetroClickable(shape = CircleShape, onClick = { open = !open })
            .padding(horizontal = 16.dp, vertical = 9.dp),
            horizontalArrangement = spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, null, tint = c.textPrimary, modifier = Modifier.size(21.dp))
            Text(text, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
            Icon(MindIcons.Down, if (open) "−" else "+", tint = c.textMuted,
                modifier = Modifier.size(17.dp).graphicsLayer { rotationZ = turn })
        }
        AnimatedVisibility(open, enter = expandVertically(MotionTokens.springSurface()) + fadeIn(MotionTokens.easeEnter()),
            exit = shrinkVertically(MotionTokens.springExit()) + fadeOut(MotionTokens.easeExit())) {
            if (isNext) NextMenuPart { Column(Modifier.padding(start = 40.dp), content = content) }
            else Column(Modifier.padding(start = 24.dp), content = content)
        }
    }
}

@Composable
internal fun SubMenuAction(text: String, click: () -> Unit) {
    if (isNext) return NextMenuItem(text, null, click)
    val c = LocalVetroColors.current
    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).vetroClickable(shape = CircleShape, onClick = click)
        .padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = spacedBy(10.dp)) {
        Spacer(Modifier.size(5.dp).background(c.textMuted, CircleShape))
        Text(text, color = c.textPrimary, fontSize = 14.sp, maxLines = 1)
    }
}

@Composable
internal fun DesktopBubbles(
    modifier: Modifier, active: NavSection, select: (NavSection) -> Unit,
    newChat: () -> Unit, search: () -> Unit, pair: (() -> Unit)?, narration: (() -> Unit)? = null,
    backdrop: VetroBackdropState? = null,
) {
    if (isNext && backdrop != null) {
        val words = vetroStrings()
        val en = words.langCode == "en"
        return NextRail(listOf(
            listOf(RailItem(MindIcons.Edit, words.newChat, click = newChat), RailItem(MindIcons.Search, if (en) "Search" else "Поиск", click = search)),
            NavSection.entries.map { RailItem(it.icon, it.localizedTitle(words), it == active) { select(it) } },
            listOfNotNull(pair?.let { RailItem(MindIcons.Scan, words.pairDevice, click = it) },
                narration?.let { RailItem(MindIcons.Spark, if (en) "Book narration" else "Озвучка книг", click = it) }),
        ), backdrop, modifier)
    }
    val hover = remember { MutableInteractionSource() }
    val open by hover.collectIsHoveredAsState()
    val dark = LocalVetroColors.current.isDark
    val width by animateDpAsState(if (open) 212.dp else 48.dp, MotionTokens.sheetPresent(), label = "rail")
    val s = vetroStrings()
    Column(modifier.width(width).hoverable(hover).verticalScroll(rememberScrollState()),
        verticalArrangement = spacedBy(9.dp)) {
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
        if (narration != null) {
            bubble(MindIcons.Spark, if (s.langCode == "en") "Book narration" else "Озвучка книг", click = narration)
        }
    }
}
