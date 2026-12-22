package ai.vetro

import ai.vetro.model.AgentRunBrief
import ai.vetro.model.GpuInfo
import ai.vetro.model.HardwareSnapshot
import ai.vetro.model.InferenceJob
import ai.vetro.model.InferenceQueue
import ai.vetro.model.RunningModelInfo
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopTrayTest {

    private class FakeTrayGateway(
        var local: Boolean = true,
        var failNetwork: Boolean = false,
        var hw: HardwareSnapshot = HardwareSnapshot(
            gpus = listOf(GpuInfo(name = "RTX 4070", vendor = "nvidia", vramTotalMb = 12288, vramUsedMb = 4096, vramFreeMb = 8192)),
        ),
        var running: MutableList<RunningModelInfo> = mutableListOf(),
        var queueJobs: MutableList<InferenceJob> = mutableListOf(),
        var runs: MutableList<AgentRunBrief> = mutableListOf(),
    ) : TrayHostGateway {
        val stopped = mutableListOf<String>()
        var apiCalls = 0

        override fun isLocalProfile(): Boolean = local

        override suspend fun hardware(): HardwareSnapshot {
            apiCalls++
            if (failNetwork) error("connection refused")
            return hw
        }

        override suspend fun listRunningModels(): List<RunningModelInfo> {
            apiCalls++
            if (failNetwork) error("connection refused")
            return running.toList()
        }

        override suspend fun jobs(): InferenceQueue {
            apiCalls++
            if (failNetwork) error("connection refused")
            return InferenceQueue(queueJobs.toList(), serial = true, memoryPressure = false)
        }

        override suspend fun activeRuns(): List<AgentRunBrief> {
            apiCalls++
            if (failNetwork) error("connection refused")
            return runs.toList()
        }

        override suspend fun stopModel(modelId: String) {
            stopped += modelId
            running.removeAll { it.modelId == modelId }
        }
    }

    private fun sampleModel(id: String = "m1", name: String = "Qwen3-8B", port: Int = 11500) = RunningModelInfo(
        modelId = id,
        modelName = name,
        backend = "llama_cpp",
        port = port,
        endpointUrl = "http://127.0.0.1:$port",
        status = "ready",
        gpuLayers = 99,
        contextLength = 8192,
    )

    @Test
    fun idleLocalHostListsVramServersAndAllowsUnload() = runBlocking {
        val gateway = FakeTrayGateway(
            running = mutableListOf(
                sampleModel("m1", "Qwen3-8B", 11500),
                // Cloud model with port 0 must not appear as a local server
                sampleModel("cloud1", "Cloud-70B", 0),
            ),
        )
        val snap = gateway.readTraySnapshot(ownsHost = true)
        assertTrue(snap.localProfile)
        assertTrue(snap.hostReachable)
        assertFalse(snap.busy)
        assertTrue(snap.canStopLocalHost)
        assertEquals("VRAM 4096/12288 МБ", snap.vramLabel)
        assertEquals("Активных задач нет", snap.tasksSummary)
        assertTrue(snap.activeTasks.isEmpty())
        assertEquals(1, snap.servers.size)
        assertEquals("Выгрузить · Qwen3-8B · llama_cpp :11500", snap.servers[0].menuLabel)
        assertFalse(snap.servers[0].busy)

        val unload = gateway.unloadModelSafely("m1", ownsHost = true)
        assertTrue(unload.isSuccess)
        assertEquals(listOf("m1"), gateway.stopped)
    }

    @Test
    fun noGpuHostShowsCpuFallbackInsteadOfEmptyVram() = runBlocking {
        val gateway = FakeTrayGateway(
            hw = HardwareSnapshot(gpus = emptyList()),
            running = mutableListOf(sampleModel("cpu-model", "Llama-3B", 11501)),
        )
        val snap = gateway.readTraySnapshot(ownsHost = false)
        assertEquals("GPU нет (режим CPU)", snap.vramLabel)
        assertFalse(snap.canStopLocalHost)
        assertEquals(1, snap.servers.size)
        assertFalse(snap.servers[0].busy)
    }

    @Test
    fun busyQueueOrActiveAgentShowsSeparateTasksAndBlocksUnload() = runBlocking {
        val gateway = FakeTrayGateway(
            running = mutableListOf(sampleModel("m1", "Qwen3-8B", 11500)),
            queueJobs = mutableListOf(InferenceJob("j1", "m1", "chat", "running", 128)),
            runs = mutableListOf(AgentRunBrief("r1", "c1", status = "running", waiting = true)),
        )
        val snap = gateway.readTraySnapshot(ownsHost = true)
        assertTrue(snap.busy)
        assertEquals("Активных задач: 2 (очередь 1 · агентов 1)", snap.tasksSummary)
        assertEquals(2, snap.activeTasks.size)
        assertTrue(snap.activeTasks[0].label.contains("Очередь"))
        assertTrue(snap.activeTasks[1].label.contains("Агент"))
        assertTrue(snap.servers[0].busy)
        assertTrue(snap.servers[0].menuLabel.startsWith("Занято"))

        // Attempting unload re-checks state and refuses to stop the busy server.
        val unload = gateway.unloadModelSafely("m1", ownsHost = true)
        assertTrue(unload.isFailure)
        assertTrue(gateway.stopped.isEmpty())
    }

    @Test
    fun unloadRecheckPreventsRaceWhenServerBecomesBusyAfterMenuRender() = runBlocking {
        val gateway = FakeTrayGateway(
            running = mutableListOf(sampleModel("m1", "Qwen3-8B", 11500)),
        )
        val initial = gateway.readTraySnapshot(ownsHost = true)
        assertFalse(initial.busy)

        // Before the user clicks "Выгрузить", an agent run starts.
        gateway.runs += AgentRunBrief("r2", "c2", status = "running", waiting = false)
        val unload = gateway.unloadModelSafely("m1", ownsHost = true)
        assertTrue(unload.isFailure)
        assertTrue(gateway.stopped.isEmpty())
    }

    @Test
    fun remoteProfileDisablesAllLocalActionsAndNeverQueriesLocalHost() = runBlocking {
        val gateway = FakeTrayGateway(
            local = false,
            running = mutableListOf(sampleModel("m1", "Qwen3-8B", 11500)),
        )
        val snap = gateway.readTraySnapshot(ownsHost = true)
        assertFalse(snap.localProfile)
        assertFalse(snap.canStopLocalHost)
        assertTrue(snap.servers.isEmpty())
        assertEquals(0, gateway.apiCalls)

        val unload = gateway.unloadModelSafely("m1", ownsHost = true)
        assertTrue(unload.isFailure)
        assertTrue(gateway.stopped.isEmpty())
    }

    @Test
    fun unreachableHostReportsOfflineAndBlocksUnload() = runBlocking {
        val gateway = FakeTrayGateway(failNetwork = true)
        val snap = gateway.readTraySnapshot(ownsHost = true)
        assertTrue(snap.localProfile)
        assertFalse(snap.hostReachable)
        assertEquals("Хост недоступен", snap.vramLabel)
        assertTrue(snap.busy)
        assertTrue(snap.servers.isEmpty())

        val unload = gateway.unloadModelSafely("m1", ownsHost = true)
        assertTrue(unload.isFailure)
    }
}
