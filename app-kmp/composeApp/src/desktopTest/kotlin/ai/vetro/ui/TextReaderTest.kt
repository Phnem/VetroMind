package ai.vetro.ui

import ai.vetro.model.SpaceFile
import ai.vetro.ui.components.*
import ai.vetro.ui.theme.LocalVetroColors
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.unit.Density
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The built-in reader in both themes, with its options bubble closed and open. */
class TextReaderTest {
    private val plain = (1..40).joinToString("\n\n") { "Абзац $it. Кофейня открывается в восемь утра, а к полудню здесь уже не найти свободного стола: соседи приходят за завтраком и остаются поработать." }
    private val table = "| Блюдо | Цена | Есть |\n|---|---:|:-:|\n| Капучино | 210 ₽ | ✓ |\n| Сырники | 320 ₽ | ✗ |\n"

    @Test
    fun longTextIsSplitWithoutLosingAnything() {
        val lines = (1..4000).map { "строка $it" }
        assertEquals(lines, readingPieces(lines.joinToString("\n")).flatMap { it.split("\n") })
        val solid = "слово ".repeat(5000)
        assertEquals(solid, readingPieces(solid).joinToString(""))
        assertTrue(readingPieces("x".repeat(20_000)).size > 5)
        assertEquals(emptyList(), readingPieces(""))
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun previewReader() {
        val cases = listOf(Triple("notes.txt", plain, "text"), Triple("report.md", "# Отчёт\n\nКороткий документ со **сводкой** и таблицей.\n\n$table", "md"), Triple("menu.csv", "Блюдо,Цена\nКапучино,210\nСырники,320\n", "csv"))
        for (dark in listOf(true, false)) for ((name, text, id) in cases) {
            val scene = ImageComposeScene(width = 780, height = 1600, density = Density(2f)) {
                VetroTheme(darkTheme = dark) {
                    CompositionLocalProvider(LocalVetroColors provides LocalVetroColors.current.reading()) {
                        TextReader(SpaceFile(path = name, size = text.length.toLong()), text, rememberFileActions("c1"), {})
                    }
                }
            }
            var now = 0L
            fun frames(count: Int) = repeat(count) { scene.render(now * 1_000_000L).close(); now += 16 }
            fun save(suffix: String) = scene.render(now * 1_000_000L).use { image ->
                image.encodeToData()!!.use { File("build/reports/reader-$id-${if (dark) "dark" else "light"}$suffix.png").apply { parentFile.mkdirs(); writeBytes(it.bytes) } }
            }
            try {
                frames(60); save("")
                val bubble = Offset(780f - 14f * 2 - 46f, 8f * 2 + 46f)
                scene.sendPointerEvent(PointerEventType.Move, bubble); scene.sendPointerEvent(PointerEventType.Press, bubble); frames(2)
                scene.sendPointerEvent(PointerEventType.Release, bubble); frames(60); save("-menu")
            } finally { scene.close() }
        }
    }
}
