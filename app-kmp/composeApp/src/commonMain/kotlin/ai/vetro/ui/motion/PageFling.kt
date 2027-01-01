package ai.vetro.ui.motion

import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.TargetedFlingBehavior
import androidx.compose.foundation.pager.PagerDefaults
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable

/** How much of its width a page has to be pulled, slowly, to turn. Compose asks for half, which is a long way for a thumb. */
internal const val PAGE_TURN = .15f

/** The pages of the app turn after a short pull; a quick flick turns them at any length. */
@Composable
internal fun easyPageFling(
    pager: PagerState,
    settle: AnimationSpec<Float> = spring(stiffness = Spring.StiffnessMediumLow, visibilityThreshold = 1f),
): TargetedFlingBehavior =
    PagerDefaults.flingBehavior(pager, snapAnimationSpec = settle, snapPositionalThreshold = PAGE_TURN)
