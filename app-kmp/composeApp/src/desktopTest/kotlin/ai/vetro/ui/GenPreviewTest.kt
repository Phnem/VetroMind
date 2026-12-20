package ai.vetro.ui

import ai.vetro.model.*
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.unit.Density
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

/**
 * Photos and videos in a real chat, as they look while they are made and when they are done, on a phone and on a computer.
 * Needs a host on GEN_PREVIEW_HOST (default http://127.0.0.1:11555) whose chat `test-chat-1` holds the generated files named below;
 * without it the test is skipped.
 */
class GenPreviewTest {
    private val host = System.getenv("GEN_PREVIEW_HOST") ?: "http://127.0.0.1:11555"
    private val chat = "test-chat-1"
    private val portrait = System.getenv("GEN_PREVIEW_PORTRAIT") ?: "generated/1d12c759bc.png"
    private val landscape = System.getenv("GEN_PREVIEW_LANDSCAPE") ?: "generated/cabin.png"

    private fun block(path: String, w: Int, h: Int, prompt: String, kind: String = "image", frames: Int = 0, ms: Long = 82_000) =
        "```vetro-gen\n{\"chat\":\"$chat\",\"path\":\"$path\",\"kind\":\"$kind\",\"width\":$w,\"height\":$h,\"frames\":$frames,\"fps\":${if (frames > 0) 24 else 0},\"prompt\":\"$prompt\",\"seed\":7,\"model\":\"Qwen-Image 2512\",\"ms\":$ms}\n```"

    private class Step(val advanceMs: Long, val sleepMs: Long = 0, val save: String? = null)

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    private fun shoot(name: String, messages: List<ChatMessageRecord>, run: AgentRun?, steps: List<Step>, runFor: ((Boolean) -> AgentRun?)? = null) {
        for (phone in listOf(true, false)) {
            val client = VetroHostClient(host)
            val scene = ImageComposeScene(width = if (phone) 780 else 1180, height = if (phone) 1700 else 1100, density = Density(if (phone) 2f else 1f)) {
                CompositionLocalProvider(LocalStrings provides RuStrings) {
                    VetroTheme(darkTheme = phone) {
                        VetroAtmosphericCanvas {
                            val backdrop = rememberVetroBackdrop()
                            DisposableEffect(client) { onDispose { client.close() } }
                            ChatScreen(
                                client = client, voiceEnabled = false, enableVoice = {}, notify = {}, speed = null, effort = 0, onEffort = {}, onEditChat = { _, _, _ -> },
                                toolsEnabled = true, onPlanTool = null, onSaveTool = {}, chats = emptyList(), selectedChatId = chat, messages = messages,
                                streamingReply = "", isStreaming = false, onStopGeneration = null, runningModels = emptyList(), selectedModelId = null, onSelectModel = {},
                                onCreateChat = {}, onSelectChat = {}, onDeleteChat = {}, onSendMessage = { _, _, _, _ -> }, onInsertRendererDemo = {},
                                backdrop = backdrop, compactMode = phone, run = runFor?.invoke(phone) ?: run, agentMode = true,
                            )
                        }
                    }
                }
            }
            try {
                var now = 0L
                for (step in steps) {
                    if (step.sleepMs > 0) Thread.sleep(step.sleepMs)
                    now += step.advanceMs
                    scene.render(now * 1_000_000L).use { image ->
                        step.save?.let { suffix ->
                            image.encodeToData()!!.use { data ->
                                assertTrue(data.bytes.isNotEmpty())
                                File("build/reports/gen-$name-$suffix-${if (phone) "phone" else "pc"}.png").apply { parentFile.mkdirs(); writeBytes(data.bytes) }
                            }
                        }
                    }
                }
            } finally { scene.close() }
        }
    }

    private val ask = ChatMessageRecord(id = "u", chatId = chat, role = "user", content = "Нарисуй маяк на скале на закате")

    private fun live(stage: String, progress: Float?, detail: String, w: Int, h: Int, path: String? = null, status: String = "run") = AgentRun(
        id = "r", chatId = chat, agent = true, status = "running",
        steps = listOf(AgentStep(1, "generate", "Создаю изображение", "", "run", 0)),
        gens = listOf(GenProgress(id = "g1", kind = "image", prompt = "маяк", width = w, height = h, stage = stage, progress = progress, detail = detail, status = status, path = path, seed = 7)),
    )

    private fun hostIsUp() = runCatching { java.net.URL("$host/api/v1/health").readBytes().isNotEmpty() }.getOrDefault(false)

    @Test
    fun liveStagesPortraitAndLandscape() {
        if (!hostIsUp()) return
        shoot("loading", listOf(ask), live("loading", .4f, "Загружаю модель · 135 из 338", 528, 944), listOf(Step(0), Step(1800, save = "a")))
        shoot("sampling", listOf(ask), live("sampling", .55f, "Шаг 11 из 20", 864, 576), listOf(Step(0), Step(1500, save = "a"), Step(2300, save = "b")))
        shoot("download", listOf(ask), live("download", .27f, "Скачиваю движок · 120 МБ из 445 МБ", 864, 576), listOf(Step(0), Step(900, save = "a")))
    }

    @Test
    fun picturesFadeInWhenReady() {
        if (!hostIsUp()) return
        // A file of its own per pass: the bitmaps already seen are kept in memory and would show up without any fade.
        val done = { phone: Boolean -> live("done", 1f, "", 528, 944, path = "generated/reveal-${if (phone) "phone" else "pc"}.png", status = "done") }
        shoot("reveal", listOf(ask), null, listOf(Step(0), Step(100, sleepMs = 2500), Step(16, save = "a"), Step(450, save = "b"), Step(1400, save = "c")), runFor = done)
    }

    @Test
    fun finishedMessagesWithToolBubble() {
        if (!hostIsUp()) return
        val photo = ChatMessageRecord(id = "m1", chatId = chat, role = "assistant", content = "Готово — маяк на закате.\n\n" + block(portrait, 528, 944, "маяк на скале на закате"))
        val wide = ChatMessageRecord(id = "m2", chatId = chat, role = "assistant", content = "А вот домик в снегу.\n\n" + block(landscape, 864, 576, "домик в снегу"))
        val clip = ChatMessageRecord(id = "m3", chatId = chat, role = "assistant", content = "Короткий ролик готов.\n\n" + block("generated/clip.webm", 640, 384, "волны у скалы", kind = "video", frames = 49, ms = 410_000))
        shoot("saved-photo", listOf(ask, photo), null, listOf(Step(0), Step(100, sleepMs = 2500), Step(16), Step(1500, save = "a"), Step(3000, save = "b"), Step(500, sleepMs = 1500, save = "c")))
        shoot("saved-wide", listOf(ask, wide), null, listOf(Step(0), Step(100, sleepMs = 2500), Step(16), Step(1500, save = "a"), Step(3000, save = "b"), Step(500, sleepMs = 1500, save = "c")))
        shoot("saved-video", listOf(ask, clip), null, listOf(Step(0), Step(100, sleepMs = 800), Step(16), Step(1500, save = "a"), Step(3000, save = "b"), Step(500, sleepMs = 1500, save = "c")))
    }
}
