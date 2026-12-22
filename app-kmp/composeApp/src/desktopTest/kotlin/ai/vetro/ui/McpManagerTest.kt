package ai.vetro.ui

import ai.vetro.ui.screens.*
import kotlin.test.*

class McpManagerTest {
    @Test fun formKeepsArgumentsSeparate() {
        val server = assertNotNull(serverForm(" CLI ", false, "C:\\Program Files\\tool.exe", "--arg\nfolder with spaces\n"))
        assertEquals(listOf("--arg", "folder with spaces"), server.args)
        assertTrue(server.requireConfirmDangerous)
        assertEquals("http", serverForm("API", true, "http://127.0.0.1:9000/mcp", "")?.transport)
        assertNull(serverForm("API", true, "file:///etc", ""))
        assertNull(serverForm("API", true, "https://login:pwd@example.org", ""))
    }
    @Test fun autocompleteIsLocalAndRespectsBusyState() {
        assertEquals("/mcp", slashCommands("/mc", true, true, true).single().first)
        assertTrue(slashCommands("/m", false, false, false).isEmpty())
        assertTrue(slashCommands("/tmp/a", false, true, true).isEmpty())
        val apps = listOf(
            ai.vetro.model.PublishedMiniAppSummary(appId = "a1", projectId = "p1", activeVersion = 1, slashCommand = "parse-report", name = "Разбор отчёта", enabled = true),
            ai.vetro.model.PublishedMiniAppSummary(appId = "a2", projectId = "p1", activeVersion = 1, slashCommand = "disabled-app", name = "Выкл", enabled = false),
        )
        assertEquals("/parse-report" to "Разбор отчёта", slashCommands("/pa", false, false, true, apps).single())
        assertTrue(slashCommands("/di", false, false, true, apps).isEmpty())
    }
}
