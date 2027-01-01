package ai.vetro.ui.design

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.Shapes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.floor
import androidx.compose.foundation.layout.PaddingValues as LayoutPaddingValues
import androidx.compose.foundation.layout.padding as layoutPadding
import androidx.compose.foundation.shape.RoundedCornerShape as FoundationCornerShape

// The functions below carry the names of the originals: a screen joins the grid by importing them from here.

private const val STEP = 8f

/** The nearest multiple of 8dp. An inset under 4dp disappears, anything larger keeps at least one step. */
fun Dp.onGrid(): Dp = if (value < 4f) 0.dp else (floor(value / STEP + .5f) * STEP).dp

/** Same for a corner. It is never lost, and a radius meant as "fully round" stays one. */
fun Dp.cornerOnGrid(): Dp = when {
    value <= 0f || value >= 100f -> this
    else -> maxOf(onGrid(), STEP.dp)
}

internal val NextShapes = Shapes(
    extraSmall = FoundationCornerShape(16.dp),
    small = FoundationCornerShape(50),
    medium = FoundationCornerShape(16.dp),
    large = FoundationCornerShape(24.dp),
)

@Composable @ReadOnlyComposable
internal fun Dp.step(): Dp = if (isNext) onGrid() else this

@Composable @ReadOnlyComposable
internal fun Modifier.padding(all: Dp): Modifier = layoutPadding(all.step())

@Composable @ReadOnlyComposable
internal fun Modifier.padding(horizontal: Dp = 0.dp, vertical: Dp = 0.dp): Modifier =
    layoutPadding(horizontal = horizontal.step(), vertical = vertical.step())

@Composable @ReadOnlyComposable
internal fun Modifier.padding(start: Dp = 0.dp, top: Dp = 0.dp, end: Dp = 0.dp, bottom: Dp = 0.dp): Modifier =
    layoutPadding(start.step(), top.step(), end.step(), bottom.step())

@Composable @ReadOnlyComposable
internal fun PaddingValues(all: Dp): PaddingValues = LayoutPaddingValues(all.step())

@Composable @ReadOnlyComposable
internal fun PaddingValues(horizontal: Dp = 0.dp, vertical: Dp = 0.dp): PaddingValues =
    LayoutPaddingValues(horizontal.step(), vertical.step())

@Composable @ReadOnlyComposable
internal fun PaddingValues(start: Dp = 0.dp, top: Dp = 0.dp, end: Dp = 0.dp, bottom: Dp = 0.dp): PaddingValues =
    LayoutPaddingValues(start.step(), top.step(), end.step(), bottom.step())

/** [Arrangement.spacedBy] with the gap on the grid. */
@Composable @ReadOnlyComposable
internal fun spacedBy(space: Dp): Arrangement.HorizontalOrVertical = Arrangement.spacedBy(space.step())

@Composable @ReadOnlyComposable
internal fun spacedBy(space: Dp, alignment: Alignment.Horizontal): Arrangement.Horizontal =
    Arrangement.spacedBy(space.step(), alignment)

@Composable @ReadOnlyComposable
internal fun spacedBy(space: Dp, alignment: Alignment.Vertical): Arrangement.Vertical =
    Arrangement.spacedBy(space.step(), alignment)

@Composable @ReadOnlyComposable
internal fun RoundedCornerShape(size: Dp): FoundationCornerShape =
    FoundationCornerShape(if (isNext) size.cornerOnGrid() else size)

internal fun RoundedCornerShape(percent: Int): FoundationCornerShape = FoundationCornerShape(percent)

@Composable @ReadOnlyComposable
internal fun RoundedCornerShape(
    topStart: Dp = 0.dp, topEnd: Dp = 0.dp, bottomEnd: Dp = 0.dp, bottomStart: Dp = 0.dp,
): FoundationCornerShape = if (!isNext) FoundationCornerShape(topStart, topEnd, bottomEnd, bottomStart)
    else FoundationCornerShape(topStart.cornerOnGrid(), topEnd.cornerOnGrid(), bottomEnd.cornerOnGrid(), bottomStart.cornerOnGrid())
