package ai.vetro.net

import ai.vetro.model.*
import io.ktor.client.HttpClient
import io.ktor.client.call.body
import io.ktor.client.plugins.HttpTimeout
import io.ktor.client.plugins.HttpTimeoutConfig
import io.ktor.client.plugins.timeout
import io.ktor.client.plugins.plugin
import io.ktor.client.statement.HttpResponse
import io.ktor.client.statement.bodyAsText
import io.ktor.client.engine.cio.CIO
import io.ktor.client.plugins.contentnegotiation.ContentNegotiation
import io.ktor.client.request.*
import io.ktor.client.statement.bodyAsChannel
import io.ktor.http.ContentType
import io.ktor.http.contentType
import io.ktor.http.encodeURLParameter
import io.ktor.utils.io.readAvailable
import io.ktor.serialization.kotlinx.json.json
import io.ktor.utils.io.readUTF8Line
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal class GenerationCancelled : Exception("Задание отменено")

internal fun decodeDelta(payload: String): String? {
    val obj = Json.parseToJsonElement(payload).jsonObject
    obj["error"]?.jsonObject?.let { error ->
        if (error["code"]?.jsonPrimitive?.content == "cancelled") throw GenerationCancelled()
        error(error["message"]?.jsonPrimitive?.content ?: "Ошибка генерации")
    }
    return obj["choices"]?.jsonArray?.firstOrNull()?.jsonObject?.get("delta")
        ?.jsonObject?.get("content")?.jsonPrimitive?.contentOrNull
}

class VetroHostClient(
    initialBaseUrl: String = "http://127.0.0.1:11435",
    /** Access token issued when this device paired by QR. Not needed on the host machine or over USB. */
    private val accessToken: String? = null,
) {
    val baseUrl: String = initialBaseUrl.trimEnd('/')

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        isLenient = true
    }

    private val client = HttpClient(CIO) {
        followRedirects = false
        install(ContentNegotiation) {
            json(json)
        }
        install(HttpTimeout) {
            requestTimeoutMillis = 120_000
            connectTimeoutMillis = 5_000
        }
        engine { requestTimeout = 0 }
    }

    init {
        if (!accessToken.isNullOrBlank()) {
            // Only requests to the host carry the token, never the relay or other third parties.
            client.plugin(io.ktor.client.plugins.HttpSend).intercept { request ->
                if (request.url.buildString().startsWith(baseUrl)) {
                    request.headers.append("Authorization", "Bearer $accessToken")
                }
                execute(request)
            }
        }
    }

    fun close() = client.close()

    suspend fun health(): HostHealth = client.get("$baseUrl/api/v1/health") {
        timeout { requestTimeoutMillis = 6_000 }
    }.checked().body<HostHealth>().also {
        check(it.service == "vetro-hostd" && it.status == "ok") { "Сервер не является хостом Vetro AI" }
    }
    suspend fun hardware(): HardwareSnapshot = client.get("$baseUrl/api/v1/hardware").body()
    suspend fun backends(): List<BackendStatus> = client.get("$baseUrl/api/v1/backends").body()

    suspend fun getSettings(): AppSettings = client.get("$baseUrl/api/v1/settings") {
        timeout { requestTimeoutMillis = 7_000 }
    }.checked().body()
    suspend fun saveSettings(settings: AppSettings): AppSettings =
        client.put("$baseUrl/api/v1/settings") {
            contentType(ContentType.Application.Json)
            setBody(settings)
        }.body()

    @Serializable
    data class LocalMcp(val endpoint: String, val enabled: Boolean, val key: String? = null) {
        override fun toString() = "LocalMcp(enabled=$enabled)"
    }
    private val localMcpUrl = "$baseUrl/api/v1/local-mcp"
    suspend fun localMcp(): LocalMcp = client.get(localMcpUrl).checked().body()
    suspend fun issueMcpKey(): LocalMcp = client.post(localMcpUrl).checked().body()
    suspend fun revokeMcpKey(): LocalMcp = client.delete(localMcpUrl).checked().body()

    /** The key an external agent drives the harness with. Only the host's own computer is told it. */
    @Serializable
    data class AgentKey(
        val endpoint: String,
        val enabled: Boolean,
        val network: Boolean = false,
        val lan: List<String> = emptyList(),
        val key: String? = null,
        val mcp: String = "",
        val tools: kotlinx.serialization.json.JsonArray = kotlinx.serialization.json.JsonArray(emptyList()),
    ) {
        override fun toString() = "AgentKey(enabled=$enabled, network=$network)"
    }
    private val agentKeyUrl = "$baseUrl/api/v1/agent-key"
    suspend fun agentKey(): AgentKey = client.get(agentKeyUrl).checked().body()
    suspend fun issueAgentKey(): AgentKey = client.post(agentKeyUrl).checked().body()
    suspend fun reachAgentKey(network: Boolean): AgentKey = client.patch(agentKeyUrl) {
        contentType(ContentType.Application.Json)
        setBody(mapOf("network" to network))
    }.checked().body()
    suspend fun revokeAgentKey(): AgentKey = client.delete(agentKeyUrl).checked().body()

    private val providersUrl = "$baseUrl/api/v1/providers"

    suspend fun providers(): List<ApiAccount> = client.get(providersUrl) {
        timeout { requestTimeoutMillis = 10_000 }
    }.checked().body()

    suspend fun addProvider(provider: String, key: String): List<ApiAccount> =
        client.post(providersUrl) {
            contentType(ContentType.Application.Json)
            setBody(mapOf("provider" to provider, "key" to key))
        }.checked().body()

    @Serializable
    private data class ProviderChange(val selected: List<String>?, val activate: Boolean?)

    suspend fun changeProvider(id: String, selected: List<String>? = null, activate: Boolean? = null): List<ApiAccount> =
        client.patch("$providersUrl/$id") {
            contentType(ContentType.Application.Json)
            setBody(ProviderChange(selected, activate))
        }.checked().body()

    suspend fun refreshProvider(id: String): List<ApiAccount> =
        client.post("$providersUrl/$id/refresh").checked().body()

    suspend fun removeProvider(id: String): List<ApiAccount> =
        client.delete("$providersUrl/$id").checked().body()

    suspend fun secretsStatus(): List<SecretStatus> = client.get("$baseUrl/api/v1/secrets/status").body()

    @Serializable
    private data class SecretBody(val value: String)

    suspend fun setSecret(key: String, value: String) {
        client.put("$baseUrl/api/v1/secrets/$key") {
            contentType(ContentType.Application.Json)
            setBody(SecretBody(value))
        }.checked()
    }

    @Serializable
    private data class CloudflareDeployBody(
        @SerialName("account_id") val accountId: String,
        @SerialName("api_token") val apiToken: String,
        @SerialName("remember_token") val rememberToken: Boolean,
    )

    suspend fun cloudflareStatus(): CloudflareStatus = client.get("$baseUrl/api/v1/cloudflare/relay").checked().body()

    /** Deploys the relay Worker to the user's own Cloudflare account and returns its workers.dev address. */
    suspend fun cloudflareDeploy(accountId: String, apiToken: String, rememberToken: Boolean): String {
        val response = client.post("$baseUrl/api/v1/cloudflare/relay/deploy") {
            timeout { requestTimeoutMillis = 90_000 }
            contentType(ContentType.Application.Json)
            setBody(CloudflareDeployBody(accountId.trim(), apiToken.trim(), rememberToken))
        }.checked()
        return json.parseToJsonElement(response.bodyAsText()).jsonObject["url"]?.jsonPrimitive?.content.orEmpty()
    }

    suspend fun remoteStatus(): RemoteStatus = client.get("$baseUrl/api/v1/remote/status") {
        timeout { requestTimeoutMillis = 8_000 }
    }.checked().body()

    /** Goes out through the user's Worker and back in through the host: proves the whole Cloudflare path. */
    suspend fun remoteSelftest() {
        client.post("$baseUrl/api/v1/remote/selftest") { timeout { requestTimeoutMillis = 60_000 } }.checked()
    }

    /** The Cloudflare sign-in page to open in the browser; the host receives the answer on its loopback port. */
    suspend fun cloudflareOauthStart(): String {
        val response = client.post("$baseUrl/api/v1/cloudflare/oauth/start") {
            contentType(ContentType.Application.Json)
            setBody("{}")
        }.checked()
        return json.parseToJsonElement(response.bodyAsText()).jsonObject["url"]?.jsonPrimitive?.content.orEmpty()
    }

    suspend fun cloudflareRemove() {
        client.delete("$baseUrl/api/v1/cloudflare/relay") { timeout { requestTimeoutMillis = 60_000 } }.checked()
    }

    suspend fun deleteSecret(key: String) {
        client.delete("$baseUrl/api/v1/secrets/$key").checked()
    }

    suspend fun searchHf(query: String, task: String = "all"): List<HfModelSummary> =
        client.get("$baseUrl/api/v1/hf/search") {
            parameter("q", query)
            if (task != "all") parameter("task", task)
            parameter("limit", 18)
        }.body()

    suspend fun hfModelDetail(repoId: String): HfModelDetail =
        client.get("$baseUrl/api/v1/hf/model/$repoId").body()

    suspend fun listModels(): List<ModelRecord> = client.get("$baseUrl/api/v1/models").body()
    suspend fun listRunningModels(): List<RunningModelInfo> = client.get("$baseUrl/api/v1/models/running").body()
    suspend fun storageSummary(): StorageSummary = client.get("$baseUrl/api/v1/models/storage").body()

    @Serializable
    private data class ImportBody(
        val path: String,
        val background: Boolean = true,
    )

    /** The host checks the file in the background: a 37 GB model takes minutes. Progress comes with the downloads. */
    suspend fun importLocalModel(path: String): DownloadRecord =
        client.post("$baseUrl/api/v1/models/import") {
            contentType(ContentType.Application.Json)
            setBody(ImportBody(path))
        }.checked().body()

    /** Folders and model files on the host computer, so a phone can pick one. */
    suspend fun browseHost(path: String): HostFolder =
        client.get("$baseUrl/api/v1/host/browse") { parameter("path", path) }.checked().body()

    suspend fun engineChoice(modelId: String): EngineChoice =
        client.get("$baseUrl/api/v1/models/$modelId/engine").checked().body()

    @Serializable
    private data class EngineBody(val variant: String, @SerialName("model_id") val modelId: String?)

    suspend fun installEngine(variant: String, modelId: String?): EngineInstallStatus =
        client.post("$baseUrl/api/v1/engines/install") {
            contentType(ContentType.Application.Json)
            setBody(EngineBody(variant, modelId))
        }.checked().body()

    suspend fun engineInstall(): EngineInstallStatus = client.get("$baseUrl/api/v1/engines/install").checked().body()

    // ---- Agent runs: the host does the work, the app only watches and answers cards ----
    @Serializable
    private data class RunBody(
        @SerialName("chat_id") val chatId: String?,
        @SerialName("project_id") val projectId: String?,
        val text: String,
        val model: String,
        val agent: Boolean,
        val retry: Boolean,
        val temperature: Float,
        @SerialName("top_p") val topP: Float,
        @SerialName("max_tokens") val maxTokens: Int?,
        @SerialName("reasoning_effort") val effort: String?,
        @SerialName("request_id") val requestId: String,
        @SerialName("after_run") val afterRun: String?,
        @SerialName("revision_target") val revisionTarget: String?,
        @SerialName("expected_last") val expectedLast: String?,
    )

    suspend fun startRun(
        chatId: String?, text: String, model: String, agent: Boolean, retry: Boolean,
        temperature: Float, topP: Float, maxTokens: Int?, effort: String?,
        revisionTarget: String? = null, expectedLast: String? = null, projectId: String? = null,
        requestId: String = java.util.UUID.randomUUID().toString(),
    ): StartedRun {
        val body = RunBody(chatId, projectId, text, model, agent, retry, temperature, topP, maxTokens, effort,
            requestId, null, revisionTarget, expectedLast)
        suspend fun send(endpoint: String): StartedRun = client.post("$baseUrl/api/v1/agent/$endpoint") {
            contentType(ContentType.Application.Json)
            setBody(body)
        }.checked().body()
        try {
            return send(if (revisionTarget == null) "runs" else "revisions")
        } catch (lost: java.io.IOException) {
            // Never re-submit a potentially paid operation to hosts without request IDs.
            for (wait in listOf(650L, 1800L, 3500L)) {
                kotlinx.coroutines.delay(wait)
                try { return send("receipt") }
                catch (e: kotlinx.coroutines.CancellationException) { throw e }
                catch (_: Exception) { /* Wait for the network or host transaction. */ }
            }
            throw lost
        }
    }

    suspend fun enqueue(chat: String, project: String?, after: String, text: String, model: String, agent: Boolean,
                        temperature: Float, topP: Float, maxTokens: Int?, effort: String?,
                        requestId: String = java.util.UUID.randomUUID().toString()) {
        val body = RunBody(chat, project, text, model, agent, false, temperature, topP, maxTokens, effort, requestId, after, null, null)
        suspend fun submit() {
            client.post("$baseUrl/api/v1/agent/queue/$chat") {
                contentType(ContentType.Application.Json)
                setBody(body)
            }.checked()
        }
        try { submit() } catch (_: java.io.IOException) {
            kotlinx.coroutines.delay(650)
            submit() // same request ID if the host accepted it but the acknowledgement was lost
        }
    }

    suspend fun promptQueue(chat: String): ai.vetro.model.PromptQueue =
        client.get("$baseUrl/api/v1/agent/queue/$chat").checked().body()

    suspend fun removePrompt(chat: String, request: String) {
        client.delete("$baseUrl/api/v1/agent/queue/$chat/$request").checked()
    }

    suspend fun resumePrompts(chat: String) {
        client.post("$baseUrl/api/v1/agent/queue/$chat/resume").checked()
    }

    internal suspend fun progress(id: String): ai.vetro.RunProgress? {
        val response = client.get("$baseUrl/api/v1/agent/runs/$id/progress")
        if (response.status.value == 404) return null
        return response.checked().body()
    }

    suspend fun activeRuns(): List<AgentRunBrief> = client.get("$baseUrl/api/v1/agent/runs").checked().body()

    suspend fun stopRun(id: String) {
        client.delete("$baseUrl/api/v1/agent/runs/$id").checked()
    }

    suspend fun answerCard(runId: String, answer: kotlinx.serialization.json.JsonObject) {
        client.post("$baseUrl/api/v1/agent/runs/$runId/answer") {
            contentType(ContentType.Application.Json)
            setBody(answer)
        }.checked()
    }

    /** Live events of a run. Returns false when the host no longer knows it. */
    suspend fun followRun(id: String, after: Long? = null, onEvent: suspend (AgentEvent) -> Unit): Boolean =
        client.prepareGet("$baseUrl/api/v1/agent/runs/$id/events") {
            if (after != null) parameter("after", after)
            timeout { requestTimeoutMillis = HttpTimeoutConfig.INFINITE_TIMEOUT_MS }
        }.execute { response ->
            if (response.status.value == 404) return@execute false
            response.checked()
            val channel = response.bodyAsChannel()
            while (!channel.isClosedForRead) {
                val line = channel.readUTF8Line() ?: break
                if (!line.startsWith("data:")) continue
                val payload = line.removePrefix("data:").trim()
                if (payload.startsWith("{")) onEvent(json.decodeFromString<AgentEvent>(payload))
            }
            true
        }

    @Serializable
    private data class CheckBody(val index: Int, val checked: Boolean)

    /** Ticks a checklist item in a saved message and returns the new text. */
    suspend fun checkItem(messageId: String, index: Int, checked: Boolean): String {
        val response = client.post("$baseUrl/api/v1/messages/$messageId/check") {
            contentType(ContentType.Application.Json)
            setBody(CheckBody(index, checked))
        }.checked()
        return json.parseToJsonElement(response.bodyAsText()).jsonObject["content"]?.jsonPrimitive?.content.orEmpty()
    }

    /** Removes a generated picture or video: the file, and its block in the saved message. */
    suspend fun deleteGenerated(chatId: String, path: String) {
        client.delete("$baseUrl/api/v1/chats/$chatId/generated?path=" + path.encodeURLParameter()).checked()
    }

    // ---- Files and pages the assistant made ----
    class Fetched(val status: Int, val mime: String, val policy: String, val bytes: ByteArray)

    /** Raw bytes of an API path. Pages in the phone's sandbox are served through this, so the token never reaches them. */
    suspend fun fetch(path: String): Fetched {
        val response = client.get("$baseUrl$path") { timeout { requestTimeoutMillis = 180_000 } }
        return Fetched(response.status.value, response.headers["Content-Type"].orEmpty(),
            response.headers["Content-Security-Policy"].orEmpty(), response.body())
    }

    private fun spaceFile(space: String, path: String) = "$baseUrl/api/v1/workspaces/$space/file?path=" + path.encodeURLParameter()

    suspend fun saveSpaceFile(space: String, path: String, target: java.io.File) {
        client.prepareGet(spaceFile(space, path)) {
            timeout { requestTimeoutMillis = HttpTimeoutConfig.INFINITE_TIMEOUT_MS }
        }.execute { response ->
            response.checked()
            val channel = response.bodyAsChannel()
            val buffer = ByteArray(64 * 1024)
            target.outputStream().use { out ->
                while (true) {
                    val n = channel.readAvailable(buffer, 0, buffer.size)
                    if (n < 0) break
                    out.write(buffer, 0, n)
                }
            }
        }
    }

    suspend fun spaceText(space: String, path: String): String =
        client.get(spaceFile(space, path)).checked().body<ByteArray>().decodeToString()

    suspend fun spaceBytes(space: String, path: String): ByteArray = client.get(spaceFile(space, path)).checked().body()

    /** A picture of an HTML page, taken by the host's own browser. */
    suspend fun pageShot(space: String, path: String, width: Int, height: Int): ByteArray =
        client.get("$baseUrl/api/v1/workspaces/$space/shot?path=" + path.encodeURLParameter() + "&width=$width&height=$height") {
            timeout { requestTimeoutMillis = 60_000 }
        }.checked().body()

    @Serializable
    private data class OpenBody(val path: String, val mode: String = "open")

    /** Opens the file on the host computer itself. [mode]: open, reveal (in the file manager) or with (choose a program). */
    suspend fun openOnHost(space: String, path: String, mode: String) {
        client.post("$baseUrl/api/v1/workspaces/$space/open") {
            contentType(ContentType.Application.Json)
            setBody(OpenBody(path, mode))
        }.checked()
    }

    @Serializable
    class SiteAddress(val url: String, val remote: String)

    /** What starting a project would run on the computer. [digest] goes back to [startSite] once the user agrees. */
    @Serializable
    class LaunchPlan(val commands: List<String>, val digest: String)

    suspend fun launchPlan(space: String, path: String): LaunchPlan =
        client.get("$baseUrl/api/v1/workspaces/$space/launch?path=" + path.encodeURLParameter()).checked().body()

    @Serializable
    private data class SiteBody(val path: String, val approved: String? = null)

    suspend fun startSite(space: String, path: String, approved: String? = null): SiteAddress =
        client.post("$baseUrl/api/v1/workspaces/$space/site") {
            // The first start of a project also installs its packages.
            timeout { requestTimeoutMillis = 420_000 }
            contentType(ContentType.Application.Json)
            setBody(SiteBody(path, approved))
        }.checked().body()

    @Serializable
    private data class SandboxBody(val html: String)

    @Serializable
    class SandboxSpace(val space: String, val path: String)

    suspend fun sandbox(html: String): SandboxSpace = client.post("$baseUrl/api/v1/sandbox") {
        contentType(ContentType.Application.Json)
        setBody(SandboxBody(html))
    }.checked().body()

    private suspend fun HttpResponse.checked(): HttpResponse {
        if (status.value >= 400) {
            val reason = runCatching {
                json.parseToJsonElement(bodyAsText()).jsonObject["error"]?.jsonPrimitive?.content
            }.getOrNull()
            if (status.value == 409 && reason == "Задание отменено") throw GenerationCancelled()
            error(reason ?: "HTTP ${status.value}")
        }
        return this
    }

    suspend fun jobs(): InferenceQueue = client.get("$baseUrl/api/v1/jobs").checked().body()

    suspend fun cancelJob(id: String) {
        client.delete("$baseUrl/api/v1/jobs/$id").checked()
    }

    suspend fun startModel(id: String): RunningModelInfo =
        client.post("$baseUrl/api/v1/models/$id/start") {
            timeout { requestTimeoutMillis = 420_000 }
        }.checked().body()

    suspend fun stopModel(id: String) {
        client.post("$baseUrl/api/v1/models/$id/stop").checked()
    }

    suspend fun deleteModel(id: String) {
        client.delete("$baseUrl/api/v1/models/$id").checked()
    }

    suspend fun listDownloads(): List<DownloadRecord> = client.get("$baseUrl/api/v1/downloads").body()

    @Serializable
    private data class StartDownloadBody(
        @SerialName("model_name") val modelName: String,
        @SerialName("hf_repo_id") val hfRepoId: String,
        val filename: String,
        val url: String,
        @SerialName("expected_size") val expectedSize: Long? = null,
        @SerialName("expected_sha256") val expectedSha256: String? = null,
        val quantization: String? = null,
        val task: String = "text-generation",
    )

    suspend fun startDownload(
        modelName: String,
        repoId: String,
        file: HfModelFile,
        task: String,
    ): DownloadRecord = client.post("$baseUrl/api/v1/downloads") {
        contentType(ContentType.Application.Json)
        setBody(
            StartDownloadBody(
                modelName = modelName,
                hfRepoId = repoId,
                filename = file.filename,
                url = file.downloadUrl,
                expectedSize = file.sizeBytes.takeIf { it > 0 },
                expectedSha256 = file.sha256,
                quantization = file.quantization,
                task = task,
            ),
        )
    }.body()

    suspend fun downloadDisks(): List<ai.vetro.model.HostDisk> = client.get("$baseUrl/api/v1/disks").checked().body()

    suspend fun chooseDownloadDisk(mount: String): List<ai.vetro.model.HostDisk> = client.put("$baseUrl/api/v1/disks") {
        contentType(ContentType.Application.Json)
        setBody(mapOf("mount" to mount))
    }.checked().body()

    suspend fun cancelDownload(id: String) {
        client.post("$baseUrl/api/v1/downloads/$id/cancel")
    }

    // ---- Chats & Streaming OpenAI API ----
    suspend fun listProjects(): List<ChatProject> = client.get("$baseUrl/api/v1/projects").checked().body()

    suspend fun createProject(name: String): ChatProject = client.post("$baseUrl/api/v1/projects") {
        contentType(ContentType.Application.Json)
        setBody(mapOf("name" to name))
    }.checked().body()

    suspend fun attachProject(path: String): ChatProject = client.post("$baseUrl/api/v1/projects/attach") {
        contentType(ContentType.Application.Json)
        setBody(mapOf("path" to path))
    }.checked().body()

    internal suspend fun renderCanvas(kind: String, source: String): ByteArray =
        client.post("$baseUrl/api/v1/canvas/preview") {
            contentType(ContentType.Application.Json)
            setBody(mapOf("kind" to kind, "source" to source))
        }.checked().body()

    internal suspend fun historyDelta(epoch: String, cursor: Long): ai.vetro.HistoryDelta =
        client.get("$baseUrl/api/v1/history/delta") {
            parameter("epoch", epoch)
            parameter("after", cursor)
        }.checked().body()

    suspend fun listChats(): List<ChatSession> = client.get("$baseUrl/api/v1/chats").body()

    @Serializable
    private data class CreateChatBody(val title: String, @SerialName("model_id") val modelId: String? = null,
        @SerialName("project_id") val projectId: String? = null)

    suspend fun createChat(title: String, modelId: String?, projectId: String? = null): ChatSession =
        client.post("$baseUrl/api/v1/chats") {
            contentType(ContentType.Application.Json)
            setBody(CreateChatBody(title, modelId, projectId))
        }.checked().body()

    @Serializable
    private data class ChatEdit(val title: String?, val pinned: Boolean?)

    suspend fun editChat(id: String, title: String?, pinned: Boolean?) {
        client.patch("$baseUrl/api/v1/chats/$id") {
            contentType(ContentType.Application.Json)
            setBody(ChatEdit(title, pinned))
        }.checked()
    }

    suspend fun deleteChat(id: String) {
        client.delete("$baseUrl/api/v1/chats/$id")
    }

    suspend fun listMessages(chatId: String): List<ChatMessageRecord> =
        client.get("$baseUrl/api/v1/chats/$chatId/messages").body()

    @Serializable
    private data class AppendMsgBody(val role: String, val content: String, @SerialName("model_id") val modelId: String? = null)

    suspend fun appendMessage(chatId: String, role: String, content: String, modelId: String?): ChatMessageRecord =
        client.post("$baseUrl/api/v1/chats/$chatId/messages") {
            contentType(ContentType.Application.Json)
            setBody(AppendMsgBody(role, content, modelId))
        }.body()

    @Serializable
    private data class HistorySelection(val branch: String?, @SerialName("expected_updated_at") val version: Long)

    suspend fun openHistoryBranch(chat: ChatSession, branch: String?): List<ChatMessageRecord> =
        client.post("$baseUrl/api/v1/chats/${chat.id}/branch/open") {
            contentType(ContentType.Application.Json)
            setBody(HistorySelection(branch, chat.updatedAtMs))
        }.checked().body()

    @Serializable
    private data class BranchBody(val at: String, val direction: Int, @SerialName("expected_last") val last: String)

    suspend fun switchBranch(chat: String, at: String, direction: Int, last: String): List<ChatMessageRecord> =
        client.post("$baseUrl/api/v1/chats/$chat/branch") {
            contentType(ContentType.Application.Json)
            setBody(BranchBody(at, direction, last))
        }.checked().body()

    @Serializable
    private data class RevisionBody(
        val target: String, @SerialName("expected_last") val expectedLast: String,
        val edit: String?, val answer: String, val model: String,
    )

    suspend fun commitRevision(chat: String, target: String, expectedLast: String, edit: String?,
                               answer: String, model: String): List<ChatMessageRecord> =
        client.post("$baseUrl/api/v1/chats/$chat/revision") {
            contentType(ContentType.Application.Json)
            setBody(RevisionBody(target, expectedLast, edit, answer, model))
        }.checked().body()

    @Serializable
    data class OpenAiMsg(val role: String, val content: String)

    @Serializable
    data class OpenAiChatReq(
        val model: String,
        val messages: List<OpenAiMsg>,
        val stream: Boolean = true,
        val temperature: Float? = null,
        @SerialName("top_p") val topP: Float? = null,
        @SerialName("max_tokens") val maxTokens: Int? = null,
        val seed: Long? = null,
        @SerialName("reasoning_effort") val effort: String? = null,
        @SerialName("chat_id") val chatId: String? = null,
    )

    /** Потоковое чтение SSE из OpenAI-совместимого `/v1/chat/completions` */
    fun streamChatCompletion(req: OpenAiChatReq): Flow<String> = flow {
        client.preparePost("$baseUrl/v1/chat/completions") {
            timeout { requestTimeoutMillis = HttpTimeoutConfig.INFINITE_TIMEOUT_MS }
            contentType(ContentType.Application.Json)
            setBody(req)
        }.execute { response ->
            response.checked()
            val channel = response.bodyAsChannel()
            while (!channel.isClosedForRead) {
                val line = channel.readUTF8Line() ?: break
                val trimmed = line.trim()
                if (!trimmed.startsWith("data:")) continue
                val payload = trimmed.removePrefix("data:").trim()
                if (payload == "[DONE]") return@execute
                if (payload.isEmpty()) continue
                val piece = decodeDelta(payload)
                if (!piece.isNullOrEmpty()) emit(piece)
            }
            error("Соединение прервано до завершения ответа")
        }
    }

    // ---- Vetro Pipelines ----
    suspend fun listPipelines(): List<PipelineRecord> = client.get("$baseUrl/api/v1/pipelines").body()

    suspend fun savePipeline(graph: PipelineGraph): PipelineRecord =
        client.post("$baseUrl/api/v1/pipelines") {
            contentType(ContentType.Application.Json)
            setBody(graph)
        }.body()

    suspend fun validatePipeline(graph: PipelineGraph): CompiledExecutionPlan =
        client.post("$baseUrl/api/v1/pipelines/validate") {
            contentType(ContentType.Application.Json)
            setBody(graph)
        }.body()

    @Serializable
    private data class RunPipelineBody(val inputs: Map<String, String> = emptyMap(), val graph: PipelineGraph? = null)

    suspend fun runPipeline(graph: PipelineGraph, inputs: Map<String, String> = emptyMap()): PipelineRunReport =
        client.post("$baseUrl/api/v1/pipelines/${graph.id}/run") {
            timeout { requestTimeoutMillis = HttpTimeoutConfig.INFINITE_TIMEOUT_MS }
            contentType(ContentType.Application.Json)
            setBody(RunPipelineBody(inputs, graph))
        }.body()

    // ---- Cloud GPU ----
    suspend fun cloudOffers(repo: String, file: String, minutes: Int, provider: String = "vast_ai"): CloudOffersResponse =
        client.get("$baseUrl/api/v1/cloud/offers") {
            parameter("repo", repo)
            parameter("filename", file)
            parameter("limit_minutes", minutes)
            parameter("provider", provider)
        }.checked().body()

    suspend fun cloudSessions(): CloudSessionsResponse =
        client.get("$baseUrl/api/v1/cloud/sessions").checked().body()

    @Serializable
    private data class Confirmation(
        @SerialName("confirmed_by_user") val confirmed: Boolean,
        @SerialName("quote_id") val quoteId: String? = null,
        @SerialName("current_expiry") val currentExpiry: Long? = null,
    )

    @Serializable
    private data class TpuProbe(val profile: String, val hourly: Double,
        @SerialName("gpu_per_million") val gpu: Double,
        @SerialName("confirmed_by_user") val confirmed: Boolean)

    suspend fun probeTpu(profile: String, hourly: Double, gpu: Double): TpuBenchmark =
        client.post("$baseUrl/api/v1/cloud/tpu/probe") {
            timeout { requestTimeoutMillis = 360_000 }
            contentType(ContentType.Application.Json)
            setBody(TpuProbe(profile, hourly, gpu, true))
        }.checked().body()

    suspend fun connectTpu(id: String): CloudSessionRecord =
        client.post("$baseUrl/api/v1/cloud/tpu/connect") {
            contentType(ContentType.Application.Json)
            setBody(Confirmation(true, quoteId = id))
        }.checked().body()

    suspend fun startCloudSession(quote: String): CloudSessionRecord =
        client.post("$baseUrl/api/v1/cloud/sessions") {
            contentType(ContentType.Application.Json)
            setBody(Confirmation(true, quoteId = quote))
        }.checked().body()

    suspend fun extendCloudSession(session: CloudSessionRecord): CloudSessionRecord =
        client.post("$baseUrl/api/v1/cloud/sessions/${session.id}/extend") {
            contentType(ContentType.Application.Json)
            setBody(Confirmation(true, currentExpiry = session.expiresAtMs))
        }.checked().body()

    suspend fun stopCloudSession(id: String): CloudSessionRecord =
        client.delete("$baseUrl/api/v1/cloud/sessions/$id").checked().body()

    // ---- Pairing, Diagnostics & Updates ----
    suspend fun createPairingQr(): PairingQrPayload = client.post("$baseUrl/api/v1/pairing/qr").body()
    suspend fun listPairedClients(): List<PairedClientRecord> = client.get("$baseUrl/api/v1/pairing/clients").body()
    suspend fun revokePairedClient(id: String) {
        client.delete("$baseUrl/api/v1/pairing/clients/$id")
    }
    suspend fun vcaJobs(): List<VcaJob> = client.get("$baseUrl/api/v1/vca/jobs").checked().body()
    suspend fun deleteVcaJob(id: String) {
        client.delete("$baseUrl/api/v1/vca/jobs/$id").checked()
    }
    suspend fun networkDiagnostics(): NetworkDiagnosticsReport =
        client.get("$baseUrl/api/v1/network/diagnostics").body()
    suspend fun updatesStatus(): List<ComponentUpdateStatus> =
        client.get("$baseUrl/api/v1/updates/status").body()

    // ---- Stage 5 TPU Discovery & Google Colab BYO Provider ----
    suspend fun listTpuNodes(project: String, zone: String): TpuNodesResponse =
        client.get("$baseUrl/api/v1/cloud/tpu/nodes") {
            parameter("project", project)
            parameter("zone", zone)
        }.checked().body()

    suspend fun colabStatus(): ColabStatusReport =
        client.get("$baseUrl/api/v1/cloud/colab/status").checked().body()

    suspend fun colabRecommend(taskKind: String, requiredVramGb: Int, preferredTier: String? = null): ColabRecommendation =
        client.get("$baseUrl/api/v1/cloud/colab/recommend") {
            parameter("task_kind", taskKind)
            parameter("required_vram_gb", requiredVramGb)
            if (!preferredTier.isNullOrBlank()) parameter("preferred_tier", preferredTier)
        }.checked().body()

    suspend fun colabStartOAuth(): ColabOAuthStartResponse =
        client.post("$baseUrl/api/v1/cloud/colab/oauth/start").checked().body()

    @Serializable
    private data class ColabOAuthExchangeBody(val code: String, val state: String)

    suspend fun colabExchangeOAuth(code: String, state: String) {
        client.post("$baseUrl/api/v1/cloud/colab/oauth/exchange") {
            contentType(ContentType.Application.Json)
            setBody(ColabOAuthExchangeBody(code, state))
        }.checked()
    }

    @Serializable
    private data class ColabStartBody(
        @SerialName("model_id") val modelId: String,
        @SerialName("task_kind") val taskKind: String,
        @SerialName("required_vram_gb") val requiredVramGb: Int,
        @SerialName("preferred_tier") val preferredTier: String? = null,
        @SerialName("time_limit_minutes") val timeLimitMinutes: Int,
        @SerialName("confirmed_by_user") val confirmedByUser: Boolean = true,
    )

    suspend fun colabStart(
        modelId: String,
        taskKind: String,
        requiredVramGb: Int,
        preferredTier: String?,
        timeLimitMinutes: Int,
    ): CloudSessionRecord = client.post("$baseUrl/api/v1/cloud/colab/start") {
        contentType(ContentType.Application.Json)
        setBody(ColabStartBody(modelId, taskKind, requiredVramGb, preferredTier, timeLimitMinutes, true))
    }.checked().body()

    // ---- Native Modules & Skills ----
    suspend fun graftStatus(): GraftStatus = client.get("$baseUrl/api/v1/modules/graft/status").body()

    @Serializable
    private data class GraftQueryBody(val query: String, @SerialName("repo_path") val repoPath: String? = null)

    suspend fun graftQuery(query: String, repoPath: String? = null): GraftQueryResult =
        client.post("$baseUrl/api/v1/modules/graft/query") {
            contentType(ContentType.Application.Json)
            setBody(GraftQueryBody(query, repoPath))
        }.checked().body()

    suspend fun listRagSources(): List<RagSourceRecord> = client.get("$baseUrl/api/v1/rag/sources").body()

    @Serializable
    private data class RagIndexBody(val path: String, val name: String? = null)

    suspend fun indexRagPath(path: String, name: String? = null): RagSourceRecord =
        client.post("$baseUrl/api/v1/rag/index") {
            contentType(ContentType.Application.Json)
            setBody(RagIndexBody(path, name))
        }.checked().body()

    suspend fun deleteRagSource(id: String) {
        client.delete("$baseUrl/api/v1/rag/sources/$id").checked()
    }

    @Serializable
    private data class RagSearchBody(val query: String, @SerialName("top_k") val topK: Int = 6)

    suspend fun ragSearch(query: String, topK: Int = 6): RagSearchResponse =
        client.post("$baseUrl/api/v1/rag/search") {
            contentType(ContentType.Application.Json)
            setBody(RagSearchBody(query, topK))
        }.checked().body()

    @Serializable
    private data class WebSearchBody(val query: String, val limit: Int = 6)

    suspend fun webSearch(query: String, limit: Int = 6): WebSearchResponse =
        client.post("$baseUrl/api/v1/web/search") {
            contentType(ContentType.Application.Json)
            setBody(WebSearchBody(query, limit))
        }.checked().body()

    @Serializable
    private data class WebFetchBody(val url: String, @SerialName("allow_localhost") val allowLocalhost: Boolean = false)

    suspend fun webFetch(url: String): WebFetchResult =
        client.post("$baseUrl/api/v1/web/fetch") {
            contentType(ContentType.Application.Json)
            setBody(WebFetchBody(url, false))
        }.checked().body()

    suspend fun listMcpPresets(): List<McpPreset> = client.get("$baseUrl/api/v1/mcp/presets").checked().body()
    suspend fun listMcpServers(): List<McpServerRecord> = client.get("$baseUrl/api/v1/mcp/servers").checked().body()

    suspend fun saveMcpServer(server: McpServerRecord): McpServerRecord =
        client.post("$baseUrl/api/v1/mcp/servers") {
            contentType(ContentType.Application.Json)
            setBody(server)
        }.checked().body()

    suspend fun listMcpStatus(): List<McpServerStatus> = client.get("$baseUrl/api/v1/mcp/status").checked().body()

    suspend fun deleteMcpServer(id: String) {
        client.delete("$baseUrl/api/v1/mcp/servers/$id").checked()
    }

    suspend fun discoverMcpTools(serverId: String): List<McpDiscoveredTool> =
        client.post("$baseUrl/api/v1/mcp/servers/$serverId/discover") {
            timeout { requestTimeoutMillis = 115_000 }
        }.checked().body()

    @Serializable
    private data class McpCallBody(
        @SerialName("tool_name") val toolName: String,
        val arguments: kotlinx.serialization.json.JsonElement,
        @SerialName("confirmed_by_user") val confirmedByUser: Boolean,
    )

    suspend fun callMcpTool(
        serverId: String,
        toolName: String,
        arguments: kotlinx.serialization.json.JsonElement = kotlinx.serialization.json.JsonObject(emptyMap()),
        confirmedByUser: Boolean = false,
    ): McpCallResult = client.post("$baseUrl/api/v1/mcp/servers/$serverId/call") {
        contentType(ContentType.Application.Json)
        setBody(McpCallBody(toolName, arguments, confirmedByUser))
    }.checked().body()

    suspend fun listNativeBinaries(): List<NativeToolStatus> =
        client.get("$baseUrl/api/v1/tools/binaries").body()

    suspend fun installNativeBinary(id: String): NativeToolStatus =
        client.post("$baseUrl/api/v1/tools/binaries/$id/install").checked().body()

    suspend fun uninstallNativeBinary(id: String) {
        client.delete("$baseUrl/api/v1/tools/binaries/$id").checked()
    }

    suspend fun listSkills(): List<SkillSummary> =
        client.get("$baseUrl/api/v1/skills").body()

    suspend fun listKvSnapshots(): List<KvSnapshotRecord> = client.get("$baseUrl/api/v1/kv/snapshots").body()

    @Serializable
    private data class KvSaveBody(
        @SerialName("model_id") val modelId: String,
        @SerialName("chat_id") val chatId: String? = null,
        val name: String,
    )

    suspend fun saveKvSnapshot(modelId: String, chatId: String?, name: String): KvSnapshotRecord =
        client.post("$baseUrl/api/v1/kv/snapshots/save") {
            contentType(ContentType.Application.Json)
            setBody(KvSaveBody(modelId, chatId, name))
        }.checked().body()

    suspend fun restoreKvSnapshot(id: String) {
        client.post("$baseUrl/api/v1/kv/snapshots/$id/restore").checked()
    }

    suspend fun deleteKvSnapshot(id: String) {
        client.delete("$baseUrl/api/v1/kv/snapshots/$id").checked()
    }

    @Serializable
    private data class Recording(val audio_wav_b64: String)

    @Serializable
    private data class Transcript(@SerialName("clean_text") val clean: String)

    @Serializable
    data class VoiceDictionary(
        val packs: List<String>,
        val entries: List<String>,
        val catalog: Map<String, List<String>> = emptyMap(),
    )

    suspend fun voiceDictionary(): VoiceDictionary =
        client.get("$baseUrl/api/v1/voice/dictionary").checked().body()

    suspend fun saveVoiceDictionary(packs: List<String>, entries: List<String>) {
        client.put("$baseUrl/api/v1/voice/dictionary") {
            contentType(ContentType.Application.Json)
            setBody(VoiceDictionary(packs, entries))
        }.checked()
    }

    @Serializable
    data class VoicePack(
        val status: String,
        val lang: String,
        val installed: Boolean,
        @SerialName("downloaded_bytes") val downloaded: Long,
        @SerialName("total_bytes") val total: Long,
        @SerialName("speed_bps") val speed: Long,
    ) {
        val active get() = status == "warming" || status == "downloading"
    }

    suspend fun voicePack(lang: String): VoicePack =
        client.get("$baseUrl/api/v1/voice/status") { parameter("lang", lang) }.checked().body()

    suspend fun startVoice(lang: String, download: Boolean): VoicePack {
        val action = if (download) "download" else "prepare"
        return client.post("$baseUrl/api/v1/voice/$action") { parameter("lang", lang) }.checked().body()
    }

    suspend fun cancelVoice(lang: String) {
        client.post("$baseUrl/api/v1/voice/cancel") { parameter("lang", lang) }.checked()
    }

    suspend fun transcribe(wav: ByteArray, lang: String): String =
        client.post("$baseUrl/api/v1/voice/transcribe") {
            parameter("lang", lang)
            timeout { requestTimeoutMillis = 180_000 }
            contentType(ContentType.Application.Json)
            setBody(Recording(kotlin.io.encoding.Base64.encode(wav)))
        }.checked().body<Transcript>().clean

    // ---- Global search & chat attachments ----
    suspend fun search(query: String): List<HostSearchHit> =
        client.get("$baseUrl/api/v1/search") { parameter("q", query) }.checked().body()

    @Serializable
    private data class PullBody(val id: String, val name: String, val mime: String?, val urls: List<String>, val token: String?)

    /** The host fetches the file itself from the given addresses (phone LAN URLs or a relay URL). */
    suspend fun mediaPull(id: String, name: String, mime: String?, urls: List<String>, token: String?): HostMediaMeta =
        client.post("$baseUrl/api/v1/media/pull") {
            timeout { requestTimeoutMillis = 660_000 }
            contentType(ContentType.Application.Json)
            setBody(PullBody(id, name, mime, urls, token))
        }.checked().body()

    suspend fun mediaPut(id: String, name: String, mime: String?, bytes: ByteArray): HostMediaMeta =
        client.put("$baseUrl/api/v1/media/$id") {
            timeout { requestTimeoutMillis = 660_000 }
            parameter("name", name)
            mime?.let { parameter("mime", it) }
            contentType(ContentType.Application.OctetStream)
            setBody(bytes)
        }.checked().body()

    suspend fun relayTicket(): RelayTicket? =
        runCatching { client.post("$baseUrl/api/v1/media/relay").checked().body<RelayTicket>() }.getOrNull()

    /** Uploads to the user's Cloudflare relay. Returns the one-time download URL. */
    suspend fun uploadToRelay(ticket: RelayTicket, name: String, mime: String?, bytes: ByteArray): String {
        val response = client.post(ticket.uploadUrl) {
            timeout { requestTimeoutMillis = 660_000 }
            header("x-vetro-ticket", ticket.token)
            header("x-name", name)
            header("x-mime", mime ?: "application/octet-stream")
            contentType(ContentType.Application.OctetStream)
            setBody(bytes)
        }
        if (response.status.value >= 400) error("Relay: HTTP ${response.status.value}")
        return json.parseToJsonElement(response.bodyAsText()).jsonObject["url"]?.jsonPrimitive?.content
            ?: error("Relay: нет адреса загрузки")
    }

    suspend fun voiceStatus(): VoiceStatus = client.get("$baseUrl/api/v1/voice/status").body()

    @Serializable
    private data class VoiceInstallBody(val component: String)

    suspend fun installVoiceComponent(component: String) {
        client.post("$baseUrl/api/v1/voice/install") {
            timeout { requestTimeoutMillis = 300_000 }
            contentType(ContentType.Application.Json)
            setBody(VoiceInstallBody(component))
        }.checked()
    }

    @Serializable
    private data class VoiceSpeakBody(val text: String, val lang: String, @SerialName("play_locally") val playLocally: Boolean = true)

    suspend fun speakText(text: String, playLocally: Boolean = false, lang: String = "ru"): SpeakResponse =
        client.post("$baseUrl/api/v1/voice/speak") {
            contentType(ContentType.Application.Json)
            setBody(VoiceSpeakBody(text, lang, playLocally))
        }.checked().body()

    @Serializable
    private data class CompletePairingBody(
        @SerialName("one_time_token") val oneTimeToken: String,
        @SerialName("app_name") val appName: String,
        @SerialName("device_name") val deviceName: String,
        @SerialName("public_key_b64") val publicKeyB64: String,
        val scopes: List<String> = listOf("inference:chat", "models:read"),
    )

    suspend fun completePairing(
        oneTimeToken: String,
        appName: String = "Vetro Mind",
        deviceName: String,
        publicKeyB64: String,
    ): PairedClientRecord = client.post("$baseUrl/api/v1/pairing/complete") {
        contentType(ContentType.Application.Json)
        timeout { requestTimeoutMillis = 8_000 }
        setBody(CompletePairingBody(oneTimeToken, appName, deviceName, publicKeyB64))
    }.checked().body()

    // ---- Stage 7: Budgets & Deferred Timers ----

    suspend fun listBudgets(): List<BudgetSummary> =
        client.get("$baseUrl/api/v1/budgets").checked().body()

    suspend fun getBudget(keyId: String): BudgetSummary =
        client.get("$baseUrl/api/v1/budgets/$keyId").checked().body()

    suspend fun saveBudget(keyId: String, input: BudgetConfigInput): BudgetSummary =
        client.put("$baseUrl/api/v1/budgets/$keyId") {
            contentType(ContentType.Application.Json)
            setBody(input)
        }.checked().body()

    @Serializable
    private data class SetModelPriceBody(
        @SerialName("model_id") val modelId: String,
        @SerialName("prompt_per_million_micros") val promptPerMillionMicros: Long,
        @SerialName("completion_per_million_micros") val completionPerMillionMicros: Long,
        val currency: String = "USD",
    )

    suspend fun setModelPrice(
        keyId: String,
        modelId: String,
        promptPerMillionMicros: Long,
        completionPerMillionMicros: Long,
        currency: String = "USD",
    ): ModelPrice = client.put("$baseUrl/api/v1/budgets/$keyId/prices") {
        contentType(ContentType.Application.Json)
        setBody(SetModelPriceBody(modelId, promptPerMillionMicros, completionPerMillionMicros, currency))
    }.checked().body()

    suspend fun listBudgetLedger(keyId: String): List<BudgetLedgerEntry> =
        client.get("$baseUrl/api/v1/budgets/$keyId/ledger").checked().body()

    suspend fun listTimers(chatId: String? = null, status: String? = null): TimersResponse =
        client.get("$baseUrl/api/v1/timers") {
            if (!chatId.isNullOrBlank()) parameter("chat_id", chatId)
            if (!status.isNullOrBlank()) parameter("status", status)
        }.checked().body()

    suspend fun createTimer(req: CreateTimerRequest): ScheduledTimer =
        client.post("$baseUrl/api/v1/timers") {
            contentType(ContentType.Application.Json)
            setBody(req)
        }.checked().body()

    suspend fun cancelTimer(timerId: String) {
        client.delete("$baseUrl/api/v1/timers/$timerId").checked()
    }

    suspend fun runOverdueTimer(timerId: String) {
        client.post("$baseUrl/api/v1/timers/$timerId/run").checked()
    }

    // ---- Stage 8: Protected Mode & Phone HITL Trust ----

    suspend fun trustStatus(): TrustStatus =
        client.get("$baseUrl/api/v1/trust/status").checked().body()

    suspend fun listTrustDevices(): List<TrustDeviceRecord> =
        client.get("$baseUrl/api/v1/trust/devices").checked().body()

    suspend fun createTrustEnrollmentCode(): TrustEnrollmentCode =
        client.post("$baseUrl/api/v1/trust/enrollment-code").checked().body()

    suspend fun requestTrustAttestationChallenge(): TrustAttestationChallenge =
        client.post("$baseUrl/api/v1/trust/attestation-challenge").checked().body()

    suspend fun registerTrustDevice(req: RegisterTrustDeviceRequest): TrustDeviceRecord =
        client.post("$baseUrl/api/v1/trust/devices") {
            contentType(ContentType.Application.Json)
            setBody(req)
        }.checked().body()

    suspend fun revokeTrustDevice(
        deviceId: String,
        confirmLocalHost: Boolean = false,
        signedEnvelopeB64: String? = null,
    ) {
        client.delete("$baseUrl/api/v1/trust/devices/$deviceId") {
            if (confirmLocalHost) parameter("confirm_local_host", "true")
            if (!signedEnvelopeB64.isNullOrBlank()) parameter("signed_envelope_b64", signedEnvelopeB64)
        }.checked()
    }

    @Serializable
    private data class DisableTrustBody(
        @SerialName("confirm_host_disable") val confirmHostDisable: Boolean = true,
    )

    suspend fun disableTrustProtectedMode() {
        client.post("$baseUrl/api/v1/trust/disable") {
            contentType(ContentType.Application.Json)
            setBody(DisableTrustBody(true))
        }.checked()
    }

    // ---- Stage 9: Workspaces, Byte-Splice, Optimistic Forks & Portable Transfers ----

    suspend fun listWorkspaceBranches(): List<WorkspaceBranchMeta> =
        client.get("$baseUrl/api/v1/workspaces/branches").checked().body()

    suspend fun discardWorkspaceBranch(branchId: String) {
        client.delete("$baseUrl/api/v1/workspaces/branches/$branchId").checked()
    }

    suspend fun projectFileMap(projectId: String): WorkspaceFileMap =
        client.get("$baseUrl/api/v1/workspaces/projects/$projectId/file-map").checked().body()

    suspend fun listOptimisticForks(taskId: String? = null): List<OptimisticForkRecord> =
        client.get("$baseUrl/api/v1/workspaces/forks") {
            if (!taskId.isNullOrBlank()) parameter("task_id", taskId)
        }.checked().body()

    @Serializable
    private data class DiscardForkBody(
        @SerialName("switch_to_option") val switchToOption: String? = null,
    )

    suspend fun discardOptimisticFork(questionId: String, switchToOption: String? = null): OptimisticForkRecord =
        client.post("$baseUrl/api/v1/workspaces/forks/$questionId/discard") {
            contentType(ContentType.Application.Json)
            setBody(DiscardForkBody(switchToOption))
        }.checked().body()

    // ---- Stage 10: Auto-KV Cartridges & Context Virtualization ----

    suspend fun projectKvStats(projectId: String): ProjectKvCartridgeStats =
        client.get("$baseUrl/api/v1/inference/kv-cartridges/$projectId").checked().body()

    suspend fun clearProjectKvCartridges(projectId: String) {
        client.delete("$baseUrl/api/v1/inference/kv-cartridges/$projectId").checked()
    }

    // ---- Stage 11: Local Deterministic Mini-Apps ----

    suspend fun listMiniApps(projectId: String? = null): List<PublishedMiniAppSummary> =
        client.get("$baseUrl/api/v1/apps") {
            if (!projectId.isNullOrBlank()) parameter("project_id", projectId)
        }.checked().body()

    @Serializable
    private data class RunMiniAppBody(
        @SerialName("input_text") val inputText: String,
    )

    suspend fun runMiniApp(appId: String, inputText: String): MiniAppRunOutput =
        client.post("$baseUrl/api/v1/apps/$appId/run") {
            contentType(ContentType.Application.Json)
            setBody(RunMiniAppBody(inputText))
        }.checked().body()

    suspend fun deleteMiniApp(appId: String) {
        client.delete("$baseUrl/api/v1/apps/$appId").checked()
    }
}
