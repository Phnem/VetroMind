package ai.vetro.net

import ai.vetro.DesktopHost
import ai.vetro.model.BudgetConfigInput
import ai.vetro.model.CreateTimerRequest
import ai.vetro.model.TimerPermissions
import java.io.File
import java.net.ServerSocket
import kotlin.io.path.createTempDirectory
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout

class BudgetAndTimerHttpTest {

    @Test
    fun budgetsAndTimersRoundTripOverHostApi() = runBlocking {
        val dir = createTempDirectory("vetro-stage7-test").toFile()
        val port = ServerSocket(0).use { it.localPort }
        val binary = File(checkNotNull(System.getProperty("vetro.test.host")))
        val host = DesktopHost({ binary }, port, dir)
        val client = VetroHostClient("http://127.0.0.1:$port")
        try {
            withTimeout(45_000) {
                host.start()

                // 1) Configure key budget by key ID (never storing secret value) & set model price.
                val keyId = "key-budget-test"
                val summary = client.saveBudget(
                    keyId,
                    BudgetConfigInput(
                        currency = "USD",
                        timezone = "Europe/Moscow",
                        dailyLimitMicros = 2_000_000L,
                        monthlyLimitMicros = 20_000_000L,
                        strict = true,
                        warnPercent = 85,
                    ),
                )
                assertEquals(keyId, summary.config.keyId)
                assertEquals("Europe/Moscow", summary.config.timezone)
                assertEquals(2_000_000L, summary.config.dailyLimitMicros)
                assertEquals(85, summary.config.warnPercent)
                assertTrue(client.listBudgets().any { it.config.keyId == keyId })

                val price = client.setModelPrice(
                    keyId = keyId,
                    modelId = "openai/gpt-4.1-mini",
                    promptPerMillionMicros = 400_000L,
                    completionPerMillionMicros = 1_600_000L,
                    currency = "USD",
                )
                assertEquals("openai/gpt-4.1-mini", price.modelId)
                assertEquals(400_000L, price.promptPerMillionMicros)
                assertTrue(client.listBudgetLedger(keyId).isEmpty())

                // 2) Create a chat, schedule a timer, list, cancel, and verify chat deletion cascades.
                val chat = client.createChat("Stage 7 timer test", null)
                val t1 = client.createTimer(
                    CreateTimerRequest(
                        chatId = chat.id,
                        modelId = "local-model",
                        task = "Проверить отчёт",
                        delaySeconds = 3600,
                        timezone = "Europe/Moscow",
                        permissions = TimerPermissions(agent = true, allowNetwork = false),
                    ),
                )
                assertEquals("pending", t1.status)
                assertEquals(chat.id, t1.chatId)

                val listed = client.listTimers(chatId = chat.id)
                assertEquals(1, listed.timers.size)
                assertEquals(0, listed.overdueCount)

                client.cancelTimer(t1.id)
                val cancelled = client.listTimers(chatId = chat.id, status = "cancelled")
                assertEquals(1, cancelled.timers.size)

                // Second pending timer disappears when chat is deleted.
                client.createTimer(
                    CreateTimerRequest(
                        chatId = chat.id,
                        modelId = "local-model",
                        task = "Удаляется вместе с чатом",
                        delaySeconds = 7200,
                    ),
                )
                client.deleteChat(chat.id)
                assertTrue(client.listTimers(chatId = chat.id).timers.isEmpty())
            }
        } finally {
            client.close()
            host.stopOwned()
            dir.deleteRecursively()
        }
        Unit
    }
}
