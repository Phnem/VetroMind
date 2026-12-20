package ai.vetro.ui

import ai.vetro.DeliveryRoute
import ai.vetro.MediaRef
import ai.vetro.PendingAttachment
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.ChatSession
import ai.vetro.model.RunningModelInfo
import ai.vetro.net.VetroHostClient
import ai.vetro.ui.components.AttachmentTray
import ai.vetro.ui.components.fileExtensionLabel
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toComposeImageBitmap
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.awt.Color
import java.awt.GradientPaint
import java.awt.RenderingHints
import java.awt.image.BufferedImage
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

class AttachmentTrayPreviewTest {
    private fun sunsetPhotoBitmap() = BufferedImage(240, 180, BufferedImage.TYPE_INT_ARGB).apply {
        val g = createGraphics()
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
        g.paint = GradientPaint(0f, 0f, Color(0x1E, 0x3A, 0x5F), 0f, 180f, Color(0xE8, 0x5A, 0x24))
        g.fillRect(0, 0, 240, 180)
        g.color = Color(0xFF, 0xDF, 0x8E, 235)
        g.fillOval(84, 52, 72, 72)
        g.color = Color(0x1A, 0x1E, 0x2B, 230)
        g.fillPolygon(intArrayOf(0, 80, 155, 240, 240, 0), intArrayOf(180, 112, 140, 102, 180, 180), 6)
        g.dispose()
    }.toComposeImageBitmap()

    private fun uiScreenshotBitmap() = BufferedImage(240, 180, BufferedImage.TYPE_INT_ARGB).apply {
        val g = createGraphics()
        g.setRenderingHint(RenderingHints.KEY_ANTIALIASING, RenderingHints.VALUE_ANTIALIAS_ON)
        g.paint = GradientPaint(0f, 0f, Color(0x18, 0x22, 0x33), 240f, 180f, Color(0x2B, 0x58, 0x76))
        g.fillRect(0, 0, 240, 180)
        g.color = Color(255, 255, 255, 42)
        g.fillRoundRect(20, 22, 200, 34, 14, 14)
        g.color = Color(0x4E, 0xB8, 0xFF, 180)
        g.fillRoundRect(20, 72, 120, 86, 14, 14)
        g.color = Color(255, 255, 255, 95)
        g.fillRoundRect(150, 72, 70, 86, 14, 14)
        g.dispose()
    }.toComposeImageBitmap()

    private fun sampleItems(): List<PendingAttachment> {
        val sunset = sunsetPhotoBitmap()
        val shot = uiScreenshotBitmap()
        return listOf(
            PendingAttachment("sunset-photo.jpg", 1_850_000, "image/jpeg", isImage = true, id = "p1").apply {
                thumbnail = sunset
                ref = MediaRef("p1", name, size, DeliveryRoute.Local)
            },
            PendingAttachment("ui-mockup.png", 920_000, "image/png", isImage = true, id = "p2").apply {
                thumbnail = shot
                ref = MediaRef("p2", name, size, DeliveryRoute.Local)
            },
            PendingAttachment("ChatScreen.kt", 14_336, "text/plain", isImage = false, inlineText = "[ChatScreen.kt]\ncode", id = "f1"),
            PendingAttachment("Report-2026.pdf", 2_516_582, "application/pdf", isImage = false, id = "f2").apply {
                ref = MediaRef("f2", name, size, DeliveryRoute.Local)
            },
        )
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun rendersPhotoThumbnailsAndFileCardsWithRemoveBadges() {
        assertEquals("KT", fileExtensionLabel("Main.kt", "text/plain"))
        assertEquals("PDF", fileExtensionLabel("doc", "application/pdf"))

        val stripItems = mutableStateListOf<PendingAttachment>().apply {
            addAll(sampleItems())
            add(PendingAttachment("uploading.png", 640_000, "image/png", isImage = true, id = "p3").apply {
                thumbnail = uiScreenshotBitmap()
            })
            add(PendingAttachment("archive.zip", 5_242_880, "application/zip", isImage = false, id = "f3").apply {
                error = "Нет связи с хостом"
            })
        }

        for (dark in listOf(true, false)) {
            val scene = ImageComposeScene(width = 760, height = 140) {
                CompositionLocalProvider(LocalStrings provides RuStrings) {
                    VetroTheme(darkTheme = dark) {
                        VetroAtmosphericCanvas {
                            Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.BottomStart) {
                                AttachmentTray(items = stripItems, en = false, onRemove = { stripItems.remove(it) })
                            }
                        }
                    }
                }
            }
            try {
                scene.render().use { image ->
                    image.encodeToData()!!.use { data ->
                        val suffix = if (dark) "dark" else "light"
                        File("build/reports/vetro-attachments-$suffix.png").apply {
                            parentFile.mkdirs()
                            writeBytes(data.bytes)
                        }
                    }
                }
            } finally {
                scene.close()
            }
        }
    }

    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun rendersFullChatScreenDesktopAndPhonePreviews() {
        val client = VetroHostClient()
        try {
            val chats = listOf(ChatSession(id = "c1", title = "Разбор макета и логов", modelId = "qwen3-vl"))
            val messages = listOf(
                ChatMessageRecord("m1", "c1", "user", "Помоги разобрать новый экран и проверить прикреплённый код.", "qwen3-vl", 1_700_000_000_000L),
                ChatMessageRecord("m2", "c1", "assistant", "Готов! Прикрепляй скриншоты интерфейса и нужные файлы — посмотрю макет, найду отличия и предложу правки.", "qwen3-vl", 1_700_000_005_000L),
            )
            val running = listOf(RunningModelInfo("qwen3-vl", "Qwen3-VL-30B-A3B", "llama.cpp", 11436, "http://127.0.0.1:11436", "running", 99, 32768))

            data class Shot(val file: String, val w: Int, val h: Int, val density: Float, val compact: Boolean, val dark: Boolean)
            val shots = listOf(
                Shot("vetro-chat-attachments-pc-dark.png", 1180, 740, 1.5f, compact = false, dark = true),
                Shot("vetro-chat-attachments-pc-light.png", 1180, 740, 1.5f, compact = false, dark = false),
                Shot("vetro-chat-attachments-phone-dark.png", 780, 1688, 2.0f, compact = true, dark = true),
                Shot("vetro-chat-attachments-phone-light.png", 780, 1688, 2.0f, compact = true, dark = false),
            )

            for (s in shots) {
                val attachments = sampleItems()
                val scene = ImageComposeScene(width = s.w, height = s.h, density = Density(s.density)) {
                    CompositionLocalProvider(LocalStrings provides RuStrings) {
                        VetroTheme(darkTheme = s.dark) {
                            VetroAtmosphericCanvas {
                                ChatScreen(
                                    client = client,
                                    voiceEnabled = false,
                                    enableVoice = {},
                                    notify = {},
                                    speed = 42.6,
                                    effort = 0,
                                    onEffort = {},
                                    onEditChat = { _, _, _ -> },
                                    toolsEnabled = false,
                                    onPlanTool = null,
                                    onSaveTool = {},
                                    chats = chats,
                                    selectedChatId = "c1",
                                    messages = messages,
                                    streamingReply = "",
                                    isStreaming = false,
                                    onStopGeneration = null,
                                    runningModels = running,
                                    selectedModelId = "qwen3-vl",
                                    onSelectModel = {},
                                    onCreateChat = {},
                                    onSelectChat = {},
                                    onDeleteChat = {},
                                    onSendMessage = { _, _, _, _ -> },
                                    onInsertRendererDemo = {},
                                    compactMode = s.compact,
                                    unsent = "Сравни оба экрана и проверь ChatScreen.kt",
                                    initialAttachments = attachments,
                                )
                            }
                        }
                    }
                }
                try {
                    repeat(6) { scene.render(it * 16_666_667L).close() }
                    scene.render(120_000_000L).use { image ->
                        image.encodeToData()!!.use { data ->
                            File("build/reports/${s.file}").apply {
                                parentFile.mkdirs()
                                writeBytes(data.bytes)
                            }
                        }
                    }
                } finally {
                    scene.close()
                }
            }
        } finally {
            client.close()
        }
    }
}
