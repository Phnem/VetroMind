package ai.vetro

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class WarmClassesTest {
    @Test
    fun theListsNameClassesThatExist() {
        val own = WarmClasses.own()
        assertTrue("ai.vetro.ui.screens.ChatScreenKt" in own)
        assertEquals(own.size, WarmClasses.load(own))
        // After an update of a library some names may go, but not many: otherwise run tools/warm_classes.py again.
        val libraries = WarmClasses::class.java.getResource("/warm-classes.txt")!!.readText().lines().filter { it.isNotEmpty() }
        val found = WarmClasses.load(libraries)
        assertTrue(found > libraries.size * 9 / 10, "only $found of ${libraries.size}")
    }

    @Test
    fun aNameThatIsGoneIsSkipped() = assertEquals(1, WarmClasses.load(listOf("ai.vetro.NoSuchClass", "java.lang.String")))
}
