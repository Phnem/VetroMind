package ai.vetro.ui.components

import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.blooming
import ai.vetro.ui.design.frost
import ai.vetro.ui.design.frostShadow
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.orNext
import ai.vetro.ui.design.outline
import ai.vetro.ui.design.pane
import ai.vetro.ui.glass.GlassSurfaceKind
import androidx.compose.ui.graphics.TransformOrigin
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.PendingQuote
import ai.vetro.buildPendingQuote
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuData
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuKeys
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuSession
import androidx.compose.foundation.text.contextmenu.provider.LocalTextContextMenuDropdownProvider
import androidx.compose.foundation.text.contextmenu.provider.LocalTextContextMenuToolbarProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuDataProvider
import androidx.compose.foundation.text.contextmenu.provider.TextContextMenuProvider
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.FormatQuote
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalTextToolbar
import androidx.compose.ui.platform.TextToolbar
import androidx.compose.ui.platform.TextToolbarStatus
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.roundToInt

/** Extracts plain text from a platform [ClipEntry] without touching the OS clipboard. */
internal expect fun extractClipText(entry: ClipEntry): String?

/** Triggers the built-in Copy action from Compose 1.10 [TextContextMenuData] on each platform. */
internal expect fun triggerCopyMenuItem(data: TextContextMenuData, session: TextContextMenuSession): Boolean

/**
 * Intercepts [Clipboard.setClipEntry] only when a "Quote" action is explicitly requested,
 * capturing the exact selected text without overwriting the user's real OS clipboard.
 */
private class QuoteInterceptClipboard(private val delegate: Clipboard) : Clipboard {
    @Volatile
    var pendingCapture: ((String) -> Unit)? = null

    override suspend fun getClipEntry(): ClipEntry? = delegate.getClipEntry()

    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
        val capture = pendingCapture
        if (capture != null) {
            pendingCapture = null
            val text = clipEntry?.let(::extractClipText)?.trim()
            if (!text.isNullOrEmpty()) {
                capture(text)
                return
            }
        }
        delegate.setClipEntry(clipEntry)
    }

    override val nativeClipboard get() = delegate.nativeClipboard
}

private class ActiveContextMenu(
    val session: TextContextMenuSession,
    val dataProvider: TextContextMenuDataProvider,
)

/** Public cross-platform implementation of [TextContextMenuProvider] that drives our Vetro mini pill. */
private class VetroTextContextMenuProvider : TextContextMenuProvider {
    var active by mutableStateOf<ActiveContextMenu?>(null)

    override suspend fun showTextContextMenu(dataProvider: TextContextMenuDataProvider) {
        val done = kotlinx.coroutines.CompletableDeferred<Unit>()
        val session = object : TextContextMenuSession {
            override fun close() {
                active = null
                done.complete(Unit)
            }
        }
        val entry = ActiveContextMenu(session, dataProvider)
        active = entry
        try {
            done.await()
        } finally {
            if (active === entry) active = null
        }
    }
}

private class LegacyMenuState(
    val rect: Rect,
    val onCopy: () -> Unit,
)

/**
 * Wraps assistant reports and replies with native word/sentence selection (`SelectionContainer`)
 * and replaces system toolbars / context menus with a minimal Vetro floating pill:
 * **Copy** and **Quote**.
 */
@Composable
internal fun ReportSelectionContainer(
    messageId: String,
    fullMarkdown: String,
    en: Boolean,
    onCopied: () -> Unit,
    onQuote: (PendingQuote) -> Unit,
    content: @Composable () -> Unit,
) {
    val anchors = remember(messageId) { QuoteAnchors() }
    val realClipboard = LocalClipboard.current
    val interceptClipboard = remember(realClipboard) { QuoteInterceptClipboard(realClipboard) }
    val contextMenuProvider = remember { VetroTextContextMenuProvider() }
    val latestMsgId by rememberUpdatedState(messageId)
    val latestMarkdown by rememberUpdatedState(fullMarkdown)
    val latestOnCopied by rememberUpdatedState(onCopied)
    val latestOnQuote by rememberUpdatedState(onQuote)
    val latestEn by rememberUpdatedState(en)

    var legacyMenu by remember { mutableStateOf<LegacyMenuState?>(null) }
    var hostCoords by remember { mutableStateOf<LayoutCoordinates?>(null) }

    val legacyToolbar = remember {
        object : TextToolbar {
            override val status: TextToolbarStatus
                get() = if (legacyMenu != null) TextToolbarStatus.Shown else TextToolbarStatus.Hidden

            override fun showMenu(
                rect: Rect,
                onCopyRequested: (() -> Unit)?,
                onPasteRequested: (() -> Unit)?,
                onCutRequested: (() -> Unit)?,
                onSelectAllRequested: (() -> Unit)?,
            ) {
                legacyMenu = onCopyRequested?.let { LegacyMenuState(rect, it) }
            }

            override fun hide() {
                legacyMenu = null
            }
        }
    }

    fun dispatchQuote(selected: String) {
        val quote = buildPendingQuote(latestMsgId, latestMarkdown, selected, anchors.heading)
        latestOnQuote(quote)
    }

    Box(Modifier.onGloballyPositioned { hostCoords = it }.pointerInput(anchors) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            val y = hostCoords?.takeIf { it.isAttached }?.localToWindow(down.position)?.y
            anchors.heading = anchors.items.values.filter { (coords, _) ->
                y != null && coords.isAttached && coords.localToWindow(androidx.compose.ui.geometry.Offset.Zero).y <= y
            }.maxByOrNull { it.first.localToWindow(androidx.compose.ui.geometry.Offset.Zero).y }?.second
        }
    }) {
        CompositionLocalProvider(
            LocalQuoteAnchors provides anchors,
            LocalClipboard provides interceptClipboard,
            LocalTextToolbar provides legacyToolbar,
            LocalTextContextMenuToolbarProvider provides contextMenuProvider,
            LocalTextContextMenuDropdownProvider provides contextMenuProvider,
        ) {
            SelectionContainer {
                content()
            }
        }

        // Compose 1.10 TextContextMenuProvider popup (Android long-press toolbar + Desktop right-click menu).
        contextMenuProvider.active?.let { active ->
            val data = active.dataProvider.data()
            val hasCopy = data.components.any { it.key == TextContextMenuKeys.CopyKey }
            if (!hasCopy) {
                LaunchedEffect(active) { active.session.close() }
            } else {
                val anchor = hostCoords?.takeIf { it.isAttached }
                val windowRect = if (anchor != null) {
                    val localBounds = runCatching { active.dataProvider.contentBounds(anchor) }.getOrNull()
                    val origin = runCatching { anchor.boundsInWindow().topLeft }.getOrNull()
                    if (localBounds != null && origin != null) localBounds.translate(origin) else Rect.Zero
                } else {
                    Rect.Zero
                }
                SelectionMenuPopup(
                    anchorRectInWindow = windowRect,
                    en = latestEn,
                    onDismiss = { active.session.close() },
                    onCopy = {
                        interceptClipboard.pendingCapture = null
                        if (triggerCopyMenuItem(data, active.session)) {
                            latestOnCopied()
                        }
                        active.session.close()
                    },
                    onQuote = {
                        interceptClipboard.pendingCapture = { selected -> dispatchQuote(selected) }
                        val triggered = triggerCopyMenuItem(data, active.session)
                        if (!triggered) interceptClipboard.pendingCapture = null
                        active.session.close()
                    },
                )
            }
        }

        // Legacy LocalTextToolbar fallback (e.g. if ComposeFoundationFlags.isNewContextMenuEnabled is false).
        legacyMenu?.let { menu ->
            val windowRect = hostCoords?.takeIf { it.isAttached }?.let { coords ->
                menu.rect.translate(coords.boundsInWindow().topLeft)
            } ?: menu.rect
            SelectionMenuPopup(
                anchorRectInWindow = windowRect,
                en = latestEn,
                onDismiss = { legacyMenu = null },
                onCopy = {
                    interceptClipboard.pendingCapture = null
                    menu.onCopy()
                    latestOnCopied()
                    legacyMenu = null
                },
                onQuote = {
                    interceptClipboard.pendingCapture = { selected -> dispatchQuote(selected) }
                    menu.onCopy()
                    legacyMenu = null
                },
            )
        }
    }
}

@Composable
private fun SelectionMenuPopup(
    anchorRectInWindow: Rect,
    en: Boolean,
    onDismiss: () -> Unit,
    onCopy: () -> Unit,
    onQuote: () -> Unit,
) {
    val density = LocalDensity.current
    // In the new design the plate brings its own room for the shadow, 16 dp on every side.
    val next = isNext
    val gapPx = with(density) { (if (next) -8 else 10).dp.roundToPx() }
    val marginPx = with(density) { (if (next) 0 else 12).dp.roundToPx() }

    val positionProvider = remember(anchorRectInWindow, gapPx, marginPx) {
        object : PopupPositionProvider {
            override fun calculatePosition(
                anchorBounds: IntRect,
                windowSize: IntSize,
                layoutDirection: LayoutDirection,
                popupContentSize: IntSize,
            ): IntOffset {
                val targetCenterX = if (anchorRectInWindow != Rect.Zero) {
                    anchorRectInWindow.center.x.roundToInt()
                } else {
                    anchorBounds.center.x
                }
                val targetTop = if (anchorRectInWindow != Rect.Zero) {
                    anchorRectInWindow.top.roundToInt()
                } else {
                    anchorBounds.top
                }
                val targetBottom = if (anchorRectInWindow != Rect.Zero) {
                    anchorRectInWindow.bottom.roundToInt()
                } else {
                    anchorBounds.bottom
                }
                val maxX = (windowSize.width - popupContentSize.width - marginPx).coerceAtLeast(marginPx)
                val x = (targetCenterX - popupContentSize.width / 2).coerceIn(marginPx, maxX)
                val aboveY = targetTop - popupContentSize.height - gapPx
                val belowY = targetBottom + gapPx
                val maxY = (windowSize.height - popupContentSize.height - marginPx).coerceAtLeast(marginPx)
                val y = if (aboveY >= marginPx) aboveY else belowY.coerceIn(marginPx, maxY)
                return IntOffset(x, y)
            }
        }
    }

    Popup(
        popupPositionProvider = positionProvider,
        onDismissRequest = onDismiss,
        properties = PopupProperties(focusable = false),
    ) {
        SelectionActionPill(en = en, onCopy = onCopy, onQuote = onQuote, if (next) Modifier.padding(16.dp).blooming(TransformOrigin(.5f, 1f)) else Modifier)
    }
}

/**
 * Custom minimal Vetro context menu pill shown above selected text in assistant reports.
 */
@Composable
internal fun SelectionActionPill(
    en: Boolean,
    onCopy: () -> Unit,
    onQuote: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalVetroColors.current
    val next = isNext
    val pillShape = RoundedCornerShape(16.dp)
    Row(
        modifier = (if (next) modifier.frostShadow(pillShape, LocalDesignTones.current.frost(GlassSurfaceKind.Sidebar).shadows).pane(pillShape, colors.menu).clip(pillShape)
            else modifier
            .shadow(12.dp, pillShape, ambientColor = androidx.compose.ui.graphics.Color.Black.copy(alpha = 0.28f))
            .clip(pillShape)
            .background(colors.menu, pillShape)
            .border(1.dp, colors.rim, pillShape))
            .padding(horizontal = 4.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = spacedBy(2.dp),
    ) {
        SelectionPillButton(
            icon = MindIcons.Copy,
            label = if (en) "Copy" else "Копировать",
            tint = colors.textPrimary,
            onClick = onCopy,
        )
        Box(
            Modifier
                .width(1.dp)
                .height(18.dp)
                .background(colors.separator),
        )
        SelectionPillButton(
            icon = Icons.Outlined.FormatQuote,
            label = if (en) "Quote" else "Цитировать",
            tint = colors.accentText,
            onClick = onQuote,
        )
    }
}

@Composable
private fun SelectionPillButton(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    tint: androidx.compose.ui.graphics.Color,
    onClick: () -> Unit,
) {
    val colors = LocalVetroColors.current
    val btnShape = RoundedCornerShape(12.dp)
    Row(
        modifier = Modifier
            .clip(btnShape)
            .semantics {
                contentDescription = label
                role = Role.Button
            }
            .vetroClickable(shape = btnShape, hoverColor = colors.fillHover, pressColor = colors.fillPressed, onClick = onClick)
            .padding(horizontal = 11.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = spacedBy(6.dp),
    ) {
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(15.dp))
        Text(
            text = label,
            color = tint,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
        )
    }
}

/**
 * Quote preview banner displayed right above the chat composer input field when replying to a quoted passage.
 */
@Composable
internal fun QuoteComposerBanner(
    quote: PendingQuote,
    en: Boolean,
    onClear: () -> Unit,
    modifier: Modifier = Modifier,
) {
    QuoteSurface(quote, en, modifier, onClear)
}

@Composable
internal fun UserQuoteCard(quote: PendingQuote, en: Boolean, modifier: Modifier = Modifier) {
    QuoteSurface(quote, en, modifier, null)
}

@Composable
private fun QuoteSurface(quote: PendingQuote, en: Boolean, modifier: Modifier, clear: (() -> Unit)?) {
    val colors = LocalVetroColors.current
    val shape = RoundedCornerShape(17.dp)
    val surface = (if (colors.isDark) androidx.compose.ui.graphics.Color(0xFF292929) else androidx.compose.ui.graphics.Color(0xFFF5F5F5)).orNext { main[30] }
    val label = (if (en) "Quote" else "Цитата") + quote.section?.let { " · $it" }.orEmpty()
    Row(modifier.fillMaxWidth().clip(shape).background(surface).outline(1.dp, colors.textPrimary.copy(.18f), shape)
        .height(IntrinsicSize.Min).padding(start = 12.dp, end = if (clear == null) 12.dp else 0.dp)) {
        Box(Modifier.padding(vertical = 12.dp).fillMaxHeight().width(3.dp).background(colors.accentText, CircleShape))
        Column(Modifier.weight(1f).padding(start = 10.dp, top = 10.dp, bottom = 11.dp),
            verticalArrangement = spacedBy(3.dp)) {
            Text(label, color = colors.textSecondary, fontWeight = FontWeight.SemiBold, fontSize = 12.sp,
                lineHeight = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(quote.excerpt, color = colors.textPrimary, fontSize = 14.sp, lineHeight = 19.sp,
                maxLines = if (clear == null) 3 else 2, overflow = TextOverflow.Ellipsis)
        }
        if (clear != null) ComposerRemove(if (en) "Remove quote" else "Убрать цитату", clear)
    }
}

private class QuoteAnchors {
    val items = mutableMapOf<Any, Pair<LayoutCoordinates, String>>()
    var heading: String? = null
}
private val LocalQuoteAnchors = staticCompositionLocalOf<QuoteAnchors?> { null }

@Composable
internal fun Modifier.quoteHeading(title: String): Modifier {
    val anchors = LocalQuoteAnchors.current ?: return this
    val key = remember { Any() }
    DisposableEffect(anchors, key) { onDispose { anchors.items.remove(key) } }
    return onGloballyPositioned { anchors.items[key] = it to title }
}
