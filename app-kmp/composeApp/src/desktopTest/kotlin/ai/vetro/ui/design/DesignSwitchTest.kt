package ai.vetro.ui.design

import ai.vetro.NavSection
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.HOLD_TO_ENTER_MS
import ai.vetro.ui.screens.NextConnectStep
import ai.vetro.ui.screens.NextStarters
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.text.AnnotatedString
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

/** The new design comes and goes while the app is in use: nothing is lost, and the classic look returns to the last pixel. */
class DesignSwitchTest {
    private var design by mutableStateOf(VetroDesign.Classic)

    private fun film(height: Int, content: @Composable () -> Unit) = Film(390, height) {
        CompositionLocalProvider(LocalStrings provides RuStrings, LocalSceneryControl provides remember { Scenery() }) {
            VetroTheme(darkTheme = true, design = design, content = content)
        }
    }

    @Test
    fun theSwitchInSettingsTurnsItOnAndOff() = film(1400) {
        DesignGallery.Shell(true, NavSection.Settings) { DesignGallery.Settings(1) { design = if (it) VetroDesign.Next else VetroDesign.Classic } }
    }.use { film ->
        film.roll(60)
        val classic = film.picture()
        film.tap(RuStrings.newDesignLabel)
        film.roll(90)
        assertEquals(VetroDesign.Next, design)
        assertFalse(classic.contentEquals(film.picture()))
        film.tap(RuStrings.newDesignLabel)
        film.roll(90)
        assertEquals(VetroDesign.Classic, design)
        assertContentEquals(classic, film.picture(), "The classic page is not what it was before")
    }

    @Test
    fun aDraftAndThePlaceInTheChatStay() = film(844) {
        DesignGallery.Shell(true, NavSection.Chat, talking = true) { DesignGallery.Chat(true) }
    }.use { film ->
        val draft = "Напомни завтра про отчёт"
        fun typed() = film.node { SemanticsActions.SetText in it }?.config?.getOrNull(SemanticsProperties.EditableText)?.text
        fun place() = assertNotNull(film.node { SemanticsActions.ScrollBy in it && SemanticsProperties.VerticalScrollAxisRange in it })
            .config[SemanticsProperties.VerticalScrollAxisRange].value()
        film.roll(60)
        assertNotNull(film.node { SemanticsActions.SetText in it }).config[SemanticsActions.SetText].action!!(AnnotatedString(draft))
        assertNotNull(film.node { SemanticsActions.ScrollBy in it && SemanticsProperties.VerticalScrollAxisRange in it })
            .config[SemanticsActions.ScrollBy].action!!(0f, -120f)
        film.roll(60)
        val classic = film.picture()
        val before = place()
        repeat(2) {
            design = VetroDesign.Next
            film.roll(90)
            assertEquals(draft, typed())
            assertTrue(place() > 0f)
            design = VetroDesign.Classic
            film.roll(90)
        }
        assertEquals(draft, typed())
        assertEquals(before, place())
        assertContentEquals(classic, film.picture(), "The classic chat is not what it was before")
    }

    @Test
    fun onlyAVeryLongPressOfScanGoesInAlone() {
        val done = mutableListOf<String>()
        design = VetroDesign.Next
        film(844) {
            NextConnectStep(false, false, false, {}, null, true, {}, {}, "", {}, false, null, {}, null, { done += "scan" }, null, { done += "alone" })
        }.use { film ->
            film.roll(60)
            film.tap(RuStrings.scanQrAction, held = 1_500)
            film.roll(5)
            assertEquals(listOf("scan"), done, "A shorter press is still a click")
            film.tap(RuStrings.scanQrAction, held = HOLD_TO_ENTER_MS + 400)
            film.roll(5)
            assertEquals(listOf("scan", "alone"), done, "The scanner must not open after the long press")
        }
    }

    @Test
    fun aStarterIsPickedOnlyByATap() {
        val picked = mutableListOf<String>()
        design = VetroDesign.Next
        film(844) { NextStarters("", null) { picked += it } }.use { film ->
            film.roll(60)
            assertEquals(emptyList(), picked, "Nobody has touched the screen yet")
            film.tap(RuStrings.chatStarter2)
            film.roll(30)
            assertEquals(listOf(RuStrings.chatStarter2), picked)
        }
    }
}
