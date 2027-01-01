package ai.vetro.ui.components

import ai.vetro.ui.design.ring
import ai.vetro.ui.design.NextSegments
import ai.vetro.ui.design.SwappingIcon
import ai.vetro.ui.design.controlHeight
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.pressable
import ai.vetro.ui.design.touch
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.NavSection
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroRadii
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Calm Vetro Fixik sheet/dialog background (replaces legacy orange ember wash).
 */
@Composable
internal fun Modifier.ember(): Modifier {
    val c = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    return this
        .background(c.surfaceElevated)
        .border(hairline, c.rim, RoundedCornerShape(VetroRadii.Sheet))
}

@Composable
internal fun Modifier.tap(enabled: Boolean = true, shape: Shape = CircleShape, onClick: () -> Unit): Modifier {
    val c = LocalVetroColors.current
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val hovered by interaction.collectIsHoveredAsState()
    val focused by interaction.collectIsFocusedAsState()
    if (isNext) return touch(interaction).ring(interaction, shape)
        .background(if (pressed && enabled) c.fillPressed else if (hovered && enabled) c.fillHover else Color.Transparent, shape)
        .clickable(interaction, indication = null, enabled = enabled, role = Role.Button, onClick = onClick)
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.965f else 1f,
        animationSpec = if (pressed) MotionTokens.springPressIn() else MotionTokens.springPressRelease(),
        label = "tapScale",
    )
    return graphicsLayer { scaleX = scale; scaleY = scale }
        .then(if (focused) Modifier.border(2.dp, c.accent, shape) else Modifier)
        .background(
            when {
                pressed && enabled -> c.fillPressed
                hovered && enabled -> c.fillHover
                else -> Color.Transparent
            },
            shape,
        )
        .clickable(interaction, indication = null, enabled = enabled, role = Role.Button, onClick = onClick)
}

@Composable
internal fun Orb(
    icon: ImageVector,
    label: String,
    modifier: Modifier = Modifier,
    primary: Boolean = false,
    enabled: Boolean = true,
    size: Int = 44,
    onClick: () -> Unit,
) {
    val c = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    if (isNext) return Box(modifier.size(size.dp.controlHeight())
        .pressable(CircleShape, enabled, fill = if (primary && enabled) c.accent else c.control, onClick = onClick), Alignment.Center) {
        SwappingIcon(icon, label, if (!enabled) c.textSecondary.copy(.6f) else if (primary) c.textOnAccent else c.textPrimary, 20.dp)
    }
    Box(
        modifier
            .size(size.dp)
            .clip(CircleShape)
            .background(if (primary && enabled) c.accent else c.control, CircleShape)
            .border(hairline, if (primary && enabled) Color.Transparent else c.rim, CircleShape)
            .tap(enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            icon,
            label,
            Modifier.size(20.dp),
            tint = if (!enabled) c.textSecondary.copy(0.45f)
            else if (primary) c.textOnAccent
            else c.textPrimary,
        )
    }
}

@Composable
internal fun Segments(values: List<String>, index: Int, enabled: Boolean = true, onPick: (Int) -> Unit) {
    if (isNext) return NextSegments(values.size, index, onPick, enabled = enabled) { values[it] }
    val c = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val outerShape = RoundedCornerShape(VetroRadii.Track)
    val innerShape = RoundedCornerShape(VetroRadii.Control)
    Row(
        Modifier
            .clip(outerShape)
            .background(c.inset, outerShape)
            .border(hairline, c.rim, outerShape)
            .padding(4.dp),
        horizontalArrangement = spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        values.forEachIndexed { i, title ->
            val active = index == i
            val bg by animateColorAsState(
                if (active) c.segmentSelected else Color.Transparent,
                MotionTokens.tweenFast(),
            )
            Box(
                Modifier
                    .weight(1f)
                    .heightIn(min = 34.dp)
                    .clip(innerShape)
                    .background(bg, innerShape)
                    .semantics { selected = active }
                    .tap(enabled, shape = innerShape) { onPick(i) }
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    title,
                    fontSize = 13.sp,
                    lineHeight = 17.sp,
                    fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (active) c.textPrimary else c.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
internal fun CollectionDock(current: NavSection, connected: Boolean, select: (NavSection) -> Unit) {
    val c = LocalVetroColors.current
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val sections = NavSection.entries
    val position by animateDpAsState(10.dp + 52.dp * current.ordinal, MotionTokens.springSurface())
    val shape = RoundedCornerShape(VetroRadii.DockCapsule)
    val pillShape = RoundedCornerShape(VetroRadii.DockActivePill)
    Box(
        Modifier
            .width(52.dp * sections.size + 12.dp)
            .height(58.dp)
            .shadow(16.dp, shape, ambientColor = Color.Black.copy(0.24f), spotColor = Color.Black.copy(0.20f))
            .clip(shape)
            .background(if (c.isDark) Color(0xD916181C) else Color(0xE0FAF8F5))
            .border(
                hairline,
                Brush.verticalGradient(
                    listOf(
                        Color.White.copy(if (c.isDark) 0.22f else 0.90f),
                        Color.White.copy(if (c.isDark) 0.06f else 0.35f),
                    )
                ),
                shape,
            )
    ) {
        Box(
            Modifier
                .offset(x = position, y = 7.dp)
                .size(44.dp)
                .background(if (c.isDark) Color.White.copy(0.14f) else Color.Black.copy(0.08f), pillShape)
        )
        Row(Modifier.fillMaxSize().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            sections.forEach { sec ->
                Box(
                    Modifier
                        .width(52.dp)
                        .height(48.dp)
                        .semantics { selected = current == sec }
                        .tap(shape = pillShape) { select(sec) },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        sec.icon,
                        sec.title,
                        Modifier.size(23.dp),
                        tint = if (current == sec) c.accentText else c.textSecondary,
                    )
                    if (sec == NavSection.System && !connected) {
                        Box(
                            Modifier
                                .offset(11.dp, (-10).dp)
                                .size(7.dp)
                                .background(c.danger, CircleShape)
                                .semantics { contentDescription = "Offline" }
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun ScreenTitle(title: String, subtitle: String? = null) {
    val c = LocalVetroColors.current
    Column(verticalArrangement = spacedBy(4.dp)) {
        Text(
            text = title,
            style = MaterialTheme.typography.headlineMedium,
            fontWeight = FontWeight.SemiBold,
            color = c.textPrimary,
        )
        if (!subtitle.isNullOrBlank()) {
            Text(
                text = subtitle,
                fontSize = 13.sp,
                lineHeight = 18.sp,
                color = c.textSecondary,
            )
        }
    }
}
