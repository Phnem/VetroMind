package ai.vetro

import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import kotlinx.coroutines.*
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

@Serializable internal data class SavedTurn(
    val id: String, val parent: String?, val role: String, val text: String, val chosen: Boolean,
)
@Serializable internal data class SavedChat(
    val id: String, val title: String, val project: String?, val updated: Long,
    val pinned: Boolean, val turns: List<SavedTurn>,
) {
    /** Start on a matching turn even when its branch is not the one selected on the PC. */
    fun path(anchor: String?): List<SavedTurn> {
        val byId = turns.associateBy { it.id }
        val chosen = turns.filter { it.chosen }.associateBy { it.parent }
        val visited = mutableSetOf<String>()
        val path = mutableListOf<SavedTurn>()
        var turn = byId[anchor]
        while (turn != null && visited.add(turn.id)) {
            path.add(turn)
            turn = byId[turn.parent]
        }
        path.reverse()
        turn = chosen[path.lastOrNull()?.id]
        while (turn != null && visited.add(turn.id)) {
            path.add(turn)
            turn = chosen[turn.id]
        }
        return path
    }
}
@Serializable internal data class HistoryDelta(
    val epoch: String, val cursor: Long, val more: Boolean, val reset: Boolean,
    val chats: List<SavedChat>, val removed: List<String>,
)
internal data class SavedHistory(val date: Long, val chats: List<SavedChat>)
internal data class SavedMatch(val chat: SavedChat, val turn: SavedTurn?)
internal fun SavedHistory.find(query: String): List<SavedMatch> = buildList {
    val term = query.trim()
    for (chat in chats.sortedWith(compareByDescending<SavedChat> { it.pinned }.thenByDescending { it.updated })) {
        if (term.isEmpty() || chat.title.contains(term, true) || chat.project?.contains(term, true) == true)
            add(SavedMatch(chat, null))
        if (term.isNotEmpty()) chat.turns.filter { it.text.contains(term, true) }.forEach { add(SavedMatch(chat, it)) }
    }
}
/** What was on screen at the last sync. A phone that was away shows it at once, while the link comes back. */
@Serializable internal data class LastScreen(
    val chat: String?, val project: String?, val pipelineDraft: String?, val model: String?,
    val messages: List<ChatMessageRecord>, val chats: List<ChatSession>, val projects: List<ChatProject>,
    val pipelines: List<PipelineRecord>, val running: List<RunningModelInfo>, val models: List<ModelRecord>,
    val settings: AppSettings,
)

private val screenJson = Json { ignoreUnknownKeys = true }
internal fun LastScreen.encode(): String = screenJson.encodeToString(LastScreen.serializer(), this)
/** Null for a snapshot that another version wrote in a shape this one cannot read. */
internal fun decodeScreen(json: String): LastScreen? =
    runCatching { screenJson.decodeFromString(LastScreen.serializer(), json) }.getOrNull()

/** The messages that came in while this device was away, in their order. */
internal fun arrivals(shown: List<ChatMessageRecord>, fresh: List<ChatMessageRecord>): Set<String> {
    if (shown.isEmpty()) return emptySet()
    val known = shown.mapTo(HashSet()) { it.id }
    return fresh.filter { it.id !in known }.mapTo(LinkedHashSet()) { it.id }
}

internal interface HistoryCache {
    fun saveScreen(json: String)
    fun screen(): String?
    fun position(): Pair<String, Long>
    fun apply(page: HistoryDelta)
    fun read(): SavedHistory
    fun erase()
}
internal expect fun historyCache(profile: DeviceConnection): HistoryCache?

internal suspend fun HistoryCache.refresh(client: VetroHostClient) = withContext(Dispatchers.IO) {
    var (epoch, cursor) = position()
    do {
        val page = client.historyDelta(epoch, cursor)
        ensureActive()
        check(page.reset || (page.epoch == epoch || page.epoch == epoch.substringBefore('.')) && page.cursor >= cursor)
        check(!page.more || page.reset || page.cursor > cursor)
        apply(page)
        epoch = page.epoch
        cursor = page.cursor
    } while (page.more)
}
