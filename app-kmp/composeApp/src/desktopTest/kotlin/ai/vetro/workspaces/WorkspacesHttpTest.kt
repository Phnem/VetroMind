package ai.vetro.workspaces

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

class WorkspacesHttpTest {

    private fun runGit(dir: File, vararg args: String) {
        val pb = ProcessBuilder(listOf("git") + args.toList()).directory(dir)
        val proc = pb.start()
        val code = proc.waitFor()
        check(code == 0) { "git ${args.joinToString(" ")} failed with $code: ${proc.errorStream.bufferedReader().readText()}" }
    }

    @Test
    fun fileMapByteSpliceOptimisticForkAndPortableTransferWorkEndToEndAgainstHostd() = runBlocking {
        val dataDir = createTempDirectory("vetro-stage9-data").toFile()
        val srcProj = createTempDirectory("vetro-stage9-src").toFile()
        val dstProj = createTempDirectory("vetro-stage9-dst").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = File(checkNotNull(System.getProperty("vetro.test.host")))

        // Prepare git repo + identical clone for transfer test.
        runGit(srcProj, "init")
        runGit(srcProj, "config", "user.email", "stage9@vetro.local")
        runGit(srcProj, "config", "user.name", "Stage 9")
        runGit(srcProj, "config", "core.autocrlf", "false")
        File(srcProj, "notes.txt").writeBytes("\uFEFFline 1\r\nline 2\r\nline 3".toByteArray(Charsets.UTF_8))
        runGit(srcProj, "add", ".")
        runGit(srcProj, "commit", "-m", "init")
        dstProj.deleteRecursively()
        runGit(srcProj.parentFile, "clone", srcProj.absolutePath, dstProj.absolutePath)
        runGit(dstProj, "config", "core.autocrlf", "false")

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

                // Register src and dst projects on the host.
                val srcId = Json.parseToJsonElement(
                    http.post("$base/api/v1/projects/attach") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"path":${Json.encodeToString(kotlinx.serialization.serializer<String>(), srcProj.absolutePath)}}""")
                    }.bodyAsText(),
                ).jsonObject["id"]!!.jsonPrimitive.content
                val dstId = Json.parseToJsonElement(
                    http.post("$base/api/v1/projects/attach") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"path":${Json.encodeToString(kotlinx.serialization.serializer<String>(), dstProj.absolutePath)}}""")
                    }.bodyAsText(),
                ).jsonObject["id"]!!.jsonPrimitive.content

                // 1) File map + byte-splice edit preserving BOM, CRLF, and no trailing newline!
                val map = client.projectFileMap(srcId)
                assertEquals(1, map.entries.size)
                assertEquals("f1", map.entries[0].id)
                assertEquals("notes.txt", map.entries[0].path)

                val spliceResp = http.post("$base/api/v1/workspaces/projects/$srcId/splice") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"target":"f1","revision":"${map.entries[0].revision}","parts":[{"ref":"f1","lines":[1,1]},{"text":"spliced line 2\r\n"},{"ref":"f1","lines":[3,3]}]}""",
                    )
                }
                assertEquals(200, spliceResp.status.value, spliceResp.bodyAsText())
                val splicedBytes = File(srcProj, "notes.txt").readBytes()
                assertEquals("\uFEFFline 1\r\nspliced line 2\r\nline 3", splicedBytes.toString(Charsets.UTF_8))

                // 2) Optimistic fork: approval card MUST be rejected (400), preference ask card starts isolated branch!
                val badFork = http.post("$base/api/v1/workspaces/forks/start") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"candidate":{"question_id":"q-app","task_id":"t-1","project_id":"$srcId","card_type":"approval","wait_for_me":false,"missing_required_data":false,"isolation_available":true,"project_enabled":true,"options":[{"id":"A","label":"A","reversible_local":true,"estimated_diff_lines":5}]}}""",
                    )
                }
                assertEquals(400, badFork.status.value)

                val okFork = http.post("$base/api/v1/workspaces/forks/start") {
                    contentType(ContentType.Application.Json)
                    setBody(
                        """{"candidate":{"question_id":"q-pref","task_id":"t-1","project_id":"$srcId","card_type":"ask","wait_for_me":false,"missing_required_data":false,"isolation_available":true,"project_enabled":true,"options":[{"id":"A","label":"Quick","reversible_local":true,"estimated_diff_lines":5},{"id":"B","label":"Big","reversible_local":true,"estimated_diff_lines":90}]}}""",
                    )
                }
                assertEquals(200, okFork.status.value, okFork.bodyAsText())
                assertTrue(client.listOptimisticForks("t-1").any { it.questionId == "q-pref" && it.status == "fork_running" })
                val discarded = client.discardOptimisticFork("q-pref", switchToOption = "B")
                assertEquals("switched_to_alt", discarded.status)

                // 3) Portable transfer export -> resumable import -> isolated stage -> publish into dstProj!
                val exportJson = Json.parseToJsonElement(
                    http.post("$base/api/v1/workspaces/transfers/export") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"project_id":"$srcId","cursor":"c-1"}""")
                    }.bodyAsText(),
                ).jsonObject
                val manifest = exportJson["manifest"]!!
                val transferId = manifest.jsonObject["transfer_id"]!!.jsonPrimitive.content
                val chunks = exportJson["chunks_b64"]!!.jsonObject

                val beginJson = Json.parseToJsonElement(
                    http.post("$base/api/v1/workspaces/transfers/import/begin") {
                        contentType(ContentType.Application.Json)
                        setBody(manifest.toString())
                    }.bodyAsText(),
                ).jsonObject
                val missing = beginJson["missing_chunks"]!!.jsonArray.map { it.jsonPrimitive.content }
                assertTrue(missing.isNotEmpty())
                for (sha in missing) {
                    val up = http.post("$base/api/v1/workspaces/transfers/$transferId/chunks/$sha") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"compressed_b64":"${chunks[sha]!!.jsonPrimitive.content}"}""")
                    }
                    assertEquals(204, up.status.value)
                }

                val stageResp = http.post("$base/api/v1/workspaces/transfers/$transferId/stage") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"target_project_id":"$dstId"}""")
                }
                assertEquals(200, stageResp.status.value, stageResp.bodyAsText())
                val pubResp = http.post("$base/api/v1/workspaces/transfers/$transferId/publish") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"target_project_id":"$dstId"}""")
                }
                assertEquals(200, pubResp.status.value, pubResp.bodyAsText())
                assertEquals(
                    "\uFEFFline 1\r\nspliced line 2\r\nline 3",
                    File(dstProj, "notes.txt").readBytes().toString(Charsets.UTF_8),
                )

                // 4) Isolated branch overlay write + materialized checkout + HPKE-sealed export/import endpoint!
                val branchJson = Json.parseToJsonElement(
                    http.post("$base/api/v1/workspaces/branches") {
                        contentType(ContentType.Application.Json)
                        setBody("""{"project_id":"$srcId","assumption_note":"what-if"}""")
                    }.bodyAsText(),
                ).jsonObject
                val branchId = branchJson["branch_id"]!!.jsonPrimitive.content
                val putOverlay = http.post("$base/api/v1/workspaces/branches/$branchId/files") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"rel_path":"draft.txt","content":"isolated overlay\n"}""")
                }
                assertEquals(200, putOverlay.status.value, putOverlay.bodyAsText())
                assertTrue(!File(srcProj, "draft.txt").exists())
                val coResp = http.post("$base/api/v1/workspaces/branches/$branchId/checkout")
                assertEquals(200, coResp.status.value, coResp.bodyAsText())
                val coDir = File(Json.parseToJsonElement(coResp.bodyAsText()).jsonObject["checkout_dir"]!!.jsonPrimitive.content)
                assertEquals("isolated overlay\n", File(coDir, "draft.txt").readText())

                val trustStatus = Json.parseToJsonElement(http.get("$base/api/v1/trust/status").bodyAsText()).jsonObject
                val hostId = trustStatus["host_id"]!!.jsonPrimitive.content
                val hostX25519 = trustStatus["host_x25519_public_b64"]!!.jsonPrimitive.content
                val sealedEnv = http.post("$base/api/v1/workspaces/transfers/export") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"project_id":"$srcId","recipient_host_id":"$hostId","recipient_x25519_public_b64":"$hostX25519"}""")
                }.bodyAsText()
                val importSealed = http.post("$base/api/v1/workspaces/transfers/import/sealed") {
                    contentType(ContentType.Application.Json)
                    setBody("""{"envelope":$sealedEnv}""")
                }
                assertEquals(200, importSealed.status.value, importSealed.bodyAsText())
            }
        } finally {
            client.close()
            http.close()
            process.destroyForcibly().waitFor()
            dataDir.deleteRecursively()
            srcProj.deleteRecursively()
            dstProj.deleteRecursively()
        }
        Unit
    }
}
