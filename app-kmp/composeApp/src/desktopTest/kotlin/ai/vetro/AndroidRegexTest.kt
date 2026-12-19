package ai.vetro

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** Android compiles patterns with ICU, which refuses a bare `}` or `{` that the desktop JVM accepts. */
class AndroidRegexTest {
    @Test
    fun patternsHaveNoBareBraces() {
        val quotes = "\"\"\""
        val literal = Regex("Regex\\(\\s*(?:$quotes(.*?)$quotes|\"((?:[^\"\\\\]|\\\\.)*)\")", RegexOption.DOT_MATCHES_ALL)
        val allowed = Regex("""\\\\|\\[pPxN]\{[^}]*\}|\\.|\[\^?\]?(?:\\.|[^\]\\])*\]|\{\d+(?:,\d*)?\}""")
        var seen = 0
        val bad = File("src").walk().filter { it.extension == "kt" && "Main" in it.path }.flatMap { file ->
            literal.findAll(file.readText()).mapNotNull { m ->
                seen++
                val pattern = m.groupValues[1].ifEmpty { m.groupValues[2].replace("\\\\", "\\").replace("\\\"", "\"") }
                if (allowed.replace(pattern, "").any { it == '{' || it == '}' }) "${file.name}: $pattern" else null
            }
        }.toList()
        assertTrue(seen > 40, "found only $seen patterns")
        assertEquals(emptyList(), bad)
    }
}
