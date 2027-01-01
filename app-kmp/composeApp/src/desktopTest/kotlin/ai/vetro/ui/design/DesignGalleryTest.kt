package ai.vetro.ui.design

import kotlin.test.assertEquals
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

/**
 * With VETRO_GALLERY set to a folder, draws every screen there; VETRO_GALLERY_ONLY picks cases by a part of their name,
 * VETRO_GALLERY_LOOK one of the two designs. Without it a few screens stand for all, and the new design is measured on
 * them: only four text sizes, text of at least 4.5:1 on glass and landscape, no word torn in two.
 */
class DesignGalleryTest {
    private val dir = File(System.getenv("VETRO_GALLERY") ?: "build/reports/design")
    private val measured = System.getenv("VETRO_GALLERY") == null
    private val only = System.getenv("VETRO_GALLERY_ONLY")?.split(',')?.map { it.trim() }?.filter { it.isNotEmpty() }
        ?: listOf("chat-empty-phone", "system-phone", "models-phone", "settings-root-phone", "onboarding-theme-phone").takeIf { measured }
    private val look = System.getenv("VETRO_GALLERY_LOOK")?.takeIf { it.isNotBlank() }

    private fun draw(look: String, design: VetroDesign) {
        if (this.look != null && this.look != look) return
        for (dark in listOf(true, false)) {
            // The app paints the landscape in the background; here it has to be in the first frame.
            if (design == VetroDesign.Next) LandscapeArt.of(dark)
            for (case in DesignGallery.cases.filter { case -> (case.design ?: design) == design && only?.any { it in case.id } ?: true }) {
                val name = "${case.id}-${if (dark) "dark" else "light"}"
                val texts = mutableListOf<Reading>()
                val png = DesignGallery.render(case, read = { texts += it }) { content ->
                    CompositionLocalProvider(LocalSceneryControl provides remember { Scenery() }) {
                        VetroTheme(darkTheme = dark, design = design) { content() }
                    }
                }
                assertTrue(png.isNotEmpty())
                if (measured && design == VetroDesign.Next) {
                    val roles = TextRole.entries.map { it.size.value }
                    assertEquals(emptyList(), texts.filter { text -> !roles.containsAll(text.sizes) || text.torn != null || (text.contrast ?: 21f) < 4.5f }, name)
                }
                DesignGallery.save(File(dir, look), name, png)
                File(File(dir, look), "$name.txt").writeText(texts.joinToString("\n"))
            }
        }
    }

    @Test fun classic() = draw("classic", VetroDesign.Classic)
    @Test fun next() = draw("next", VetroDesign.Next)
}
