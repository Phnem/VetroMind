package ai.vetro

import com.sun.net.httpserver.HttpServer
import java.net.InetSocketAddress
import java.net.URI
import kotlinx.coroutines.*
import kotlin.test.*
class ToolsTest {
    @Test fun schemaAndRepair()=runBlocking {
        var attempts=0
        val plan=planTool(ToolKind.Python,"add",{}) {
            attempts++
            when(attempts){
                1 -> "invalid"
                2 -> """{"kind":"Bash","text":"wrong"}"""
                else -> """{"kind":"Python","text":"print(4)"}"""
            }
        }
        assertEquals(3,attempts)
        assertEquals("print(4)",plan.text)
        assertFails {planTool(ToolKind.Search,"x",{}) {"invalid"}}
        assertFails {ToolCall(ToolKind.Browser,"file:///secret").validate(ToolKind.Browser)}
        val gate=PageGate("http://localhost:8080")
        assertFalse(gate.allowed(URI("http://localhost:8081")))
        assertFalse(gate.allowed(URI("https://example.com/")))
        val index=runLogged(ToolCall(ToolKind.Index,"искра"),ToolInput("test","один\nИскра".encodeToByteArray())) {}
        assertTrue("test · 2" in index.text)
        assertEquals("Готово",recentTools.value.first().status)
        assertFalse("Искра" in recentTools.value.toString())
    }

    @Test fun dockerIsolationAndArtifacts()=runBlocking {
        if(System.getenv("VETRO_TOOLS_TEST")!="1") return@runBlocking
        val code="""
            import os,socket
            assert os.getuid()!=0 and not os.path.exists('/var/run/docker.sock')
            assert os.listdir('/sys/class/net')==['lo']
            print(open('input').read())
            open('out/a.txt','w').write('ok')
        """.trimIndent()
        val r=executeTool(ToolCall(ToolKind.Python,code),ToolInput("x","hello".encodeToByteArray())){}
        assertEquals(0,r.exit,r.error)
        assertEquals("hello",r.text.trim())
        assertEquals("b2s=",r.files["a.txt"])
        val b=executeTool(ToolCall(ToolKind.Bash,"echo hello; echo error >&2; exit 3"),null){}
        assertEquals(3,b.exit)
        assertEquals("error",b.error.trim())
        val job=launch {executeTool(ToolCall(ToolKind.Bash,"sleep 60"),null){}}
        delay(1300); job.cancelAndJoin()
    }

    @Test fun webSearch()=runBlocking {
        if(System.getenv("VETRO_SEARCH_TEST")!="1") return@runBlocking
        val result=executeTool(ToolCall(ToolKind.Search,"Kotlin documentation"),null){}
        assertTrue("https://" in result.text && "http:///" !in result.text)
    }
    @Test fun browserClickAndLayout()=runBlocking {
        if(System.getenv("VETRO_TOOLS_TEST")!="1") return@runBlocking
        val web=HttpServer.create(InetSocketAddress("127.0.0.1",0),0)
        web.createContext("/") { req ->
            val html="""<html><body><button id="go" style="width:500px" onclick="this.innerText='success'">open</button><img src="https://example.invalid/no"></body></html>""".encodeToByteArray()
            req.responseHeaders.set("Content-Type","text/html")
            req.sendResponseHeaders(200,html.size.toLong())
            req.responseBody.use{it.write(html)}
        }
        web.start()
        try {
            val r=executeTool(ToolCall(ToolKind.Browser,"http://127.0.0.1:"+web.address.port+"/",listOf("#go")),null){}
            assertEquals(2,r.files.size)
            assertEquals(360,shotPreview(r.files.getValue("layout-360.jpg"))?.width)
            assertEquals(1440,shotPreview(r.files.getValue("layout-1440.jpg"))?.width)
            assertTrue("success" in r.text && "148 px" in r.text && "выход 0 px" in r.text,r.text)
            assertTrue("Заблокировано запросов: 2" in r.text,r.text)
        } finally {web.stop(0)}
    }
}
