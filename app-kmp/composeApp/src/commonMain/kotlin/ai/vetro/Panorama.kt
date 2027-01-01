package ai.vetro

import ai.vetro.ui.design.Scenery
import ai.vetro.ui.design.Sight
import ai.vetro.ui.design.Travel
import ai.vetro.ui.design.lerp
import ai.vetro.ui.design.rememberFollower
import ai.vetro.ui.design.scrolled
import ai.vetro.ui.motion.MotionTokens
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import kotlin.math.floor

/*
 * The new design has one landscape behind all sections. Every section has its place on it, so moving between them
 * moves along one panorama. In the classic design nobody looks at these numbers.
 */

/** Where the camera stands in a section; null is the history of chats. */
internal fun place(section: NavSection?, talking: Float = 0f): Sight = when (section) {
    null -> Sight(pan = .06f, horizon = .30f, veil = .74f)
    NavSection.Chat -> Sight(.30f, .42f - .10f * talking, .90f * talking)
    NavSection.System -> Sight(.46f, .31f)
    NavSection.Settings -> Sight(.62f, .25f, .10f)
    NavSection.Models -> Sight(.78f, .20f, .30f)
    NavSection.Cloud -> Sight(.90f, .24f, .20f)
    NavSection.Pipelines -> Sight(.98f, .22f, .30f)
}

/** How far each section has been scrolled. */
@Stable
internal class Travels {
    private val all = HashMap<NavSection?, Travel>()
    fun of(section: NavSection?): Travel = all.getOrPut(section) { Travel() }
}

@Composable
private fun talkingShare(talking: Boolean) =
    animateFloatAsState(if (talking) 1f else 0f, MotionTokens.camera(), label = "talking")

/** The phone: the camera goes with the pages under the finger. */
@Composable
internal fun PhoneCamera(
    scenery: Scenery, travels: Travels, talking: Boolean, active: NavSection, pager: PagerState,
    peel: Animatable<Float, AnimationVector1D>,
    /** Where a page that lies over the sections is: 1 away, 0 in its place. */
    over: Animatable<Float, AnimationVector1D>,
) {
    val density = LocalDensity.current.density
    val said = talkingShare(talking)
    var top by remember { mutableStateOf(PhoneOverlays.first()) }
    if (active in PhoneOverlays) top = active
    fun at(section: NavSection?) = place(section, said.value).scrolled(travels.of(section).px, density)
    fun stop(index: Int) = at(if (index <= 0) null else PhoneSections[(index - 1).coerceAtMost(PhoneSections.lastIndex)])
    // A far page is reached by a jump close to it; the camera makes a quick move of that.
    val page = rememberFollower(MotionTokens.springSurface()) { pager.currentPage + pager.currentPageOffsetFraction }
    val look = remember(scenery, travels, pager, density) {
        {
            val swiped = page.value
            // Back takes the page away and shows Chat, which is page 1.
            val now = swiped + (1f - swiped) * peel.value
            val left = floor(now).toInt()
            val below = lerp(stop(left), stop(left + 1), now - left)
            val cover = 1f - over.value.coerceIn(0f, 1f)
            if (cover <= 0f) below else lerp(below, at(top), cover)
        }
    }
    SideEffect { scenery.sight = look }
}

/** The computer: a change of section sends the camera along on a heavy spring. */
@Composable
internal fun DesktopCamera(scenery: Scenery, travels: Travels, talking: Boolean, active: NavSection) {
    val density = LocalDensity.current.density
    val said = talkingShare(talking)
    val way = remember { Animatable(1f) }
    val goal by rememberUpdatedState(active)
    var from by remember { mutableStateOf(place(active, 0f)) }
    var stood by remember { mutableStateOf(active) }
    fun at(section: NavSection) = place(section, said.value).scrolled(travels.of(section).px, density)
    val look = remember(scenery, travels, density) {
        {
            // Between the change and the first step of the spring the camera has not moved yet.
            if (goal != stood) lerp(from, at(stood), way.value) else lerp(from, at(goal), way.value)
        }
    }
    LaunchedEffect(active) {
        if (active == stood) return@LaunchedEffect
        from = lerp(from, at(stood), way.value)
        way.snapTo(0f)
        stood = active
        way.animateTo(1f, MotionTokens.camera())
    }
    SideEffect { scenery.sight = look }
}

/** The light in the house on the headland tells whether the computer is there and whether it is at work. */
@Composable
internal fun HomeLight(scenery: Scenery, connected: Boolean, working: Boolean) = LaunchedEffect(scenery, connected, working) {
    scenery.lamp.animateTo(if (!connected) .12f else if (working) 1f else .62f, MotionTokens.camera())
}

/** Sections that are one long page: it runs on under the lower edge of the window, or dissolves above the dock of a phone. */
internal val NavSection.flush get() = this != NavSection.Chat && this != NavSection.Pipelines
