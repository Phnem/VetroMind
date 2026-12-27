package ai.vetro.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement

@Serializable
data class HostHealth(
    val status: String = "unknown",
    val service: String,
    val pid: Long? = null,
    val version: String = "0.1.0",
    @SerialName("running_models") val runningModels: Int = 0,
)

@Serializable
data class CpuInfo(
    val brand: String = "",
    @SerialName("physical_cores") val physicalCores: Int = 1,
    @SerialName("logical_cores") val logicalCores: Int = 1,
    @SerialName("usage_percent") val usagePercent: Float = 0f,
)

@Serializable
data class GpuInfo(
    val index: Int = 0,
    val name: String = "",
    val vendor: String = "unknown",
    @SerialName("vram_total_mb") val vramTotalMb: Long = 0,
    @SerialName("vram_used_mb") val vramUsedMb: Long = 0,
    @SerialName("vram_free_mb") val vramFreeMb: Long = 0,
    @SerialName("temperature_c") val temperatureC: Float? = null,
    @SerialName("utilization_percent") val utilizationPercent: Float? = null,
    @SerialName("driver_version") val driverVersion: String? = null,
    val accelerators: List<String> = emptyList(),
)

@Serializable
data class DiskInfo(
    @SerialName("mount_point") val mountPoint: String = "",
    @SerialName("total_bytes") val totalBytes: Long = 0,
    @SerialName("available_bytes") val availableBytes: Long = 0,
)

@Serializable
data class HardwareSnapshot(
    val os: String = "",
    val arch: String = "",
    val cpu: CpuInfo = CpuInfo(),
    @SerialName("ram_total_mb") val ramTotalMb: Long = 0,
    @SerialName("ram_used_mb") val ramUsedMb: Long = 0,
    @SerialName("ram_available_mb") val ramAvailableMb: Long = 0,
    val gpus: List<GpuInfo> = emptyList(),
    val storage: DiskInfo = DiskInfo(),
    @SerialName("available_accelerators") val availableAccelerators: List<String> = emptyList(),
    @SerialName("sampled_at_ms") val sampledAtMs: Long = 0,
)

@Serializable
data class BackendStatus(
    val id: String,
    @SerialName("display_name") val displayName: String,
    val available: Boolean,
    val version: String? = null,
    @SerialName("binary_path") val binaryPath: String? = null,
    val capabilities: List<String> = emptyList(),
)

@Serializable
data class AppSettings(
    @SerialName("device_role") val deviceRole: String = "unset",
    @SerialName("dark_theme") val darkTheme: Boolean = true,
    val profile: String = "balanced",
    @SerialName("do_not_disturb") val doNotDisturb: Boolean = false,
    @SerialName("vram_limit_percent") val vramLimitPercent: Int = 85,
    @SerialName("models_dir") val modelsDir: String = "",
    @SerialName("allow_large_auto_downloads") val allowLargeAutoDownloads: Boolean = false,
    @SerialName("auto_unload_minutes") val autoUnloadMinutes: Int = 15,
    @SerialName("auto_start_host") val autoStartHost: Boolean = false,
    @SerialName("lan_remote_enabled") val lanRemoteEnabled: Boolean = false,
    @SerialName("cloud_relay_enabled") val cloudRelayEnabled: Boolean = false,
    @SerialName("cloud_relay_url") val cloudRelayUrl: String = "",
    @SerialName("cloud_default_time_limit_minutes") val cloudDefaultTimeLimitMinutes: Int = 120,
    @SerialName("cloud_idle_shutdown_minutes") val cloudIdleShutdownMinutes: Int = 3,
    @SerialName("cloud_warning_before_limit_minutes") val cloudWarningBeforeLimitMinutes: Int = 3,
    @SerialName("preferred_engine") val preferredEngine: String = "auto",
    @SerialName("preferred_accelerator") val preferredAccelerator: String = "auto",
    @SerialName("manual_gpu_layers") val manualGpuLayers: Int? = null,
    @SerialName("manual_context_length") val manualContextLength: Int? = null,
    @SerialName("manual_threads") val manualThreads: Int? = null,
    @SerialName("manual_batch_size") val manualBatchSize: Int? = null,
    @SerialName("kv_cache_quant") val kvCacheQuant: String = "f16",
    @SerialName("download_parallel_connections") val downloadParallelConnections: Int = 6,
    @SerialName("download_speed_limit_kbps") val downloadSpeedLimitKbps: Long? = null,
    @SerialName("auto_update_engines") val autoUpdateEngines: Boolean = true,
    @SerialName("auto_update_models_require_confirm") val autoUpdateModelsRequireConfirm: Boolean = true,
    @SerialName("module_graft_enabled") val moduleGraftEnabled: Boolean = true,
    @SerialName("module_rag_enabled") val moduleRagEnabled: Boolean = true,
    @SerialName("module_web_search_enabled") val moduleWebSearchEnabled: Boolean = false,
    @SerialName("searxng_url") val searxngUrl: String = "",
    @SerialName("module_mcp_enabled") val moduleMcpEnabled: Boolean = true,
    @SerialName("module_kv_cache_enabled") val moduleKvCacheEnabled: Boolean = true,
    @SerialName("module_voice_enabled") val moduleVoiceEnabled: Boolean = false,
    @SerialName("engine_variant") val engineVariant: String = "auto",
    @SerialName("auto_compact_enabled") val autoCompactEnabled: Boolean = true,
    @SerialName("agent_forget_enabled") val agentForgetEnabled: Boolean = true,
    @SerialName("agent_forget_excluded_models") val agentForgetExcludedModels: List<String> = emptyList(),
    @SerialName("auto_compact_percent") val autoCompactPercent: Int = 80,
)

@Serializable
data class CloudflareStatus(
    val connected: Boolean = false,
    val url: String = "",
    @SerialName("has_api_token") val hasApiToken: Boolean = false,
    @SerialName("account_id") val accountId: String = "",
)

@Serializable
data class RemoteRouteStatus(val ok: Boolean = false, val detail: String = "")

/** What the host reports about its three ways in: the local network, iroh P2P and the user's Cloudflare relay. */
@Serializable
data class RemoteStatus(
    val ready: Boolean = false,
    val lan: RemoteRouteStatus = RemoteRouteStatus(),
    val iroh: RemoteRouteStatus = RemoteRouteStatus(),
    val cloudflare: RemoteRouteStatus = RemoteRouteStatus(),
    @SerialName("iroh_endpoint_id") val irohEndpointId: String? = null,
    @SerialName("cloudflare_url") val cloudflareUrl: String? = null,
    @SerialName("cloudflare_oauth_available") val cloudflareOauthAvailable: Boolean = false,
)

@Serializable
data class SecretStatus(
    val key: String,
    val configured: Boolean,
    val backend: String,
)

@Serializable
data class CloudOfferRecommendation(
    val samples: Int = 0,
    @SerialName("median_tps") val medianTps: Double? = null,
    @SerialName("usd_per_million") val usdPerMillion: Double? = null,
    @SerialName("disk_hour_usd") val diskHourUsd: Double = 0.0,
    @SerialName("quote_id") val quoteId: String? = null,
    @SerialName("offer_id") val offerId: Long? = null,
    @SerialName("disk_gb") val diskGb: Long = 0,
    @SerialName("download_rate") val downloadRate: Double = 0.0,
    @SerialName("upload_rate") val uploadRate: Double = 0.0,
    val dlperf: Double = 0.0,
    val expires: Long = 0,
    val tier: String,
    val title: String,
    @SerialName("gpu_name") val gpuName: String,
    @SerialName("gpu_count") val gpuCount: Int = 1,
    @SerialName("vram_total_gb") val vramTotalGb: Int = 24,
    @SerialName("hourly_rate_usd") val hourlyRateUsd: Double = 0.0,
    @SerialName("estimated_session_usd") val estimatedSessionUsd: Double = 0.0,
    @SerialName("estimated_tps_range") val estimatedTpsRange: String = "",
    val confidence: String = "medium",
    @SerialName("rental_type") val rentalType: String = "on_demand",
    val notes: String = "",
)

@Serializable
data class HardwareAdvice(
    val compatibility: String,
    @SerialName("badge_label") val badgeLabel: String,
    val summary: String,
    @SerialName("recommended_engine") val recommendedEngine: String,
    @SerialName("recommended_accelerator") val recommendedAccelerator: String,
    @SerialName("recommended_quantization") val recommendedQuantization: String,
    @SerialName("recommended_gpu_layers") val recommendedGpuLayers: Int,
    @SerialName("recommended_context") val recommendedContext: Int,
    @SerialName("recommended_threads") val recommendedThreads: Int,
    @SerialName("weights_mb") val weightsMb: Long,
    @SerialName("kv_cache_mb") val kvCacheMb: Long,
    @SerialName("runtime_overhead_mb") val runtimeOverheadMb: Long,
    @SerialName("total_required_mb") val totalRequiredMb: Long,
    @SerialName("available_vram_budget_mb") val availableVramBudgetMb: Long,
    @SerialName("available_ram_budget_mb") val availableRamBudgetMb: Long,
    @SerialName("estimated_tps_range") val estimatedTpsRange: String,
    val confidence: String,
    @SerialName("disk_space_ok") val diskSpaceOk: Boolean,
    @SerialName("cloud_recommended") val cloudRecommended: Boolean,
    @SerialName("cloud_tiers") val cloudTiers: List<CloudOfferRecommendation> = emptyList(),
)

@Serializable
data class HfModelSummary(
    @SerialName("repo_id") val repoId: String,
    val author: String,
    val name: String,
    val task: String,
    val downloads: Long = 0,
    val likes: Long = 0,
    val gated: Boolean = false,
    val tags: List<String> = emptyList(),
    @SerialName("estimated_params_b") val estimatedParamsB: Float? = null,
    @SerialName("active_params_b") val activeParamsB: Float? = null,
    val quantizations: List<String> = emptyList(),
    val advice: HardwareAdvice,
)

@Serializable
data class HfModelFile(
    val filename: String,
    @SerialName("size_bytes") val sizeBytes: Long,
    val sha256: String? = null,
    val quantization: String? = null,
    @SerialName("download_url") val downloadUrl: String,
    /** model | mmproj | mtp | dflash | shard */
    val kind: String = "model",
    @SerialName("params_b") val paramsB: Float? = null,
    @SerialName("active_params_b") val activeParamsB: Float? = null,
    val advice: HardwareAdvice,
    /** The version the host advises to take. */
    val recommended: Boolean = false,
    /** Files the host fetches together with this one. */
    val companions: List<String> = emptyList(),
)

@Serializable
data class HfModelDetail(
    @SerialName("repo_id") val repoId: String,
    val task: String,
    val gated: Boolean = false,
    val license: String? = null,
    val downloads: Long = 0,
    val likes: Long = 0,
    val tags: List<String> = emptyList(),
    @SerialName("params_b") val paramsB: Float? = null,
    @SerialName("active_params_b") val activeParamsB: Float? = null,
    val files: List<HfModelFile> = emptyList(),
)

@Serializable
data class ModelRecord(
    val id: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("hf_repo_id") val hfRepoId: String? = null,
    @SerialName("hf_revision") val hfRevision: String? = null,
    val task: String,
    val format: String,
    val architecture: String? = null,
    val quantization: String? = null,
    @SerialName("params_billion") val paramsBillion: Float? = null,
    @SerialName("context_length") val contextLength: Int? = null,
    @SerialName("size_bytes") val sizeBytes: Long,
    val sha256: String,
    @SerialName("local_path") val localPath: String,
    val verified: Boolean,
    val source: String,
    val license: String? = null,
    val description: String? = null,
    @SerialName("engine_hint") val engineHint: String,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
)

@Serializable
data class InferenceQueue(
    val jobs: List<InferenceJob>,
    val serial: Boolean,
    @SerialName("memory_pressure") val memoryPressure: Boolean,
)

@Serializable
data class InferenceJob(
    val id: String,
    @SerialName("model_id") val modelId: String,
    val source: String,
    val status: String,
    @SerialName("response_bytes") val responseBytes: Long,
)

@Serializable
data class RunningModelInfo(
    @SerialName("model_id") val modelId: String,
    @SerialName("model_name") val modelName: String,
    val backend: String,
    val port: Int,
    @SerialName("endpoint_url") val endpointUrl: String,
    val status: String,
    @SerialName("gpu_layers") val gpuLayers: Int,
    @SerialName("context_length") val contextLength: Int,
)

@Serializable
data class StorageSummary(
    @SerialName("total_unique_blob_bytes") val totalUniqueBlobBytes: Long = 0,
    @SerialName("logical_model_bytes") val logicalModelBytes: Long = 0,
    @SerialName("deduplicated_saved_bytes") val deduplicatedSavedBytes: Long = 0,
    @SerialName("model_count") val modelCount: Int = 0,
    @SerialName("unique_blob_count") val uniqueBlobCount: Int = 0,
)

@Serializable
data class DownloadRecord(
    val id: String,
    @SerialName("model_name") val modelName: String,
    @SerialName("hf_repo_id") val hfRepoId: String,
    val filename: String,
    val url: String,
    @SerialName("total_bytes") val totalBytes: Long = 0,
    @SerialName("downloaded_bytes") val downloadedBytes: Long = 0,
    @SerialName("speed_bps") val speedBps: Long = 0,
    val status: String,
    @SerialName("error_message") val errorMessage: String? = null,
)

@Serializable
data class ChatSession(
    val pinned: Boolean = false,
    val id: String,
    val title: String,
    @SerialName("model_id") val modelId: String? = null,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
    @SerialName("project_id") val projectId: String? = null,
    val branches: List<HistoryBranch> = emptyList(),
)

@Serializable
data class HistoryBranch(val id: String, val parent: String? = null, val title: String)

@Serializable
data class ChatProject(
    val id: String,
    val name: String,
    val path: String,
    val branch: String? = null,
    val available: Boolean = true,
)

@Serializable
data class ChatMessageRecord(
    val id: String,
    @SerialName("chat_id") val chatId: String,
    val role: String,
    val content: String,
    @SerialName("model_id") val modelId: String? = null,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("branch_index") val branchIndex: Int = 1,
    @SerialName("branch_count") val branchCount: Int = 1,
)

// ---- Vetro Pipelines (док. 05, раздел 5) ----

@Serializable
data class PortSpec(
    val id: String,
    val name: String,
    @SerialName("data_type") val dataType: String = "text",
    val required: Boolean = false,
)

@Serializable
data class PipelineNode(
    val id: String,
    val kind: String = "model",
    val title: String,
    @SerialName("model_id") val modelId: String? = null,
    @SerialName("model_name") val modelName: String? = null,
    @SerialName("task_prompt") val taskPrompt: String = "",
    val x: Float = 120f,
    val y: Float = 120f,
    val inputs: List<PortSpec> = emptyList(),
    val outputs: List<PortSpec> = emptyList(),
    val params: Map<String, JsonElement> = emptyMap(),
)

@Serializable
data class PipelineEdge(
    val id: String,
    @SerialName("from_node") val fromNode: String,
    @SerialName("from_port") val fromPort: String,
    @SerialName("to_node") val toNode: String,
    @SerialName("to_port") val toPort: String,
    val selector: String = "final_text",
)

@Serializable
data class PipelineGraph(
    @SerialName("schema_version") val schemaVersion: Int = 1,
    val id: String,
    val name: String,
    val description: String = "",
    val nodes: List<PipelineNode> = emptyList(),
    val edges: List<PipelineEdge> = emptyList(),
)

/** The model of a pipeline's chat is this prefix and the pipeline's id. The host runs the pipeline for it. */
const val PIPELINE_ROUTE = "pipeline:"

@Serializable
data class PipelineRecord(
    val id: String,
    val name: String,
    val description: String = "",
    @SerialName("graph_json") val graphJson: String,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
)

@Serializable
data class ValidationIssue(
    val severity: String,
    @SerialName("node_id") val nodeId: String? = null,
    @SerialName("edge_id") val edgeId: String? = null,
    val message: String,
)

@Serializable
data class CompiledExecutionPlan(
    val valid: Boolean,
    @SerialName("topological_order") val topologicalOrder: List<String> = emptyList(),
    val issues: List<ValidationIssue> = emptyList(),
)

@Serializable
data class NodeExecutionResult(
    @SerialName("node_id") val nodeId: String,
    val status: String,
    val outputs: Map<String, String> = emptyMap(),
    @SerialName("duration_ms") val durationMs: Long = 0,
    val error: String? = null,
)

@Serializable
data class PipelineRunReport(
    @SerialName("pipeline_id") val pipelineId: String,
    @SerialName("run_id") val runId: String,
    val status: String,
    @SerialName("node_results") val nodeResults: List<NodeExecutionResult> = emptyList(),
    @SerialName("total_duration_ms") val totalDurationMs: Long = 0,
)

// ---- Cloud GPU, Pairing & Updates ----

internal val RunningModelInfo.isRemoteGpu: Boolean get() = backend in listOf("vast_ai","runpod","tpu","colab")

internal fun cloudName(provider: String): String = when (provider) {
    "tpu" -> "Google Cloud TPU"
    "colab" -> "Google Colab"
    "runpod" -> "Runpod"
    "vast_ai", "vast" -> "Vast.ai"
    else -> "Cloud GPU"
}

internal val CloudSessionRecord.chatModelId: String
    get() = if (provider in listOf("tpu", "runpod", "colab")) "$provider:$id" else "vast:$id"

@Serializable
data class CloudOffersResponse(
    val minutes: Int,
    val model: String,
    val provider: String,
    @SerialName("live_api_connected") val liveApiConnected: Boolean = false,
    @SerialName("balance_usd") val balanceUsd: Double? = null,
    val offers: List<CloudOfferRecommendation> = emptyList(),
)

@Serializable
data class TpuBenchmark(
    val id: String? = null, val expires: Long, val hardware: String, val model: String,
    val node: String, val tps: Double, val cost: Double, val gpu: Double, val hourly: Double,
)

@Serializable
data class CloudSessionRecord(
    @SerialName("external_instance_id") val externalId: String? = null,
    val id: String,
    val provider: String,
    @SerialName("model_id") val modelId: String,
    @SerialName("gpu_name") val gpuName: String,
    @SerialName("hourly_rate_usd") val hourlyRateUsd: Double,
    @SerialName("time_limit_minutes") val timeLimitMinutes: Int,
    @SerialName("idle_timeout_minutes") val idleTimeoutMinutes: Int = 3,
    val status: String,
    @SerialName("started_at_ms") val startedAtMs: Long = 0,
    @SerialName("expires_at_ms") val expiresAtMs: Long = 0,
)

@Serializable
data class CloudSessionAlert(
    @SerialName("session_id") val sessionId: String,
    @SerialName("minutes_remaining") val minutesRemaining: Long = 0,
    @SerialName("warning_3m_active") val warning3mActive: Boolean = false,
    @SerialName("idle_seconds") val idleSeconds: Long = 0,
    @SerialName("idle_shutdown_in_seconds") val idleShutdownInSeconds: Long = 180,
)

@Serializable
data class CloudSessionStats(
    val samples: Int,
    @SerialName("median_tps") val medianTps: Double? = null,
    @SerialName("estimated_spend_usd") val estimatedSpendUsd: Double,
)

@Serializable
data class CloudSessionsResponse(
    val sessions: List<CloudSessionRecord> = emptyList(),
    val alerts: List<CloudSessionAlert> = emptyList(),
    val stats: Map<String, CloudSessionStats> = emptyMap(),
)

@Serializable
data class PairingQrPayload(
    @SerialName("protocol_version") val protocolVersion: Int = 1,
    @SerialName("host_id") val hostId: String,
    @SerialName("host_name") val hostName: String,
    @SerialName("lan_url") val lanUrl: String,
    @SerialName("relay_url") val relayUrl: String? = null,
    @SerialName("host_pubkey_fingerprint") val hostPubkeyFingerprint: String,
    @SerialName("one_time_token") val oneTimeToken: String,
    @SerialName("expires_at_ms") val expiresAtMs: Long = 0,
    @SerialName("qr_uri") val qrUri: String,
)

@Serializable
data class PairedClientRecord(
    val id: String,
    @SerialName("app_name") val appName: String,
    @SerialName("device_name") val deviceName: String,
    val scopes: List<String> = emptyList(),
    val revoked: Boolean = false,
    /** Returned once, by the pairing call only. */
    @SerialName("access_token") val accessToken: String? = null,
)

/** A book a Vetro Collection phone asked this PC to narrate. */
@Serializable
data class VcaJob(
    val id: String,
    val title: String,
    val stage: String,
    val error: String? = null,
    val model: String? = null,
    val device: String? = null,
    @SerialName("total_chars") val totalChars: Long = 0,
    @SerialName("done_chars") val doneChars: Long = 0,
    @SerialName("download_done") val downloadDone: Long = 0,
    @SerialName("download_total") val downloadTotal: Long = 0,
    @SerialName("eta_seconds") val etaSeconds: Long? = null,
    val chapters: List<VcaChapter> = emptyList(),
)

@Serializable
data class VcaChapter(val title: String = "", val bytes: Long = 0)

@Serializable
data class NetworkDiagnosticItem(
    val route: String,
    val label: String,
    val status: String,
    val detail: String,
)

@Serializable
data class NetworkDiagnosticsReport(
    @SerialName("active_route") val activeRoute: String,
    @SerialName("e2ee_enabled") val e2eeEnabled: Boolean = true,
    val items: List<NetworkDiagnosticItem> = emptyList(),
)

@Serializable
data class ComponentUpdateStatus(
    val id: String,
    val kind: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("current_version") val currentVersion: String,
    val policy: String,
    val state: JsonElement,
)

// ---- Stage 5 TPU Discovery & Google Colab BYO Provider ----

@Serializable
data class TpuNodeItem(
    val node: String,
    @SerialName("accelerator_type") val acceleratorType: String = "unknown",
    val state: String = "UNKNOWN",
    val health: String = "UNKNOWN",
    @SerialName("api_version") val apiVersion: String = "",
    val ip: String = "",
    val ready: Boolean = false,
)

@Serializable
data class TpuNodesResponse(
    val project: String,
    val zone: String,
    val nodes: List<TpuNodeItem> = emptyList(),
)

@Serializable
data class ColabTransportInfo(
    val os: String = "",
    val transport: String = "direct_rust_api",
    @SerialName("cli_detected") val cliDetected: Boolean = false,
    @SerialName("wsl2_available") val wsl2Available: Boolean = false,
    @SerialName("connect_timeout_secs") val connectTimeoutSecs: Int = 60,
    @SerialName("slot_poll_interval_secs") val slotPollIntervalSecs: Int = 30,
    val warnings: List<String> = emptyList(),
)

@Serializable
data class ColabRecommendation(
    val tier: String,
    @SerialName("gpu_name") val gpuName: String,
    @SerialName("vram_gb") val vramGb: Int = 16,
    @SerialName("estimated_units_per_hour") val estimatedUnitsPerHour: Double = 1.9,
    val reason: String = "",
    @SerialName("scarce_slot_polling") val scarceSlotPolling: Boolean = false,
)

@Serializable
data class ColabStatusReport(
    @SerialName("oauth_configured") val oauthConfigured: Boolean = false,
    val transport: ColabTransportInfo = ColabTransportInfo(),
    @SerialName("compute_units_balance") val computeUnitsBalance: Double? = null,
    @SerialName("subscription_tier") val subscriptionTier: String? = null,
    @SerialName("active_runtimes") val activeRuntimes: Int = 0,
    @SerialName("zero_active_verified") val zeroActiveVerified: Boolean = true,
    @SerialName("last_poll_at_ms") val lastPollAtMs: Long = 0,
    @SerialName("watchdog_notes") val watchdogNotes: List<String> = emptyList(),
)

@Serializable
data class ColabOAuthStartResponse(
    @SerialName("auth_url") val authUrl: String,
    val state: String,
    @SerialName("redirect_uri") val redirectUri: String,
    val instructions: String,
)

// ---- Native Modules & Skills ----

@Serializable
data class GraftStatus(
    @SerialName("cli_available") val cliAvailable: Boolean = false,
    @SerialName("cli_path") val cliPath: String? = null,
    @SerialName("repo_root") val repoRoot: String? = null,
    @SerialName("graft_dir_present") val graftDirPresent: Boolean = false,
    @SerialName("card_count") val cardCount: Int = 0,
    @SerialName("has_wiring_graph") val hasWiringGraph: Boolean = false,
)

@Serializable
data class GraftMatch(
    @SerialName("card_path") val cardPath: String,
    @SerialName("line_number") val lineNumber: Int,
    val excerpt: String,
)

@Serializable
data class GraftQueryResult(
    val query: String,
    val mode: String,
    val matches: List<GraftMatch> = emptyList(),
)

@Serializable
data class RagSourceRecord(
    val id: String,
    val path: String,
    val name: String,
    @SerialName("file_count") val fileCount: Int = 0,
    @SerialName("chunk_count") val chunkCount: Int = 0,
    @SerialName("indexed_at_ms") val indexedAtMs: Long = 0,
)

@Serializable
data class RagSearchHit(
    @SerialName("chunk_id") val chunkId: String,
    @SerialName("source_id") val sourceId: String,
    @SerialName("file_path") val filePath: String,
    @SerialName("start_line") val startLine: Int,
    @SerialName("end_line") val endLine: Int,
    val snippet: String,
    @SerialName("lexical_score") val lexicalScore: Float = 0f,
    @SerialName("vector_score") val vectorScore: Float = 0f,
    @SerialName("rerank_score") val rerankScore: Float = 0f,
)

@Serializable
data class RagSearchResponse(
    val query: String,
    @SerialName("reranker_mode") val rerankerMode: String = "",
    @SerialName("total_chunks_searched") val totalChunksSearched: Int = 0,
    val hits: List<RagSearchHit> = emptyList(),
)

@Serializable
data class WebSearchItem(
    val title: String,
    val url: String,
    val snippet: String,
    val source: String = "",
)

@Serializable
data class WebSearchResponse(
    val query: String,
    val engine: String = "",
    @SerialName("fetched_at_ms") val fetchedAtMs: Long = 0,
    val disclosure: String = "",
    val results: List<WebSearchItem> = emptyList(),
)

@Serializable
data class WebFetchResult(
    val url: String,
    val title: String,
    val text: String,
    val truncated: Boolean = false,
    @SerialName("fetched_at_ms") val fetchedAtMs: Long = 0,
)

@Serializable
data class McpPreset(
    val id: String,
    val name: String,
    val description: String,
    val transport: String,
    val command: String,
    val args: List<String> = emptyList(),
    @SerialName("lazy_runtime") val lazyRuntime: String = "",
)

@Serializable
data class McpServerRecord(
    val id: String = "",
    val name: String,
    val description: String = "",
    val transport: String = "stdio",
    val command: String = "",
    val args: List<String> = emptyList(),
    val url: String? = null,
    val enabled: Boolean = true,
    @SerialName("require_confirm_dangerous") val requireConfirmDangerous: Boolean = true,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    /** Secret values come back from the host masked; sending the mask back keeps the stored value. */
    val env: Map<String, String> = emptyMap(),
    val headers: Map<String, String> = emptyMap(),
)

/** What the host knows about a server: "active", "stopped" or "error", and the weight of its tools. */
@Serializable
data class McpServerStatus(
    val id: String,
    val state: String,
    val error: String? = null,
    val tools: Int? = null,
    val tokens: Int? = null,
)

@Serializable
data class McpDiscoveredTool(
    val name: String,
    val description: String = "",
    @SerialName("input_schema") val inputSchema: JsonElement? = null,
    val dangerous: Boolean = false,
    @SerialName("danger_reason") val dangerReason: String? = null,
)

@Serializable
data class McpCallResult(
    @SerialName("server_id") val serverId: String,
    @SerialName("tool_name") val toolName: String,
    @SerialName("is_error") val isError: Boolean = false,
    val content: JsonElement? = null,
    @SerialName("duration_ms") val durationMs: Long = 0,
)

@Serializable
data class NativeToolStatus(
    val id: String,
    val name: String,
    val version: String,
    val license: String = "",
    val description: String = "",
    @SerialName("size_hint") val sizeHint: String = "",
    val supported: Boolean = true,
    val installed: Boolean = false,
    val source: String = "none",
    @SerialName("binary_path") val binaryPath: String? = null,
)

@Serializable
data class SkillSummary(
    val id: String,
    val name: String,
    val description: String = "",
    val source: String = "builtin_role",
    val path: String? = null,
)

@Serializable
data class KvSnapshotRecord(
    val id: String,
    val name: String,
    @SerialName("model_id") val modelId: String,
    @SerialName("chat_id") val chatId: String? = null,
    val filename: String,
    @SerialName("token_count") val tokenCount: Long = 0,
    @SerialName("size_bytes") val sizeBytes: Long = 0,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
)

@Serializable
data class VoiceStatus(
    @SerialName("asr_ready") val asrReady: Boolean = false,
    @SerialName("asr_engine") val asrEngine: String = "not_installed",
    @SerialName("tts_ready") val ttsReady: Boolean = false,
    @SerialName("tts_engine") val ttsEngine: String = "not_installed",
    @SerialName("uv_available") val uvAvailable: Boolean = false,
    @SerialName("lazy_install_dir") val lazyInstallDir: String = "",
    @SerialName("colab_t4_hint") val colabT4Hint: String = "",
)

@Serializable
data class SpeakResponse(
    val engine: String,
    @SerialName("audio_wav_b64") val audioWavB64: String? = null,
    @SerialName("spoken_locally") val spokenLocally: Boolean = false,
    @SerialName("duration_ms") val durationMs: Long = 0,
)

@Serializable
data class HostSearchHit(
    /** "chat" | "message" | "file" */
    val kind: String,
    @SerialName("chat_id") val chatId: String,
    @SerialName("chat_title") val chatTitle: String,
    @SerialName("message_id") val messageId: String? = null,
    val title: String,
    val snippet: String = "",
)

@Serializable
data class HostMediaMeta(
    val id: String,
    val name: String,
    val mime: String = "",
    val size: Long = 0,
    val source: String = "",
)

@Serializable
data class RelayTicket(
    @SerialName("upload_url") val uploadUrl: String,
    val token: String,
    @SerialName("max_bytes") val maxBytes: Long = 100L * 1024 * 1024,
)

// ---- Stage 7: Budgets & Deferred Timers ----

@Serializable
data class KeyBudget(
    @SerialName("key_id") val keyId: String,
    val currency: String = "USD",
    val timezone: String = "UTC",
    @SerialName("daily_limit_micros") val dailyLimitMicros: Long? = null,
    @SerialName("monthly_limit_micros") val monthlyLimitMicros: Long? = null,
    val strict: Boolean = true,
    @SerialName("warn_percent") val warnPercent: Int = 80,
    @SerialName("revoked_at_ms") val revokedAtMs: Long? = null,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
)

@Serializable
data class BudgetConfigInput(
    val currency: String = "USD",
    val timezone: String = "UTC",
    @SerialName("daily_limit_micros") val dailyLimitMicros: Long? = null,
    @SerialName("monthly_limit_micros") val monthlyLimitMicros: Long? = null,
    val strict: Boolean = true,
    @SerialName("warn_percent") val warnPercent: Int = 80,
)

@Serializable
data class BudgetSummary(
    val config: KeyBudget,
    @SerialName("day_key") val dayKey: String,
    @SerialName("month_key") val monthKey: String,
    @SerialName("day_spent_micros") val daySpentMicros: Long = 0,
    @SerialName("day_reserved_micros") val dayReservedMicros: Long = 0,
    @SerialName("month_spent_micros") val monthSpentMicros: Long = 0,
    @SerialName("month_reserved_micros") val monthReservedMicros: Long = 0,
    @SerialName("daily_warning") val dailyWarning: Boolean = false,
    @SerialName("monthly_warning") val monthlyWarning: Boolean = false,
)

@Serializable
data class ModelPrice(
    @SerialName("key_id") val keyId: String,
    @SerialName("model_id") val modelId: String,
    @SerialName("prompt_per_million_micros") val promptPerMillionMicros: Long,
    @SerialName("completion_per_million_micros") val completionPerMillionMicros: Long,
    val currency: String = "USD",
    val source: String = "manual",
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
)

@Serializable
data class BudgetLedgerEntry(
    @SerialName("attempt_id") val attemptId: String,
    @SerialName("key_id") val keyId: String,
    @SerialName("model_id") val modelId: String,
    val kind: String,
    val status: String,
    @SerialName("reserved_micros") val reservedMicros: Long,
    @SerialName("actual_micros") val actualMicros: Long,
    @SerialName("prompt_tokens") val promptTokens: Long = 0,
    @SerialName("completion_tokens") val completionTokens: Long = 0,
    @SerialName("day_key") val dayKey: String,
    @SerialName("month_key") val monthKey: String,
    @SerialName("created_at_ms") val createdAtMs: Long,
    @SerialName("settled_at_ms") val settledAtMs: Long? = null,
)

@Serializable
data class TimerPermissions(
    val agent: Boolean = true,
    @SerialName("allow_network") val allowNetwork: Boolean = false,
    @SerialName("allow_tools") val allowTools: List<String> = emptyList(),
    @SerialName("allow_unknown_price") val allowUnknownPrice: Boolean = false,
)

@Serializable
data class ScheduledTimer(
    val id: String,
    @SerialName("chat_id") val chatId: String,
    @SerialName("branch_id") val branchId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("model_id") val modelId: String,
    @SerialName("key_id") val keyId: String? = null,
    val task: String,
    val permissions: TimerPermissions = TimerPermissions(),
    @SerialName("due_at_ms") val dueAtMs: Long,
    val timezone: String = "UTC",
    val status: String,
    @SerialName("request_id") val requestId: String? = null,
    @SerialName("error_message") val errorMessage: String? = null,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
    @SerialName("fired_at_ms") val firedAtMs: Long? = null,
)

@Serializable
data class TimersResponse(
    val timers: List<ScheduledTimer> = emptyList(),
    @SerialName("overdue_count") val overdueCount: Int = 0,
)

@Serializable
data class CreateTimerRequest(
    @SerialName("chat_id") val chatId: String,
    @SerialName("branch_id") val branchId: String? = null,
    @SerialName("project_id") val projectId: String? = null,
    @SerialName("model_id") val modelId: String,
    val task: String,
    @SerialName("due_at_ms") val dueAtMs: Long? = null,
    @SerialName("due_at") val dueAt: String? = null,
    @SerialName("delay_seconds") val delaySeconds: Long? = null,
    val timezone: String = "UTC",
    val permissions: TimerPermissions = TimerPermissions(),
)

// ---- Stage 8: Protected Mode & Phone HITL Trust ----

@Serializable
data class TrustStatus(
    @SerialName("host_id") val hostId: String = "",
    @SerialName("protected_mode") val protectedMode: Boolean = false,
    @SerialName("recovery_required") val recoveryRequired: Boolean = false,
    @SerialName("active_devices") val activeDevices: Int = 0,
    @SerialName("host_x25519_public_b64") val hostX25519PublicB64: String? = null,
    @SerialName("host_x25519_fingerprint") val hostX25519Fingerprint: String? = null,
)

@Serializable
data class TrustDeviceRecord(
    @SerialName("device_id") val deviceId: String,
    @SerialName("key_id") val keyId: String,
    @SerialName("host_id") val hostId: String = "",
    @SerialName("device_name") val deviceName: String,
    @SerialName("key_fingerprint") val keyFingerprint: String = "",
    @SerialName("attestation_level") val attestationLevel: String = "",
    @SerialName("hardware_backed") val hardwareBacked: Boolean = false,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("rotated_from_key_id") val rotatedFromKeyId: String? = null,
    @SerialName("revoked_at_ms") val revokedAtMs: Long? = null,
)

@Serializable
data class TrustEnrollmentCode(
    @SerialName("code_id") val codeId: String,
    val code: String,
    @SerialName("issued_at_ms") val issuedAtMs: Long = 0,
    @SerialName("expires_at_ms") val expiresAtMs: Long = 0,
)

@Serializable
data class TrustAttestationChallenge(
    @SerialName("challenge_id") val challengeId: String,
    @SerialName("challenge_b64") val challengeB64: String,
    @SerialName("issued_at_ms") val issuedAtMs: Long = 0,
    @SerialName("expires_at_ms") val expiresAtMs: Long = 0,
)

@Serializable
data class RegisterTrustDeviceRequest(
    @SerialName("device_id") val deviceId: String,
    @SerialName("key_id") val keyId: String,
    @SerialName("device_name") val deviceName: String,
    @SerialName("p256_public_key_b64") val p256PublicKeyB64: String,
    @SerialName("attestation_challenge_id") val attestationChallengeId: String,
    @SerialName("attestation_chain_b64") val attestationChainB64: List<String>,
    @SerialName("enrollment_code") val enrollmentCode: String? = null,
    @SerialName("approval_envelope_b64") val approvalEnvelopeB64: String? = null,
)

// ---- Stage 9: Isolated Branches, Byte-Splice, Optimistic Fork & Portable Transfer ----

@Serializable
data class WorkspaceBranchMeta(
    @SerialName("branch_id") val branchId: String,
    @SerialName("project_id") val projectId: String,
    @SerialName("base_commit") val baseCommit: String? = null,
    @SerialName("parent_branch_id") val parentBranchId: String? = null,
    val status: String,
    @SerialName("assumption_note") val assumptionNote: String? = null,
    @SerialName("final_choice") val finalChoice: String? = null,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
    @SerialName("expires_at_ms") val expiresAtMs: Long = 0,
)

@Serializable
data class WorkspaceFileMapEntry(
    val id: String,
    val path: String,
    val revision: String,
    @SerialName("size_bytes") val sizeBytes: Int = 0,
    val lines: Int = 0,
)

@Serializable
data class WorkspaceFileMap(
    val entries: List<WorkspaceFileMapEntry> = emptyList(),
)

@Serializable
data class OptimisticForkRecord(
    @SerialName("question_id") val questionId: String,
    @SerialName("task_id") val taskId: String,
    @SerialName("project_id") val projectId: String,
    @SerialName("branch_id") val branchId: String? = null,
    val status: String,
    @SerialName("chosen_option") val chosenOption: String? = null,
    val rationale: String? = null,
    @SerialName("final_choice") val finalChoice: String? = null,
    @SerialName("test_report") val testReport: String? = null,
    @SerialName("created_at_ms") val createdAtMs: Long = 0,
    @SerialName("updated_at_ms") val updatedAtMs: Long = 0,
)

@Serializable
data class StagedTransferImportReport(
    @SerialName("transfer_id") val transferId: String,
    @SerialName("staging_dir") val stagingDir: String,
    @SerialName("base_commit_matches") val baseCommitMatches: Boolean,
    @SerialName("manifest_base_commit") val manifestBaseCommit: String? = null,
    @SerialName("target_head_commit") val targetHeadCommit: String? = null,
    @SerialName("index_changes") val indexChanges: Int = 0,
    @SerialName("worktree_changes") val worktreeChanges: Int = 0,
    @SerialName("untracked_files") val untrackedFiles: Int = 0,
    val conflicts: List<String> = emptyList(),
)

// ---- Stage 10: Context Virtualization & Auto-KV Cartridges ----

@Serializable
data class ProjectKvCartridgeStats(
    @SerialName("project_id") val projectId: String,
    @SerialName("cartridge_count") val cartridgeCount: Int = 0,
    @SerialName("used_bytes") val usedBytes: Long = 0,
    @SerialName("total_hits") val totalHits: Long = 0,
)

// ---- Stage 11: Repeatable Scenarios & Local Deterministic Mini-Apps (A2UI) ----

@Serializable
data class RenderedA2UiCard(
    val title: String,
    val subtitle: String? = null,
    val fields: List<List<String>> = emptyList(),
    @SerialName("table_rows") val tableRows: List<kotlinx.serialization.json.JsonElement> = emptyList(),
)

@Serializable
data class MiniAppFallbackProposal(
    val reason: String,
    @SerialName("estimated_prompt_tokens") val estimatedPromptTokens: Long = 0,
    @SerialName("estimated_cost_micros") val estimatedCostMicros: Long = 0,
    val currency: String = "USD",
)

@Serializable
data class MiniAppRunOutput(
    @SerialName("app_id") val appId: String,
    val version: Int = 1,
    val status: String,
    @SerialName("llm_calls") val llmCalls: Int = 0,
    @SerialName("duration_ms") val durationMs: Long = 0,
    val output: kotlinx.serialization.json.JsonElement? = null,
    val a2ui: RenderedA2UiCard? = null,
    val fallback: MiniAppFallbackProposal? = null,
)

@Serializable
data class PublishedMiniAppSummary(
    @SerialName("app_id") val appId: String,
    @SerialName("project_id") val projectId: String,
    @SerialName("active_version") val activeVersion: Int = 1,
    @SerialName("slash_command") val slashCommand: String,
    val name: String,
    val description: String = "",
    val enabled: Boolean = true,
    @SerialName("manifest_sha256") val manifestSha256: String = "",
)
