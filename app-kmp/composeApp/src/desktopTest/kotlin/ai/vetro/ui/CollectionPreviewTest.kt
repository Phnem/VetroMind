package ai.vetro.ui

import ai.vetro.NavSection
import ai.vetro.model.ChatMessageRecord
import ai.vetro.model.PairingQrPayload
import ai.vetro.ui.components.CollectionDock
import ai.vetro.ui.components.PairingQrDialog
import ai.vetro.ui.glass.rememberVetroBackdrop
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.LocalStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.screens.ChatScreen
import ai.vetro.ui.screens.LanguageOnboardingScreen
import ai.vetro.ui.screens.RoleOnboardingScreen
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.io.File
import kotlin.test.Test
import kotlin.test.assertTrue

class CollectionPreviewTest {
    @OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
    @Test
    fun previewVetroMindScreens() {
        val sampleMessages = listOf(
            ChatMessageRecord(
                id = "m1",
                chatId = "c1",
                role = "user",
                content = "Compare local Q4_K_M inference on RTX 3060 Ti vs Colab L4.",
            ),
            ChatMessageRecord(
                id = "m2",
                chatId = "c1",
                role = "assistant",
                content = "### Local vs Colab\n- **RTX 3060 Ti (8 GB)**: zero network latency, ideal for 7B–8B models.\n- **Colab L4 (24 GB)**: fits 14B–32B quantizations with Watchdog auto-teardown.",
            ),
        )
        val sampleQr = PairingQrPayload(
            protocolVersion = 1,
            hostId = "vetro-host-PC",
            hostName = "DESKTOP-VETRO",
            lanUrl = "http://192.168.1.42:11435",
            relayUrl = null,
            hostPubkeyFingerprint = "9f4c2e8a1b7d3e6f0a5c8d2e",
            oneTimeToken = "demo_token_02_alpha",
            expiresAtMs = System.currentTimeMillis() + 280_000L,
            qrUri = "vetromind://pair?v=1&host=vetro-host-PC&fp=9f4c2e8a1b7d3e6f0a5c8d2e&lan=http://192.168.1.42:11435&token=demo_token_02_alpha",
        )

        val cases = listOf(
            Triple("onboard-lang", 390, 844),
            Triple("onboard-theme-dark", 390, 844),
            Triple("onboard-theme-light", 390, 844),
            Triple("onboard-connect-mobile", 390, 844),
            Triple("onboard-connect-desktop", 1120, 740),
            Triple("chat-dark", 1180, 780),
            Triple("compact-mobile", 390, 820),
            Triple("qr-modal", 960, 720),
        )

        for ((id, width, height) in cases) {
            val isDark = id != "onboard-theme-light"
            val strings = if (id == "onboard-lang") EnStrings else RuStrings
            val scene = ImageComposeScene(width = width, height = height) {
                CompositionLocalProvider(LocalStrings provides strings) {
                    VetroTheme(darkTheme = isDark) {
                        when (id) {
                            "onboard-lang" -> ai.vetro.ui.screens.VetroOnboardingFlow(
                                initialStep = ai.vetro.ui.screens.OnboardingStep.Language,
                                initialLanguage = "en",
                                initialDarkTheme = true,
                                onLanguagePicked = {},
                                onThemePicked = {},
                                onSelectInferenceHost = {},
                                onConnectRemoteClient = {},
                            )
                            "onboard-theme-dark" -> ai.vetro.ui.screens.VetroOnboardingFlow(
                                initialStep = ai.vetro.ui.screens.OnboardingStep.Theme,
                                initialLanguage = "ru",
                                initialDarkTheme = true,
                                onLanguagePicked = {},
                                onThemePicked = {},
                                onSelectInferenceHost = {},
                                onConnectRemoteClient = {},
                            )
                            "onboard-theme-light" -> ai.vetro.ui.screens.VetroOnboardingFlow(
                                initialStep = ai.vetro.ui.screens.OnboardingStep.Theme,
                                initialLanguage = "ru",
                                initialDarkTheme = false,
                                onLanguagePicked = {},
                                onThemePicked = {},
                                onSelectInferenceHost = {},
                                onConnectRemoteClient = {},
                            )
                            "onboard-connect-mobile", "onboard-connect-desktop" -> ai.vetro.ui.screens.VetroOnboardingFlow(
                                initialStep = ai.vetro.ui.screens.OnboardingStep.Connect,
                                initialLanguage = "ru",
                                initialDarkTheme = true,
                                onLanguagePicked = {},
                                onThemePicked = {},
                                onSelectInferenceHost = {},
                                onConnectRemoteClient = {},
                            )
                            "qr-modal" -> VetroAtmosphericCanvas {
                                val backdrop = rememberVetroBackdrop()
                                PairingQrDialog(
                                    payload = sampleQr,
                                    loading = false,
                                    lanEnabled = true,
                                    backdrop = backdrop,
                                    onRegenerate = {},
                                    onDismiss = {},
                                )
                            }
                            else -> VetroAtmosphericCanvas {
                                val backdrop = rememberVetroBackdrop()
                                ChatScreen(
                                    toolsEnabled = true,
                                    onPlanTool = null,
                                    onSaveTool = {},
                                    chats = emptyList(),
                                    selectedChatId = null,
                                    messages = if (id == "chat-dark") emptyList() else sampleMessages,
                                    streamingReply = "",
                                    isStreaming = false,
                                    onStopGeneration = null,
                                    runningModels = emptyList(),
                                    selectedModelId = null,
                                    onSelectModel = {},
                                    onCreateChat = {},
                                    onSelectChat = {},
                                    onDeleteChat = {},
                                    onSendMessage = { _, _, _, _ -> },
                                    onInsertRendererDemo = {},
                                    backdrop = backdrop,
                                    compactMode = id == "compact-mobile",
                                )
                                if (id == "compact-mobile") {
                                    Box(Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp)) {
                                        CollectionDock(NavSection.Chat, true) {}
                                    }
                                }
                            }
                        }
                    }
                }
            }
            try {
                scene.render().use { image ->
                    image.encodeToData()!!.use { data ->
                        assertTrue(data.bytes.isNotEmpty())
                        File("build/reports/vetro-$id.png").apply {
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
}
