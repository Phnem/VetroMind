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
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties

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
@Composable
internal fun MobileNavigation(
    selected: NavSection, select: (NavSection) -> Unit, newChat: () -> Unit, search: () -> Unit,
    backdrop: VetroBackdropState, modifier: Modifier,
) {
    var more by remember { mutableStateOf(false) }
    val c = LocalVetroColors.current
    val s = vetroStrings()
    val en = s.langCode == "en"
    val primary = listOf(NavSection.Chat, NavSection.System, NavSection.Settings)
    val overflow = listOf(NavSection.Models, NavSection.Cloud, NavSection.Pipelines)
    Box(modifier) {
        VetroFloatingCapsuleDock(
            items = primary.map { DockId.Page(it) as DockId to it.icon } + (DockId.More to Icons.Rounded.MoreHoriz),
            selected = if (more || selected in overflow) DockId.More else DockId.Page(selected),
            onSelect = { id ->
                when (id) {
                    is DockId.Page -> select(id.section)
                    DockId.More -> more = true
                }
            },
            backdrop = backdrop,
            description = { id -> when (id) {
                is DockId.Page -> id.section.localizedTitle(s)
                DockId.More -> if (en) "More" else "Ещё"
            } },
            actionIcon = MindIcons.Search,
            actionDescription = if (en) "Search" else "Поиск", onActionClick = search,
        )
        if (more) Popup(
            alignment = Alignment.BottomStart,
            offset = IntOffset(with(androidx.compose.ui.platform.LocalDensity.current) { 16.dp.roundToPx() },
                with(androidx.compose.ui.platform.LocalDensity.current) { -68.dp.roundToPx() }),
            properties = PopupProperties(focusable = true), onDismissRequest = { more = false },
        ) {
            val state = remember { androidx.compose.animation.core.MutableTransitionState(false).apply { targetState = true } }
            AnimatedVisibility(visibleState = state, enter = scaleIn(MotionTokens.menuPop(), .8f,
                androidx.compose.ui.graphics.TransformOrigin(.58f, 1f)) + fadeIn(MotionTokens.easeEnter())) {
                Column(Modifier.widthIn(max = 268.dp).background(c.surfaceRaised, RoundedCornerShape(30.dp))
                    .border(1.dp, c.rim, RoundedCornerShape(30.dp)).padding(10.dp)) {
                    MenuAction(MindIcons.Edit, s.newChat) { more = false; newChat() }
                    androidx.compose.material3.HorizontalDivider(Modifier.padding(horizontal = 12.dp), color = c.separator)
                    overflow.forEach { item ->
                        MenuAction(item.icon, if (item == NavSection.Models && !en) "Магазин моделей" else item.localizedTitle(s),
                            selected == item) { more = false; select(item) }
                    }
                }
            }
        }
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
    val width by animateDpAsState(if (open) 212.dp else 48.dp, MotionTokens.sheetPresent(), label = "rail")
    val s = vetroStrings()
    Column(modifier.width(width).hoverable(hover).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(9.dp)) {
        @Composable fun bubble(icon: ImageVector, label: String, selected: Boolean = false, click: () -> Unit) {
            Row(Modifier.height(48.dp).fillMaxWidth().background(Color.White, CircleShape)
                .vetroClickable(shape = CircleShape, hoverColor = Color.Black.copy(.09f), onClick = click),
                verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
                    Icon(icon, label, tint = Color.Black, modifier = Modifier.size(22.dp))
                    if (selected) Spacer(Modifier.align(Alignment.BottomCenter).padding(bottom = 5.dp)
                        .width(12.dp).height(2.dp).background(Color.Black, CircleShape))
                }
                if (width > 52.dp) Text(label, maxLines = 1, softWrap = false, fontSize = 14.sp, color = Color.Black)
            }
        }
        bubble(MindIcons.Edit, s.newChat, click = newChat)
        bubble(MindIcons.Search, if (s.langCode == "en") "Search" else "Поиск", click = search)
        NavSection.entries.forEach { item -> bubble(item.icon, item.localizedTitle(s), item == active) { select(item) } }
        if (pair != null) bubble(MindIcons.Scan, s.pairDevice, click = pair)
    }
}
