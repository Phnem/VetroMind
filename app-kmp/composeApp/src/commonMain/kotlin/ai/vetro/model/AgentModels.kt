package ai.vetro.model

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

/** One thing the assistant did while working: read a file, ran a command, searched. */
@Serializable
data class AgentStep(
    val id: Int = 0,
    val kind: String = "",
    val title: String = "",
    val detail: String = "",
    /** run | ok | fail | skip */
    val status: String = "ok",
    val ms: Long = 0,
    val diff: String? = null,
    val path: String? = null,
)

@Serializable
data class AgentUsage(
    val context: Int = 0,
    val used: Int = 0,
    val generated: Int = 0,
    val tps: Double? = null,
    val reading: Float? = null,
)

@Serializable
data class AgentRun(
    val id: String = "",
    @SerialName("chat_id") val chatId: String = "",
    @SerialName("model_id") val modelId: String = "",
    val agent: Boolean = false,
    val status: String = "starting",
    val steps: List<AgentStep> = emptyList(),
    /** The card the host is waiting on. While it is set, nothing typed into the chat counts as an answer. */
    val pending: JsonObject? = null,
    val usage: AgentUsage = AgentUsage(),
    val error: String? = null,
    val message: ChatMessageRecord? = null,
    @SerialName("started_at_ms") val startedAtMs: Long = 0,
    /** Photos and videos this run is making: each gets a placeholder card that fills in. */
    val gens: List<GenProgress> = emptyList(),
) {
    val finished get() = status in setOf("done", "error", "cancelled")
}

/** The live state of one photo or video being generated on the host. */
@Serializable
data class GenProgress(
    val id: String = "",
    /** image | video */
    val kind: String = "image",
    val prompt: String = "",
    val model: String = "",
    val width: Int = 1024,
    val height: Int = 1024,
    /** prepare | download | loading | encoding | sampling | decoding | saving | done */
    val stage: String = "prepare",
    /** Share of the current stage, absent while nobody knows how long it takes. */
    val progress: Float? = null,
    val step: Int = 0,
    val steps: Int = 0,
    val detail: String = "",
    /** run | done | error | cancelled */
    val status: String = "run",
    val path: String? = null,
    val error: String? = null,
    val seed: Long = 0,
    val ms: Long = 0,
) {
    val isVideo get() = kind == "video"
    val aspect get() = if (height > 0) (width.toFloat() / height).coerceIn(0.25f, 4f) else 1f
}

/** A finished photo or video as the saved message remembers it (the `vetro-gen` block). */
@Serializable
data class GenBlock(
    val chat: String = "",
    val path: String = "",
    val kind: String = "image",
    val width: Int = 1024,
    val height: Int = 1024,
    val frames: Int = 0,
    val fps: Int = 0,
    val prompt: String = "",
    val seed: Long = 0,
    val model: String = "",
    val ms: Long = 0,
) {
    val isVideo get() = kind == "video"
    val aspect get() = if (height > 0) (width.toFloat() / height).coerceIn(0.25f, 4f) else 1f
    val name get() = path.substringAfterLast('/')
}

/** An answer read aloud by two voices, as the saved message remembers it (the `vetro-show` block). */
@Serializable
data class ShowBlock(val chat: String = "", val path: String = "", val ms: Long = 0, val lang: String = "ru")

/** A conversation of two hosts being made. */
@Serializable
data class ShowState(
    val id: String = "",
    @SerialName("chat_id") val chatId: String = "",
    @SerialName("message_id") val messageId: String = "",
    /** script | voice | pack | done */
    val stage: String = "script",
    val progress: Float = 0f,
    val line: Int = 0,
    val lines: Int = 0,
    /** run | done | error | cancelled */
    val status: String = "run",
    val error: String? = null,
    val path: String? = null,
) {
    val active get() = status == "run"
}

/** The voices of one language on the host. */
@Serializable
data class ShowPack(
    val lang: String,
    /** missing | downloading | ready | failed */
    val status: String,
    val quant: String = "",
    /** The speech model is there, only the voices are missing. */
    @SerialName("base_ready") val baseReady: Boolean = false,
    @SerialName("downloaded_bytes") val downloaded: Long = 0,
    @SerialName("total_bytes") val total: Long = 0,
    @SerialName("speed_bps") val speed: Long = 0,
    val error: String? = null,
)

@Serializable
data class AgentRunBrief(
    val id: String,
    @SerialName("chat_id") val chatId: String,
    val status: String = "",
    val waiting: Boolean = false,
)

@Serializable
data class StartedRun(
    @SerialName("run_id") val runId: String,
    val chat: ChatSession,
    val message: ChatMessageRecord? = null,
)

/** One server-sent event of a run. */
@Serializable
data class AgentEvent(
    val t: String,
    val seq: Long? = null,
    @SerialName("keep_text") val keepText: Boolean = false,
    val state: AgentRun? = null,
    val text: String = "",
    val think: String = "",
    val d: String = "",
    val usage: AgentUsage? = null,
)

/** What an assistant message remembers about the work behind it. */
@Serializable
data class StepsSummary(
    val steps: List<AgentStep> = emptyList(),
    val ms: Long = 0,
    val tokens: Int = 0,
    val tps: Double? = null,
    val compactions: Int = 0,
    val status: String = "done",
)

@Serializable
data class SpaceFile(val path: String, val size: Long = 0, val mime: String = "") {
    val name get() = path.substringAfterLast('/')
}

@Serializable
data class FilesBlock(val chat: String = "", val files: List<SpaceFile> = emptyList())

@Serializable
data class EngineOption(
    val id: String,
    val title: String,
    val recommended: Boolean = false,
    val reason: String = "",
    val installed: Boolean = false,
    @SerialName("size_bytes") val sizeBytes: Long? = null,
)

@Serializable
data class EngineSetup(
    val context: Int = 0,
    @SerialName("gpu_layers") val gpuLayers: Int = 0,
    @SerialName("experts_in_ram") val expertsInRam: Boolean = false,
    val companions: List<String> = emptyList(),
    @SerialName("auto_compact") val autoCompact: Boolean = true,
)

@Serializable
data class EngineChoice(
    @SerialName("model_id") val modelId: String,
    val model: String = "",
    val options: List<EngineOption> = emptyList(),
    val active: String? = null,
    @SerialName("decision_needed") val decisionNeeded: Boolean = false,
    val setup: EngineSetup = EngineSetup(),
)

@Serializable
data class EngineInstallStatus(
    val variant: String = "",
    @SerialName("model_id") val modelId: String? = null,
    val stage: String = "",
    /** idle | downloading | ready | failed */
    val status: String = "idle",
    @SerialName("done_bytes") val doneBytes: Long = 0,
    @SerialName("total_bytes") val totalBytes: Long = 0,
    val error: String? = null,
)

@Serializable
data class HostEntry(val name: String, val path: String, val size: Long = 0, val kind: String = "model")

/** A disk of the host that models can be downloaded to; `chosen` is where the next download goes. */
@Serializable
data class HostDisk(val mount: String, val free: Long = 0, val total: Long = 0, val chosen: Boolean = false)

@Serializable
data class HostFolder(
    val path: String = "",
    val parent: String? = null,
    val dirs: List<HostEntry> = emptyList(),
    val files: List<HostEntry> = emptyList(),
)

@Serializable
data class QueuedPrompt(val id: String, val text: String, val model: String)

@Serializable
data class PromptQueue(val paused: Boolean = false, val items: List<QueuedPrompt> = emptyList())
