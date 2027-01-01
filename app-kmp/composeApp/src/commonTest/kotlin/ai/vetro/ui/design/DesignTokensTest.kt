package ai.vetro.ui.design

import ai.vetro.DeviceConnection
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.max
import kotlin.math.min
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertTrue
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

internal fun contrast(a: Color, b: Color): Float {
    val one = a.luminance() + .05f
    val two = b.luminance() + .05f
    return max(one, two) / min(one, two)
}

/** The rules the new design is built on: a later colour, size or gap has to keep them. */
class DesignTokensTest {
    private val both = listOf(DayTones, NightTones)

    @Test
    fun theSwitchIsOffUntilSomebodyTurnsItOn() {
        // A profile saved by a version without the switch.
        val old = Json.decodeFromString<DeviceConnection>("""{"role":"unset","language":"ru","darkTheme":false}""")
        assertEquals(VetroDesign.Classic, old.design)
        assertEquals(VetroDesign.Classic, DeviceConnection().design)
        val on = Json.decodeFromString<DeviceConnection>(Json.encodeToString(old.copy(newDesign = true)))
        assertEquals(VetroDesign.Next, on.design)
    }

    @Test
    fun textIsReadableInEveryRole() {
        for (tones in both) {
            for (ground in listOf(tones.page, tones.panel, tones.active))
                for (text in listOf(tones.ink, tones.inkSoft)) assertTrue(contrast(text, ground) >= 4.5f, "${tones.isDark} $text on $ground")
            assertTrue(contrast(tones.onAction, tones.action) >= 4.5f)
            for (ground in listOf(tones.page, tones.panel)) assertTrue(contrast(tones.signal, ground) >= 4.5f, "signal on $ground")
        }
    }

    @Test
    fun everyScaleGoesEvenlyAwayFromThePaper() {
        for (tones in both) {
            for (scale in listOf(tones.main, tones.accent, tones.text)) {
                val steps = (10..100 step 10).map { contrast(scale[it], tones.ground) }
                assertEquals(steps.sorted(), steps)
                assertEquals(10, steps.toSet().size)
            }
            assertNotEquals(Color.Black, tones.ink)
            assertNotEquals(Color.Black, tones.ground)
        }
    }

    @Test
    fun thereAreFourTextSizes() {
        val roles = TextRole.entries.map { it.size }.toSet()
        assertEquals(4, roles.size)
        assertEquals(roles, (8..60).map { textRole(it.sp).size }.toSet())
        val styles = with(NextTypography) {
            listOf(displayLarge, displayMedium, displaySmall, headlineLarge, headlineMedium, headlineSmall, titleLarge, titleMedium,
                titleSmall, bodyLarge, bodyMedium, bodySmall, labelLarge, labelMedium, labelSmall)
        }
        assertEquals(roles, styles.map { it.fontSize }.toSet())
    }

    @Test
    fun gapsAndCornersStandOnTheGrid() {
        for (half in 0..160) {
            val size = (half / 2f).dp
            assertEquals(0f, size.onGrid().value % 8f, "$size")
            if (half > 0) assertTrue(size.cornerOnGrid().value >= 8f && size.cornerOnGrid().value % 8f == 0f, "$size")
        }
    }
}
