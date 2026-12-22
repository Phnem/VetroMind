package ai.vetro

import ai.vetro.model.AgentRunBrief
import ai.vetro.model.HardwareSnapshot
import ai.vetro.model.InferenceQueue
import ai.vetro.model.RunningModelInfo
import ai.vetro.net.VetroHostClient
import java.awt.MenuItem
import java.awt.PopupMenu
import java.awt.TrayIcon

internal data class TrayTaskItem(
    val label: String,
)

internal data class TrayServerItem(
    val modelId: String,
    val modelName: String,
    val backend: String,
    val port: Int,
    val busy: Boolean,
) {
    val menuLabel: String
        get() = "${if (busy) "Занято" else "Выгрузить"} · $modelName · $backend :$port"
}

internal data class TraySnapshot(
    val localProfile: Boolean,
    val hostReachable: Boolean,
    val vramLabel: String,
    val tasksSummary: String,
    val activeTasks: List<TrayTaskItem> = emptyList(),
    val servers: List<TrayServerItem> = emptyList(),
    val busy: Boolean = true,
    val canStopLocalHost: Boolean = false,
    val tooltip: String,
)

internal interface TrayHostGateway {
    fun isLocalProfile(): Boolean
    suspend fun hardware(): HardwareSnapshot
    suspend fun listRunningModels(): List<RunningModelInfo>
    suspend fun jobs(): InferenceQueue
    suspend fun activeRuns(): List<AgentRunBrief>
    suspend fun stopModel(modelId: String)
}

internal class ClientTrayHostGateway(
    private val client: VetroHostClient,
    private val connectionProvider: () -> DeviceConnection = ::readDeviceConnection,
) : TrayHostGateway {
    override fun isLocalProfile(): Boolean = connectionProvider().local
    override suspend fun hardware(): HardwareSnapshot = client.hardware()
    override suspend fun listRunningModels(): List<RunningModelInfo> = client.listRunningModels()
    override suspend fun jobs(): InferenceQueue = client.jobs()
    override suspend fun activeRuns(): List<AgentRunBrief> = client.activeRuns()
    override suspend fun stopModel(modelId: String) = client.stopModel(modelId)
}

private fun formatJobSource(source: String): String = when (source.lowercase()) {
    "chat" -> "чат"
    "pipeline" -> "конвейер"
    "agent" -> "агент"
    else -> source.ifBlank { "запрос" }
}

private fun formatJobStatus(status: String): String = when (status.lowercase()) {
    "running" -> "выполняется"
    "queued" -> "в очереди"
    else -> status.ifBlank { "активна" }
}

private fun formatRunStatus(status: String): String = when (status.lowercase()) {
    "starting" -> "запуск"
    "running", "thinking", "streaming" -> "работает"
    "waiting" -> "ждёт ответа"
    else -> status.ifBlank { "работает" }
}

internal fun formatVramLabel(hw: HardwareSnapshot): String {
    val withVram = hw.gpus.filter { it.vramTotalMb > 0 }
    if (withVram.isEmpty()) return "GPU нет (режим CPU)"
    val summary = withVram.joinToString(" · ") { "${it.vramUsedMb}/${it.vramTotalMb} МБ" }
    return "VRAM $summary"
}

internal suspend fun TrayHostGateway.readTraySnapshot(ownsHost: Boolean): TraySnapshot {
    if (!isLocalProfile()) {
        return TraySnapshot(
            localProfile = false,
            hostReachable = false,
            vramLabel = "Удалённый профиль",
            tasksSummary = "Действия с локальным ПК недоступны",
            busy = true,
            canStopLocalHost = false,
            tooltip = "Vetro Mind · Удалённый профиль",
        )
    }
    return runCatching {
        val hw = hardware()
        val running = listRunningModels().filter { it.port > 0 }
        val queueJobs = jobs().jobs
        val runs = activeRuns()
        val busy = queueJobs.isNotEmpty() || runs.isNotEmpty()
        val vram = formatVramLabel(hw)
        val tasks = buildList {
            queueJobs.forEach { job ->
                add(TrayTaskItem("Очередь · ${formatJobSource(job.source)} · ${formatJobStatus(job.status)}"))
            }
            runs.forEach { run ->
                val state = if (run.waiting) "ждёт подтверждения" else formatRunStatus(run.status)
                add(TrayTaskItem("Агент · $state"))
            }
        }
        val tasksSummary = if (tasks.isEmpty()) {
            "Активных задач нет"
        } else {
            "Активных задач: ${tasks.size} (очередь ${queueJobs.size} · агентов ${runs.size})"
        }
        val servers = running.map { model ->
            TrayServerItem(
                modelId = model.modelId,
                modelName = model.modelName,
                backend = model.backend,
                port = model.port,
                busy = busy,
            )
        }
        TraySnapshot(
            localProfile = true,
            hostReachable = true,
            vramLabel = vram,
            tasksSummary = tasksSummary,
            activeTasks = tasks,
            servers = servers,
            busy = busy,
            canStopLocalHost = ownsHost,
            tooltip = "Vetro Mind · $vram · задач ${queueJobs.size} · агентов ${runs.size}",
        )
    }.getOrElse {
        TraySnapshot(
            localProfile = true,
            hostReachable = false,
            vramLabel = "Хост недоступен",
            tasksSummary = "Нет связи с локальным хостом",
            busy = true,
            canStopLocalHost = ownsHost,
            tooltip = "Vetro Mind · Хост недоступен",
        )
    }
}

internal suspend fun TrayHostGateway.unloadModelSafely(modelId: String, ownsHost: Boolean): Result<Unit> = runCatching {
    val now = readTraySnapshot(ownsHost)
    check(now.localProfile) { "В удалённом профиле управление локальным ПК недоступно" }
    check(now.hostReachable) { "Локальный хост недоступен" }
    check(!now.busy && now.servers.any { it.modelId == modelId }) { "Сервер занят или уже остановлен" }
    stopModel(modelId)
}

internal fun populateTrayMenu(
    menu: PopupMenu,
    snapshot: TraySnapshot,
    open: () -> Unit,
    stop: () -> Unit,
    quit: () -> Unit,
    onUnload: (TrayServerItem) -> Unit,
) {
    menu.removeAll()
    menu.add(MenuItem("Vetro Mind").apply { addActionListener { open() } })
    menu.addSeparator()
    menu.add(MenuItem(snapshot.vramLabel).apply { isEnabled = false })
    menu.add(MenuItem(snapshot.tasksSummary).apply { isEnabled = false })
    val shownTasks = snapshot.activeTasks.take(5)
    shownTasks.forEach { task ->
        menu.add(MenuItem("  • ${task.label}").apply { isEnabled = false })
    }
    val hiddenTasks = snapshot.activeTasks.size - shownTasks.size
    if (hiddenTasks > 0) {
        menu.add(MenuItem("  • … и ещё $hiddenTasks").apply { isEnabled = false })
    }
    if (snapshot.localProfile && snapshot.hostReachable) {
        menu.addSeparator()
        if (snapshot.servers.isEmpty()) {
            menu.add(MenuItem("Запущенных серверов нет").apply { isEnabled = false })
        } else {
            snapshot.servers.forEach { server ->
                menu.add(MenuItem(server.menuLabel).apply {
                    isEnabled = !server.busy
                    addActionListener { onUnload(server) }
                })
            }
        }
    }
    menu.addSeparator()
    menu.add(MenuItem("Quit UI").apply { addActionListener { quit() } })
    menu.add(MenuItem("Stop Host & Quit…").apply {
        isEnabled = snapshot.canStopLocalHost
        addActionListener { stop() }
    })
}

internal fun applyTraySnapshot(
    icon: TrayIcon,
    snapshot: TraySnapshot,
    open: () -> Unit,
    stop: () -> Unit,
    quit: () -> Unit,
    onUnload: (TrayServerItem) -> Unit,
) {
    icon.toolTip = snapshot.tooltip
    populateTrayMenu(icon.popupMenu, snapshot, open, stop, quit, onUnload)
}
