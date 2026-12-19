package ai.vetro.ui.components

import kotlin.test.Test
import kotlin.test.assertTrue
import kotlin.test.assertEquals
import kotlin.test.assertIs

class MarkdownAndCodeTest {

    @Test
    fun normalizesCommonAliases() {
        assertEquals("python", CodeLanguageDetector.identify("py", "x = 1"))
        assertEquals("kotlin", CodeLanguageDetector.identify("kt", "val x = 1"))
        assertEquals("rust", CodeLanguageDetector.identify("rs", "let x = 1;"))
        assertEquals("javascript", CodeLanguageDetector.identify("js", "const a = 1"))
    }

    @Test
    fun detectsLanguageByHeuristicsAndFallsBackOnShortSnippets() {
        assertEquals("plain", CodeLanguageDetector.identify(null, "x = 1"))
        assertEquals(
            "kotlin",
            CodeLanguageDetector.identify(null, "fun greet(name: String): String { val msg = \"Hi \$name\"; return msg }"),
        )
        assertEquals(
            "rust",
            CodeLanguageDetector.identify(null, "pub fn main() -> Result<()> { let mut x = Vec::new(); Ok(()) }"),
        )
        assertEquals(
            "sql",
            CodeLanguageDetector.identify(null, "SELECT id, display_name FROM models WHERE verified = 1;"),
        )
    }

    @Test
    fun parsesMarkdownCodeFileAndA2UiBlocks() {
        val md = """
            # Заголовок
            Обычный текст с `кодом`.
            
            ```py
            def hello(name):
                return f"Hi {name}"
            ```
            
            ```a2ui
            {"title":"Card","items":[{"label":"GPU","value":"RTX 3060 Ti"}]}
            ```
            
            ```vetro-file
            {"name":"plan.json","mime":"application/json","size":"12 B","content":"{\"ok\":true}"}
            ```
        """.trimIndent()

        val blocks = parseChatMarkdown(md)
        assertEquals(5, blocks.size)
        assertIs<RenderedBlock.Heading>(blocks[0])
        assertIs<RenderedBlock.Paragraph>(blocks[1])
        val code = assertIs<RenderedBlock.CodeBlock>(blocks[2])
        assertEquals("py", code.infoLang)
        assertIs<RenderedBlock.A2UiSurface>(blocks[3])
        val file = assertIs<RenderedBlock.FileArtifact>(blocks[4])
        assertEquals("plan.json", file.name)
    }

    @Test
    fun tableInsideMarkdownFenceIsDrawnAsTable() {
        val table = parseChatMarkdown("```markdown\n| № | Тема |\n|---|---|\n| 1 | Зерно |\n```").single()
        assertTrue(table is TableBlock && table.rows == listOf(listOf("1", "Зерно")))
        assertTrue(parseChatMarkdown("```markdown\n# Заголовок\n```").single() is RenderedBlock.CodeBlock)
    }
}
