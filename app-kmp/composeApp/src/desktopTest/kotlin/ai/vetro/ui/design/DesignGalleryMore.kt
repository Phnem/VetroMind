package ai.vetro.ui.design

import ai.vetro.qr.QrScannerOverlay
import androidx.compose.foundation.background
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.layout.Box
import androidx.compose.ui.draw.clip
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.*
import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.*
import ai.vetro.ui.screens.*
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.sun.net.httpserver.HttpServer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import java.net.InetAddress
import java.net.InetSocketAddress

/**
 * What no screen of the gallery shows by itself: cards that wait for an answer, attachments and quotes, sheets that ask
 * the host, the reader, saved chats and the narration window.
 */
internal object MoreGallery {
    /** A host of two dozen lines: it answers the questions of these screens with sample data and knows nothing else. */
    private val host: String by lazy {
        val answers = mapOf(
            "/api/v1/mcp/servers" to """[{"id":"fs","name":"Файлы проекта","transport":"stdio","command":"npx","args":["-y","@modelcontextprotocol/server-filesystem"]},
                {"id":"gh","name":"GitHub","transport":"http","url":"https://api.example.invalid/mcp"},
                {"id":"db","name":"Postgres","transport":"stdio","command":"uvx","args":["postgres-mcp"],"enabled":false}]""",
            "/api/v1/mcp/presets" to "[]",
            "/api/v1/mcp/status" to """[{"id":"fs","state":"active","tools":11,"tokens":2400},{"id":"gh","state":"active","tools":26,"tokens":9800},{"id":"db","state":"stopped"}]""",
            "/api/v1/models/qwen3/engine" to """{"model_id":"qwen3","model":"Qwen3 8B Instruct · Q4_K_M","active":"llama-cuda","setup":{"context":32768,"gpu_layers":33,"companions":["mtp"]},
                "options":[{"id":"llama-cuda","title":"llama.cpp · CUDA","recommended":true,"reason":"Модель помещается в видеопамять целиком.","installed":true},
                {"id":"polystrata","title":"PolyStrata","reason":"Вдвое быстрее, когда часть слоёв лежит в оперативной памяти.","size_bytes":212000000}]}""",
            "/api/v1/vca/cloud" to """{"qr":"vetrocollection://vca?host=demo&code=4821","expires_at_ms":4102444800000}""",
            "/api/v1/vca/jobs" to """[{"id":"j1","title":"Над вечным покоем","stage":"narrating","model":"Qwen3-TTS","device":"CUDA","total_chars":412000,"done_chars":157000,"eta_seconds":2760,"chapters":[{"title":"Глава 1","bytes":900000}]},
                {"id":"j2","title":"Письма о природе","stage":"done","total_chars":90000,"done_chars":90000,"chapters":[{"title":"Глава 1","bytes":900000}]}]""",
            "/api/v1/telegram" to """{"configured":true,"bot":"vetro_host_bot","devices":[{"slot":1,"bot":"vetro_phone_bot","free":true},{"slot":2,"bot":"vetro_tablet_bot","free":false,"device":"Pixel Tablet"}]}""",
            "/api/v1/telegram/code" to """{"code":"VT-4821-KL","expires_at_ms":4102444800000}""",
            "/api/v1/providers" to """[{"id":"a1b2c3d4","provider":"openrouter","active":true,"models":[{"id":"m1","name":"Claude Sonnet"},{"id":"m2","name":"GPT"}],"selected":["m1"]}]""",
            "/api/v1/local-mcp" to """{"endpoint":"http://127.0.0.1:11435/mcp","enabled":true}""",
            "/api/v1/agent-key" to """{"endpoint":"http://127.0.0.1:11435","enabled":true,"network":false,"key":"vma_demo_0000000000000000","mcp":"http://127.0.0.1:11435/mcp/agent",
                "tools":[{"name":"list_projects"},{"name":"start_task","inputSchema":{"required":["text"],"properties":{"text":{},"model":{}}}}]}""",
            "/api/v1/trust/status" to """{"host_id":"h","protected_mode":true,"active_devices":1,"host_x25519_fingerprint":"9f4c 2e8a 1b7d 3e6f"}""",
            "/api/v1/trust/devices" to """[{"device_id":"d1","key_id":"k1","device_name":"Pixel 9","key_fingerprint":"5ab1 77c0","attestation_level":"strongbox","hardware_backed":true}]""",
        )
        val server = HttpServer.create(InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0)
        server.createContext("/") { call ->
            val body = answers[call.requestURI.path]?.toByteArray()
            call.responseHeaders.add("Content-Type", "application/json")
            if (body == null) call.sendResponseHeaders(404, -1)
            else { call.sendResponseHeaders(200, body.size.toLong()); call.responseBody.write(body) }
            call.close()
        }
        server.start()
        "http://127.0.0.1:${server.address.port}"
    }

    @Composable
    fun client(): VetroHostClient {
        val client = remember { VetroHostClient(host) }
        DisposableEffect(client) { onDispose { client.close() } }
        return client
    }

    private fun card(json: String) = Json.parseToJsonElement(json).jsonObject

    val command = card("""{"id":"a1","type":"approval","kind":"command","title":"Запустить сборку?","detail":"Проверю, что проект собирается после правки.",
        "command":"./gradlew :composeApp:assembleDebug","cwd":"D:/Projects/Vetro Mind","always":"Больше не спрашивать про эту команду"}""")
    private val delete = card("""{"id":"a2","type":"approval","kind":"delete","title":"Удалить старые отчёты?","detail":"Три файла в папке reports.","warning":"Файлы нельзя будет вернуть."}""")
    private val question = card("""{"id":"q1","type":"ask","title":"Уточним перед началом","questions":[
        {"id":"lang","label":"На каком языке писать отчёт?","kind":"single","options":["Русский","English"]},
        {"id":"parts","label":"Что включить?","kind":"multiple","options":["Графики","Таблицы","Выводы"]},
        {"id":"size","label":"Сколько страниц?","kind":"slider","min":1,"max":20,"unit":"стр."}]}""")

    private val quote = PendingQuote("m1", "Для повседневных задач хватит RTX 3060 Ti: сеть не нужна, ответ начинается сразу.", "Местный запуск или облако")
    private val attachments = listOf(
        PendingAttachment("Отчёт за квартал.pdf", 2_400_000, "application/pdf", id = "p1"),
        PendingAttachment("notes.csv", 12_000, "text/csv", inlineText = "a;b", id = "p2"),
        PendingAttachment("Запись встречи.mp4", 50_000_000, "video/mp4", id = "p3").apply { error = "Файл больше 20 МБ" },
    )

    private object Saved : HistoryCache {
        private fun turn(id: String, parent: String?, role: String, text: String) = SavedTurn(id, parent, role, text, true)
        override fun saveScreen(json: String) = Unit
        override fun screen(): String? = null
        override fun position() = "demo" to 1L
        override fun apply(page: HistoryDelta) = Unit
        override fun erase() = Unit
        override fun read() = SavedHistory(1_760_000_000_000, listOf(
            SavedChat("c1", "Местный запуск или облако", "Vetro Mind", 3, true, listOf(
                turn("m1", null, "user", "Сравни запуск Qwen3 у меня на компьютере и в облаке."),
                turn("m2", "m1", "assistant", "Для повседневных задач хватит **RTX 3060 Ti**: сеть не нужна."))),
            SavedChat("c4", "План поездки на Алтай", null, 2, false, listOf(turn("m5", null, "user", "Маршрут на неделю"))),
        ))
    }

    private val article = """
        # Местный запуск

        Модель работает на вашем компьютере: запрос не уходит в сеть, а ответ начинается сразу.

        ## Что нужно

        Для моделей до восьми миллиардов параметров хватает восьми гигабайт видеопамяти. Если модель больше, часть слоёв остаётся в оперативной памяти, и скорость падает.

        - Контекст до 32 тысяч токенов
        - Сжатие кэша включено по умолчанию

        ## Когда выбрать облако

        Облако нужно для моделей от семидесяти миллиардов параметров и для длинных очередей.
    """.trimIndent()

    private fun page(id: String, height: Int = 844, width: Int = PhoneWidth, pace: Long = 0, content: @Composable () -> Unit) =
        GalleryCase("more-$id", width, height, pace = pace) { VetroAtmosphericCanvas { content() } }

    @Composable
    private fun Pieces(content: @Composable ColumnScope.() -> Unit) =
        Column(Modifier.fillMaxSize().padding(16.dp), Arrangement.spacedBy(16.dp), content = content)

    @Composable
    fun Files() = VetroAtmosphericCanvas { Pieces { FilesCard("c1", listOf(SpaceFile("report.md", 4_096, "text/markdown"), SpaceFile("build/app-release.apk", 48_000_000))) } }

    val cases: List<GalleryCase> = listOf(
        page("cards-phone", 1480) { Pieces { DecisionCard(command); DecisionCard(delete); DecisionCard(question); ErrorCard("Модель не ответила вовремя.", true) } },
        page("pieces-phone", 1180) {
            Pieces {
                SyncPill(LinkState.Syncing, false, {}, {})
                AttachmentTray(attachments, false, {})
                QuoteComposerBanner(quote, false, {})
                UserQuoteCard(quote, false)
                SelectionActionPill(false, {}, {})
                MiniAppA2UiCard(MiniAppRunOutput("rates", status = "ok", durationMs = 42, a2ui = RenderedA2UiCard("Курс валют", "Центробанк", listOf(listOf("Доллар", "81,2"), listOf("Евро", "94,6")))))
                VetroFileArtifactCard(RenderedBlock.FileArtifact("report.md", "text/markdown", "4 КБ", "# Отчёт"))
                FilesCard("c1", listOf(SpaceFile("report.md", 4_096, "text/markdown"), SpaceFile("build/app-release.apk", 48_000_000)))
            }
        },
        page("voice-phone", 420) {
            Pieces {
                // In the app the panel takes the place of the composer, so it stands on the same glass.
                val glass = if (isNext) Modifier.pane(PaneShape).clip(PaneShape) else Modifier
                Box(glass) { VoiceRecordingPanel({ .6f }, false, {}, {}, heard = "Напомни завтра утром") }
                Box(glass) { VoiceRecordingPanel({ 0f }, true, {}, {}) }
            }
        },
        page("mcp-phone", pace = 12) { McpManager(client(), true, true, false, {}, {}) },
        page("engine-phone", pace = 12) { EngineSheet(client(), "qwen3", null, false, {}, {}, {}) },
        page("vca-phone", pace = 12) { VcaScreen(client(), false, {}) },
        page("telegram-phone", pace = 12) { TelegramSetupDialog(client(), rememberVetroBackdrop(), {}, {}) {} },
        // A bright sheet of paper is the worst a camera can show below light words.
        GalleryCase("more-scanner-phone", PhoneWidth, 844, design = VetroDesign.Next) {
            NextScanner("Сканирование QR-кода", "Наведите камеру на QR-код в приложении Vetro Mind на ПК или откройте его снимок", "Закрыть", {}, {}, "Открыть снимок QR", {}, null) {
                Box(Modifier.fillMaxSize().background(Color(0xFFF4F1EA)))
            }
        },
        page("scan-phone") { QrScannerOverlay({}, {}) },
        page("scan-wide", 820, 1280) { QrScannerOverlay({}, {}) },
        page("trust-phone", 760, pace = 12) { Pieces { TrustSettingsSection(client(), true) {} } },
        page("dictionary-phone") {
            CollectionSheet("Словарь диктовки", {}) {
                DictionaryEditor(VetroHostClient.VoiceDictionary(listOf("mobile"), listOf("Vetro", "PolyStrata"),
                    mapOf("data-ai" to listOf("токен", "эмбеддинг", "RAG"), "mobile" to listOf("Kotlin", "Gradle", "Compose"))), { _, _ -> })
            }
        },
        page("projects-phone") {
            ProjectSheet(client(), true, listOf(ChatProject("mind", "Vetro Mind", "D:/Projects/Vetro Mind", "main"), ChatProject("collection", "Vetro Collection", "D:/Projects/Vetro Collection")), "mind", {}, {}, {})
        },
        page("reader-phone") { TextReader(SpaceFile("notes/Местный запуск.md", 4_096, "text/markdown"), article, rememberFileActions("c1"), {}) },
        page("offline-phone", pace = 6) { OfflineHistoryPage(Saved, false, false, null, {}, {}, {}) },
        page("offline-chat-phone", pace = 6) { OfflineHistoryPage(Saved, false, false, "c1", {}, {}, {}) },
        page("canvas-wide", 820, 720, pace = 6) {
            ArtifactCanvas(listOf(Artifact("index.html", "html", "<h1>Отчёт</h1>\n<p>Итоги квартала</p>", "m1"), Artifact("index.html", "html", "<h1>Отчёт</h1>\n<p>Итоги года</p>", "m2"),
                Artifact("chart.svg", "svg", "<svg viewBox='0 0 10 10'/>", "m2")), client(), false, {})
        },
    )
}
