package ai.vetro.inference

import ai.vetro.net.VetroHostClient
import io.ktor.client.HttpClient
import io.ktor.client.engine.cio.CIO
import io.ktor.client.request.get
import io.ktor.client.request.post
import io.ktor.client.request.setBody
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.contentType
import java.io.File
import java.net.ServerSocket
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

class InferenceAndAppsHttpTest {

    @Test
    fun stage10ContextMapPeekAndStage11ZeroLlmMiniAppWorkEndToEndOfflineWithNoModel() = runBlocking {
        val dataDir = createTempDirectory("vetro-s10-11-data").toFile()
        val projDir = createTempDirectory("vetro-s10-11-proj").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = File(checkNotNull(System.getProperty("vetro.test.host")))

        // Write a large log with repeated errors + 1 rare FATAL root cause.
        val sb = StringBuilder()
        repeat(400) { i -> sb.append("2026-12-22T01:00:00Z ERROR timeout worker-$i\n") }
        sb.append("2026-12-22T01:05:00Z FATAL out of disk space in /data\n")
        File(projDir, "server.log").writeText(sb.toString())

        val process = ProcessBuilder(
            binary.absolutePath, "--port", port.toString(), "--data-dir", dataDir.absolutePath,
        ).apply {
            environment()["VETRO_SECRET_BACKEND"] = "memory"
            redirectOutput(ProcessBuilder.Redirect.DISCARD)
            redirectError(ProcessBuilder.Redirect.DISCARD)
        }.start()

        val base = "http://127.0.0.1:$port"
        val http = HttpClient(CIO)
        val client = VetroHostClient(base)
        try {
            withTimeout(45_000) {
                while (process.isAlive && runCatching { http.get("$base/api/v1/health").status.value == 200 }.getOrDefault(false).not()) {
                    delay(150)
                }

                val projId = Json.parseToJsonElement(
                    http.post("$base/api/v1/projects/attach") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"path":${Json.encodeToString(kotlinx.serialization.serializer<String>(), projDir.absolutePath)}}""")
                    }.bodyAsText(),
                ).jsonObject["id"]!!.jsonPrimitive.content

                // ---- Stage 10: context_map + peek + KV stats ----
                val mapResp = http.post("$base/api/v1/inference/context-map") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"project_id":"$projId","path":"server.log"}""")
                }
                assertEquals(200, mapResp.status.value, mapResp.bodyAsText())
                val mapJson = Json.parseToJsonElement(mapResp.bodyAsText()).jsonObject
                val srcId = mapJson["source_id"]!!.jsonPrimitive.content
                val rev = mapJson["revision"]!!.jsonPrimitive.content
                assertEquals("log", mapJson["kind"]!!.jsonPrimitive.content)
                assertEquals("FATAL", mapJson["log_groups"]!!.jsonArray[0].jsonObject["severity"]!!.jsonPrimitive.content)

                val peekResp = http.post("$base/api/v1/inference/peek") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"project_id":"$projId","id":"$srcId@$rev","range":{"group":"err:1","occurrence":0}}""")
                }
                assertEquals(200, peekResp.status.value, peekResp.bodyAsText())
                assertTrue("out of disk space" in peekResp.bodyAsText())

                val kvStats = client.projectKvStats(projId)
                assertEquals(0, kvStats.cartridgeCount)

                // ---- Stage 11: scenario trace detection + publish + deterministic zero-LLM offline run ----
                val traceBody = """{"project_id":"$projId","input_kind":"structured_report","sample_input":"Vendor: Acme\nTotal: 100","tool_sequence":["read_file","extract"],"output_keys":["vendor","total"],"succeeded":true,"cancelled":false,"ambiguous":false}"""
                val t1 = Json.parseToJsonElement(http.post("$base/api/v1/apps/traces") { contentType(ContentType.Application.Json); setBody(traceBody) }.bodyAsText()).jsonObject
                assertTrue(t1["suggestion"].toString() == "null")
                val t2 = Json.parseToJsonElement(http.post("$base/api/v1/apps/traces") { contentType(ContentType.Application.Json); setBody(traceBody) }.bodyAsText()).jsonObject
                assertTrue(t2["suggestion"]!!.jsonObject["repeat_count"]!!.jsonPrimitive.content.toInt() >= 2)

                val publishBody = """
                {
                  "user_consented": true,
                  "manifest": {
                    "app_id": "report-extractor",
                    "version": 1,
                    "project_id": "$projId",
                    "slash_command": "parse-report",
                    "name": "Report Extractor",
                    "description": "Zero-LLM report parser",
                    "permissions": {},
                    "input_schema": {"fields": []},
                    "output_schema": {"fields": [
                      {"name": "vendor", "field_type": "string", "required": true},
                      {"name": "total", "field_type": "number", "required": true}
                    ]},
                    "steps": [
                      {"op": "extract_after_prefix", "prefix": "Vendor:", "target": "vendor", "as_number": false, "required": true},
                      {"op": "extract_after_prefix", "prefix": "Total:", "target": "total", "as_number": true, "required": true}
                    ],
                    "a2ui_card": {
                      "title": "Отчёт",
                      "fields": [
                        {"label": "Поставщик", "field_key": "vendor"},
                        {"label": "Итого", "field_key": "total", "unit": "USD"}
                      ]
                    },
                    "test_vectors": [
                      {
                        "name": "ru-locale",
                        "input_text": "Vendor: ООО Ветро\nTotal: 1 250,50 USD",
                        "expected_output": {"vendor": "ООО Ветро", "total": 1250.5},
                        "is_holdout": true
                      }
                    ]
                  }
                }
                """.trimIndent()
                val pubResp = http.post("$base/api/v1/apps") {
                    contentType(ContentType.Application.Json)
                    setBody(publishBody)
                }
                assertEquals(200, pubResp.status.value, pubResp.bodyAsText())
                assertEquals(1, client.listMiniApps(projId).size)

                // Run offline with NO model loaded -> llm_calls MUST be 0 and output exact!
                val runOut = client.runMiniApp("report-extractor", "Vendor: Studio\nTotal: 3 400,75 USD")
                assertEquals("ok", runOut.status)
                assertEquals(0, runOut.llmCalls)
                assertEquals("Studio", runOut.a2ui!!.fields[0][1])
                assertEquals("3400.75 USD", runOut.a2ui!!.fields[1][1])

                // Unknown input suggests fallback with cost estimate, llmCalls == 0!
                val fb = client.runMiniApp("report-extractor", "unstructured input without fields")
                assertEquals("fallback_suggested", fb.status)
                assertEquals(0, fb.llmCalls)
                assertTrue(fb.fallback!!.estimatedCostMicros > 0)

                // Direct `/parse-report` chat run with NO running model ("stopped") & 0,500 RU decimal -> 0 LLM calls + native A2UI card!
                val slashChatResp = http.post("$base/api/v1/agent/runs") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"project_id":"$projId","model":"stopped","agent":false,"text":"/parse-report\nVendor: ООО Ветро\nTotal: 0,500 USD"}""",
                    )
                }
                assertEquals(200, slashChatResp.status.value, slashChatResp.bodyAsText())
                val slashJson = Json.parseToJsonElement(slashChatResp.bodyAsText()).jsonObject
                assertEquals("0", slashJson["mini_app"]!!.jsonObject["llm_calls"]!!.jsonPrimitive.content)
                val chatId = slashJson["chat"]!!.jsonObject["id"]!!.jsonPrimitive.content
                val chatMsgs = http.get("$base/api/v1/chats/$chatId/messages").bodyAsText()
                assertTrue("```vetro-a2ui" in chatMsgs, chatMsgs)
                assertTrue("0.5 USD" in chatMsgs, chatMsgs)

                // Shared IDs: `context_map` source_id@revision works directly inside Stage 9 `splice`!
                val spliceViaContextId = http.post("$base/api/v1/workspaces/projects/$projId/splice") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"target":"fatal-extract.log","parts":[{"ref":"$srcId@$rev","lines":[401,401]}]}""",
                    )
                }
                assertEquals(200, spliceViaContextId.status.value, spliceViaContextId.bodyAsText())
                assertTrue("FATAL out of disk space" in File(projDir, "fatal-extract.log").readText())
            }
        } finally {
            client.close()
            http.close()
            process.destroyForcibly().waitFor()
            dataDir.deleteRecursively()
            projDir.deleteRecursively()
        }
        Unit
    }
}
