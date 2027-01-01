package ai.vetro.ui.components

import ai.vetro.ui.design.NextBadge
import ai.vetro.ui.design.NextButton
import ai.vetro.ui.design.NextDock
import ai.vetro.ui.design.NextSegments
import ai.vetro.ui.design.NextSwitch
import ai.vetro.ui.design.SwappingIcon
import ai.vetro.ui.design.Weight
import ai.vetro.ui.design.controlHeight
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.pane
import ai.vetro.ui.design.pressable
import ai.vetro.ui.design.symbolSize
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.PaddingValues
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.glass.GlassSurfaceKind
import ai.vetro.ui.glass.VetroBackdropState
import ai.vetro.ui.glass.vetroFrostedGlass
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

/**
 * A list that scrolls under a fixed header leaves along the curve of its cards, not along a straight cut.
 * [radius] is the radius of those cards: a larger one would trim the first card while the list is at rest.
 */
@Composable
fun Modifier.underHeader(radius: Dp = VetroRadii.Object): Modifier =
    clip(RoundedCornerShape(topStart = radius, topEnd = radius))

/**
 * Editorial Vetro surface card (Vetro Fixik style):
 * Subtle translucent body, 1 physical-pixel hairline rim, restrained top highlight, continuous rounded corners.
 */
@Composable
fun VetroSurfaceCard(
    modifier: Modifier = Modifier,
    radius: Dp = VetroRadii.Object,
    contentPadding: PaddingValues = PaddingValues(16.dp),
    containerColor: Color? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalVetroColors.current
    val density = LocalDensity.current
    val next = isNext
    val hairline = with(density) { 1f.toDp() }
    val shape = RoundedCornerShape(if (next && radius == VetroRadii.Object) VetroRadii.CardOuter else radius)
    val fill = containerColor ?: colors.card
    val highlight = remember(colors.isDark) {
        if (colors.isDark) {
            Brush.verticalGradient(
                0f to Color.White.copy(alpha = 0.12f),
                0.35f to Color.Transparent,
                1f to Color.White.copy(alpha = 0.03f),
            )
        } else {
            Brush.verticalGradient(
                0f to Color.White.copy(alpha = 0.80f),
                0.4f to Color.Transparent,
                1f to Color.White.copy(alpha = 0.20f),
            )
        }
    }

    Column(
        modifier = (if (next) modifier.pane(shape, fill).clip(shape) else modifier
            .clip(shape)
            .background(fill, shape)
            .border(hairline, highlight, shape)
            .border(hairline, colors.rim, shape))
            .padding(contentPadding),
        content = content,
    )
}

@Composable
fun VetroPrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    height: Dp = 44.dp,
    /** New design: a screen has one filled action. Buttons that repeat in a list pass false and stay in the background. */
    lead: Boolean = true,
) {
    if (isNext) return NextButton(text, onClick, modifier, icon, enabled, height, if (lead) Weight.Action else Weight.Tonal)
    val colors = LocalVetroColors.current
    val shape = CircleShape
    val bg by animateColorAsState(
        targetValue = if (enabled) colors.accent else colors.accent.copy(alpha = 0.35f),
        animationSpec = MotionTokens.tweenFast(),
    )
    Box(
        modifier = modifier
            .height(height)
            .clip(shape)
            .background(bg, shape)
            .vetroClickable(
                shape = shape,
                hoverColor = Color.White.copy(alpha = 0.10f),
                pressColor = Color.White.copy(alpha = 0.18f),
                pressedScale = 0.965f,
                enabled = enabled,
                onClick = onClick,
            )
            .padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            horizontalArrangement = spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, null, tint = colors.textOnAccent, modifier = Modifier.size(17.dp))
            }
            Text(
                text = text,
                color = colors.textOnAccent.copy(alpha = if (enabled) 1f else 0.65f),
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun VetroSecondaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    height: Dp = 38.dp,
) {
    if (isNext) return NextButton(text, onClick, modifier, icon, enabled, height, Weight.Quiet)
    val colors = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val shape = CircleShape
    Box(
        modifier = modifier
            .height(height)
            .clip(shape)
            .background(colors.inset, shape)
            .border(hairline, colors.rim, shape)
            .vetroClickable(
                shape = shape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.97f,
                enabled = enabled,
                onClick = onClick,
            )
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            horizontalArrangement = spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, null, tint = colors.textPrimary, modifier = Modifier.size(16.dp))
            }
            Text(
                text = text,
                color = colors.textPrimary.copy(alpha = if (enabled) 1f else 0.45f),
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun VetroIconAction(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    tint: Color? = null,
    size: Dp = 36.dp,
    iconSize: Dp = 19.dp,
    shape: Shape = RoundedCornerShape(VetroRadii.Control),
    enabled: Boolean = true,
) {
    val colors = LocalVetroColors.current
    if (isNext) return Box(modifier.size(size.controlHeight()).pressable(CircleShape, enabled, onClick = onClick), Alignment.Center) {
        SwappingIcon(icon, contentDescription, (tint ?: colors.textPrimary).copy(alpha = if (enabled) 1f else .4f), iconSize.symbolSize())
    }
    Box(
        modifier = modifier
            .size(size)
            .vetroClickable(
                shape = shape,
                hoverColor = colors.fillHover,
                pressColor = colors.fillPressed,
                pressedScale = 0.90f,
                enabled = enabled,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        androidx.compose.animation.Crossfade(icon, Modifier.size(iconSize),
            animationSpec = MotionTokens.tweenFast(), label = "actionIcon") { current ->
            Icon(
                imageVector = current,
                contentDescription = contentDescription,
                tint = (tint ?: colors.textSecondary).copy(alpha = if (enabled) 1f else 0.4f),
                modifier = Modifier.size(iconSize),
            )
        }
    }
}

@Composable
fun VetroStatusPill(
    label: String,
    color: Color,
    backgroundColor: Color,
    modifier: Modifier = Modifier,
    leadingDot: Boolean = false,
) {
    if (isNext) return NextBadge(label, color, backgroundColor, modifier, leadingDot)
    val shape = RoundedCornerShape(VetroRadii.Pill)
    Row(
        modifier = modifier
            .clip(shape)
            .background(backgroundColor, shape)
            .padding(horizontal = 10.dp, vertical = 4.dp),
        horizontalArrangement = spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leadingDot) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(color))
        }
        Text(
            text = label,
            color = color,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * Calm Vetro Fixik / Vetro Collection segmented control:
 * One shared island with an animated concentric inner pill.
 */
@Composable
fun <T> VetroSegmentedControl(
    items: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (isNext) return NextSegments(items.size, items.indexOfFirst { it.first == selected }, { onSelect(items[it].first) }, modifier) { items[it].second }
    val colors = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val outerShape = RoundedCornerShape(VetroRadii.Track)
    val innerShape = RoundedCornerShape(VetroRadii.Control)

    Row(
        modifier = modifier
            .clip(outerShape)
            .background(colors.inset, outerShape)
            .border(hairline, colors.rim, outerShape)
            .padding(4.dp),
        horizontalArrangement = spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        items.forEach { (value, label) ->
            val isSelected = value == selected
            val fill by animateColorAsState(
                targetValue = if (isSelected) colors.segmentSelected else Color.Transparent,
                animationSpec = MotionTokens.tweenFast(),
            )
            val textColor by animateColorAsState(
                targetValue = if (isSelected) colors.accentText else colors.textSecondary,
                animationSpec = MotionTokens.tweenFast(),
            )
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(32.dp)
                    .clip(innerShape)
                    .background(fill, innerShape)
                    .vetroClickable(
                        shape = innerShape,
                        hoverColor = if (isSelected) Color.Transparent else colors.fillHover,
                        pressColor = colors.fillPressed,
                        pressedScale = 0.97f,
                        onClick = { onSelect(value) },
                    )
                    .padding(horizontal = 10.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = label,
                    color = textColor,
                    fontSize = 13.sp,
                    fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun VetroSectionLabel(text: String, modifier: Modifier = Modifier) {
    val colors = LocalVetroColors.current
    Text(
        text = if (isNext) text else text.uppercase(),
        color = colors.textMuted,
        fontSize = 11.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 0.6.sp,
        modifier = modifier,
    )
}

@Composable
fun VetroSwitchRow(
    title: String,
    subtitle: String? = null,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalVetroColors.current
    val next = isNext
    val source = remember { MutableInteractionSource() }
    val haptic = LocalHapticFeedback.current
    Row(
        modifier = (if (next) modifier.fillMaxWidth().heightIn(min = 56.dp)
            .toggleable(checked, source, null, role = Role.Switch) {
                haptic.performHapticFeedback(if (it) HapticFeedbackType.ToggleOn else HapticFeedbackType.ToggleOff)
                onCheckedChange(it)
            } else modifier.fillMaxWidth().clip(RoundedCornerShape(VetroRadii.Row))
            .toggleable(value = checked, role = Role.Switch, onValueChange = onCheckedChange))
            // The 24dp corner clip above would shave the first letters off the title, so keep the text inside it.
            .padding(horizontal = if (next) 0.dp else 12.dp, vertical = if (next) 0.dp else 8.dp),
        horizontalArrangement = spacedBy(if (next) 16.dp else 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f), verticalArrangement = spacedBy(2.dp)) {
            Text(title, color = colors.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            if (!subtitle.isNullOrBlank()) {
                Text(subtitle, color = colors.textSecondary, fontSize = 12.sp, lineHeight = 16.sp)
            }
        }
        if (next) NextSwitch(checked, source = source)
        else Switch(
            checked = checked,
            onCheckedChange = null,
            colors = SwitchDefaults.colors(
                checkedThumbColor = Color.White,
                checkedTrackColor = colors.switchTrackOn,
                uncheckedThumbColor = Color.White,
                uncheckedTrackColor = colors.switchTrackOff,
                uncheckedBorderColor = Color.Transparent,
            ),
        )
    }
}

/**
 * Pattern B from Vetro Modules (vetrostudio.bid/modules.html):
 * Size-morphed frosted glass popover. The glass NEVER fades via alpha;
 * its layout bounds grow from its anchor with `menuPop` (zeta=0.72 overshoot) and
 * shrink back with `sheetDismissForced` (zeta=1.0 zero-bounce).
 */
@Composable
fun VetroGlassPopover(
    expanded: Boolean,
    backdrop: VetroBackdropState,
    width: Dp,
    height: Dp,
    modifier: Modifier = Modifier,
    anchorAlignment: Alignment = Alignment.TopEnd,
    content: @Composable ColumnScope.(progress: Float) -> Unit,
) {
    val colors = LocalVetroColors.current
    val progress by animateFloatAsState(
        targetValue = if (expanded) 1f else 0f,
        animationSpec = if (expanded) MotionTokens.menuPop() else MotionTokens.sheetDismissForced(),
        label = "vetroPopover",
    )
    if (progress <= 0.001f) return

    val shape = RoundedCornerShape(VetroRadii.Menu)
    Box(
        modifier = modifier
            .layout { measurable, _ ->
                val pr = progress.coerceAtLeast(0f)
                val w = (width.toPx() * pr).roundToInt().coerceAtLeast(1)
                val h = (height.toPx() * pr).roundToInt().coerceAtLeast(1)
                val placeable = measurable.measure(Constraints.fixed(w, h))
                layout(w, h) { placeable.place(0, 0) }
            }
            .clip(shape)
            .vetroFrostedGlass(backdrop, shape, GlassSurfaceKind.Dock, colors.isDark),
        contentAlignment = anchorAlignment,
    ) {
        Column(
            modifier = Modifier.requiredSize(width, height).padding(vertical = 6.dp),
            content = { content(progress) },
        )
    }
}

/**
 * Mobile / Compact Floating Frosted Glass Capsule Dock (Vetro Collection & Vetro Modules spec):
 * - 58 dp capsule (radius 29 dp)
 * - Concentric sliding highlight pill (44 dp height, radius 22 dp = 29 - 7) driven by `springSurface()`
 * - Icon-only navigation + optional detached circular primary action button beside the capsule.
 */
@Composable
fun <T> VetroFloatingCapsuleDock(
    items: List<Pair<T, ImageVector>>,
    selected: T,
    onSelect: (T) -> Unit,
    backdrop: VetroBackdropState,
    modifier: Modifier = Modifier,
    actionIcon: ImageVector? = null,
    actionDescription: String = "",
    onActionClick: (() -> Unit)? = null,
    description: (T) -> String = { it.toString() },
    onItemBounds: ((T, androidx.compose.ui.geometry.Rect) -> Unit)? = null,
    /** Where the pages behind the dock are, as an item index; without it the pill springs to [selected]. */
    position: (() -> Float)? = null,
) {
    if (isNext) return NextDock(items, selected, onSelect, backdrop, modifier, actionIcon, actionDescription, onActionClick,
        description, onItemBounds, position)
    val colors = LocalVetroColors.current
    val capsuleShape = RoundedCornerShape(VetroRadii.DockCapsule)
    val pillShape = RoundedCornerShape(VetroRadii.DockActivePill)
    val selectedIndex = items.indexOfFirst { it.first == selected }
    val itemSlotWidth = 52.dp
    val pillOffset by animateDpAsState(
        targetValue = itemSlotWidth * selectedIndex.coerceAtLeast(0),
        animationSpec = MotionTokens.springSurface(),
        label = "dockPillOffset",
    )
    // [selected] changes only when the pages have settled, so the icon to light is read from their position.
    val nearest by remember(position) { derivedStateOf { position?.invoke()?.roundToInt() } }
    val litIndex = if (selectedIndex >= 0) nearest ?: selectedIndex else selectedIndex

    Row(
        modifier = modifier,
        horizontalArrangement = spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .height(58.dp)
                .vetroFrostedGlass(backdrop, capsuleShape, GlassSurfaceKind.Dock, colors.isDark)
                .padding(horizontal = 6.dp, vertical = 7.dp),
        ) {
            // Sliding concentric active pill
            if (selectedIndex >= 0) Box(
                modifier = Modifier
                    // Read at layout time, so the pill keeps up with a finger on the pages.
                    .offset {
                        val x = if (position != null) itemSlotWidth * position() else pillOffset
                        androidx.compose.ui.unit.IntOffset((x + 4.dp).roundToPx(), 0)
                    }
                    .size(44.dp)
                    .clip(pillShape)
                    .background(
                        if (colors.isDark) Color.White.copy(alpha = 0.14f) else Color.Black.copy(alpha = 0.08f),
                        pillShape,
                    )
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                items.forEachIndexed { i, (id, icon) ->
                    val isSelected = i == litIndex
                    val tint by animateColorAsState(
                        targetValue = if (isSelected) colors.accentText else colors.textSecondary,
                        animationSpec = MotionTokens.tweenFast(),
                    )
                    Box(
                        modifier = Modifier
                            .size(width = itemSlotWidth, height = 44.dp)
                            .onGloballyPositioned { onItemBounds?.invoke(id, it.boundsInRoot()) }
                            .vetroClickable(
                                shape = pillShape,
                                pressedScale = 0.86f,
                                onClick = { onSelect(id) },
                            ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(icon, contentDescription = description(id), tint = tint, modifier = Modifier.size(22.dp))
                    }
                }
            }
        }

        if (actionIcon != null && onActionClick != null) {
            Box(
                modifier = Modifier
                    .size(58.dp)
                    .vetroFrostedGlass(backdrop, CircleShape, GlassSurfaceKind.Dock, colors.isDark)
                    .vetroClickable(
                        shape = CircleShape,
                        hoverColor = colors.fillHover,
                        pressColor = colors.fillPressed,
                        pressedScale = 0.88f,
                        onClick = onActionClick,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = actionIcon,
                    contentDescription = actionDescription,
                    tint = colors.textSecondary,
                    modifier = Modifier.size(23.dp),
                )
            }
        }
    }
}
