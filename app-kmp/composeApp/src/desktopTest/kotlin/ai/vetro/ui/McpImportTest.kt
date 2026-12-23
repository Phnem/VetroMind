package ai.vetro.ui

import ai.vetro.ui.screens.*
import kotlin.test.*

class McpImportTest {
    @Test fun readsAClaudeDesktopBlock() {
        val servers = parseMcpConfig("""
            {"mcpServers": {
              "files": {"command": "npx", "args": ["-y", "server-filesystem", "C:\\Data"], "env": {"API_KEY": "k"}},
              "docs": {"url": "https://mcp.example.com/sse", "headers": {"Authorization": "Bearer t"}, "disabled": true}
            }}
        """, en = true)
        val (files, docs) = servers
        assertEquals("files", files.name)
        assertEquals("stdio", files.transport)
        assertEquals(listOf("-y", "server-filesystem", "C:\\Data"), files.args)
        assertEquals(mapOf("API_KEY" to "k"), files.env)
        assertTrue(files.enabled && files.requireConfirmDangerous)
        assertEquals("http", docs.transport)
        assertEquals("Bearer t", docs.headers["Authorization"])
        assertFalse(docs.enabled)
    }

    @Test fun readsTheShapesDocumentationUses() {
        // The inner part alone, with the comma that followed it.
        assertEquals("a", parseMcpConfig(""""mcpServers": {"a": {"command": "uvx"}},""", en = true).single().name)
        // VS Code's key, a bare map and one server with no name.
        assertEquals("b", parseMcpConfig("""{"servers": {"b": {"url": "http://127.0.0.1:9000/mcp"}}}""", en = true).single().name)
        assertEquals("c", parseMcpConfig("""{"c": {"command": "node"}}""", en = true).single().name)
        assertEquals("example", parseMcpConfig("""{"url": "https://api.example.com/mcp"}""", en = true).single().name)
    }

    @Test fun saysWhatIsWrong() {
        for (bad in listOf("{", "{}", """{"a": 1}""", """{"a": {}}""", """{"a": {"url": "file:///etc"}}""",
            """{"a": {"command": "x", "args": [{}]}}""", """{"a": {"command": "x", "env": {"K": {}}}}""")) {
            assertTrue(assertFailsWith<IllegalArgumentException>(bad) { parseMcpConfig(bad, en = true) }.message!!.isNotBlank())
        }
    }

    @Test fun variablesNeedNames() {
        assertEquals(mapOf("A" to "1", "B" to "x=y"), envLines("A=1\n\n B = x=y "))
        assertNull(envLines("=value"))
        assertNull(envLines("no equals"))
        assertNull(serverForm("x", false, "node", "", "broken"))
    }
}
