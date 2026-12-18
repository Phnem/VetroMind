package ai.vetro.ui.screens

import ai.vetro.AppMeta
import ai.vetro.isInferenceHostSupported
import ai.vetro.model.HardwareSnapshot
import ai.vetro.net.VetroHostClient
import ai.vetro.qr.QrScannerOverlay
import ai.vetro.qr.deviceDisplayName
import ai.vetro.qr.generateClientPublicKeyB64
import ai.vetro.qr.parsePairingInput
import ai.vetro.ui.components.VetroSwitchRow
import ai.vetro.ui.components.rememberOnboardingHeroBitmap
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.validHostAddress
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.LightMode
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Computer
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import kotlin.math.absoluteValue

enum class OnboardingStep {
    Language,
    Theme,
    Connect,
}

/**
 * Unified 3-step Swipe Onboarding matching the user's flagship mobile/desktop mockups:
 * 1) Language: swipeable giant "En" / "Ru" over obsidian/white + warm top glow
 * 2) Theme: swipeable Moon "DARK" / Sun "LIGHT" with live dark<->light screen morph
 * 3) Connect: Cobalt-blue isometric GPU+Phone hero banner + monochrome capsule URL / Connect / QR controls
 */
@Composable
fun VetroOnboardingFlow(
    initialStep: OnboardingStep,
    initialLanguage: String,
    initialDarkTheme: Boolean,
    hardware: HardwareSnapshot? = null,
    currentHostUrl: String = "",
    onLanguagePicked: (String) -> Unit,
    onThemePicked: (Boolean) -> Unit,
    onSelectInferenceHost: (autoStart: Boolean) -> Unit,
    onConnectRemoteClient: (hostUrl: String) -> Unit,
) {
    var step by remember { mutableStateOf(initialStep) }
    var chosenLang by remember { mutableStateOf(if (initialLanguage == "en") "en" else "ru") }
    var chosenDark by remember { mutableStateOf(initialDarkTheme) }

    AnimatedContent(
        targetState = step,
        transitionSpec = { fadeIn(MotionTokens.easeEnter(200)) togetherWith fadeOut(MotionTokens.easeExit(140)) },
        label = "onboardingStep",
    ) { currentStep ->
        when (currentStep) {
            OnboardingStep.Language -> LanguageSwipeStep(
                initialLang = chosenLang,
                isDark = chosenDark,
                onContinue = { lang ->
                    chosenLang = lang
                    onLanguagePicked(lang)
                    step = OnboardingStep.Theme
                },
            )

            OnboardingStep.Theme -> ThemeSwipeStep(
                language = chosenLang,
                initialDark = chosenDark,
                onBack = { step = OnboardingStep.Language },
                onLiveThemeChange = { chosenDark = it },
                onContinue = { dark ->
                    chosenDark = dark
                    onThemePicked(dark)
                    step = OnboardingStep.Connect
                },
            )

            OnboardingStep.Connect -> ConnectHeroStep(
                language = chosenLang,
                isDark = chosenDark,
                hardware = hardware,
                currentHostUrl = currentHostUrl,
                onBack = { step = OnboardingStep.Theme },
                onSelectInferenceHost = onSelectInferenceHost,
                onConnectRemoteClient = onConnectRemoteClient,
            )
        }
    }
}

@Composable
private fun OnboardingTopGlowBackdrop(
    isDark: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable BoxScope.() -> Unit,
) {
    val bgColor by animateColorAsState(
        targetValue = if (isDark) Color(0xFF0B0C0E) else Color(0xFFFFFFFF),
        animationSpec = MotionTokens.tweenEmphasized(),
        label = "onboardBg",
    )
    val glowPrimary by animateColorAsState(
        targetValue = if (isDark) Color(0x9E6F4023) else Color(0xFFFDE1CE),
        animationSpec = MotionTokens.tweenEmphasized(),
        label = "glowPrimary",
    )
    val glowSecondary by animateColorAsState(
        targetValue = if (isDark) Color(0x5221273A) else Color(0x88FCECE2),
        animationSpec = MotionTokens.tweenEmphasized(),
        label = "glowSecondary",
    )

    Box(modifier = modifier.fillMaxSize().background(bgColor)) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val w = size.width
            val h = size.height
            if (w <= 0f || h <= 0f) return@Canvas
            drawRect(
                brush = Brush.radialGradient(
                    colors = listOf(glowPrimary, glowPrimary.copy(alpha = 0.28f), Color.Transparent),
                    center = Offset(w * 0.42f, -h * 0.04f),
                    radius = maxOf(w, h) * 0.68f,
                )
            )
            drawRect(
                brush = Brush.radialGradient(
                    colors = listOf(glowSecondary, Color.Transparent),
                    center = Offset(w * 0.88f, h * 0.14f),
                    radius = maxOf(w, h) * 0.48f,
                )
            )
        }
        content()
    }
}

@Composable
private fun OnboardingHeaderBar(
    stepIndex: Int,
    totalSteps: Int,
    isDark: Boolean,
    showBack: Boolean,
    onBack: () -> Unit,
    titlePrimary: String,
    titleSecondary: String,
) {
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }
    val activeSeg by animateColorAsState(if (isDark) Color.White else Color(0xFF141416), MotionTokens.tweenFast())
    val inactiveSeg by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.16f) else Color.Black.copy(alpha = 0.10f),
        MotionTokens.tweenFast(),
    )
    val textMain by animateColorAsState(if (isDark) Color(0xFFF3F3F5) else Color(0xFF141416), MotionTokens.tweenFast())
    val textSub by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.48f) else Color.Black.copy(alpha = 0.42f),
        MotionTokens.tweenFast(),
    )
    val backBg by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.08f) else Color.Black.copy(alpha = 0.05f),
        MotionTokens.tweenFast(),
    )
    val backRim by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.14f) else Color.Black.copy(alpha = 0.08f),
        MotionTokens.tweenFast(),
    )

    Column(
        modifier = Modifier
            .widthIn(max = 460.dp)
            .fillMaxWidth()
            .padding(horizontal = 20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (showBack) {
                Box(
                    modifier = Modifier
                        .size(38.dp)
                        .clip(CircleShape)
                        .background(backBg, CircleShape)
                        .border(hairline, backRim, CircleShape)
                        .vetroClickable(
                            shape = CircleShape,
                            hoverColor = backBg,
                            pressColor = backRim,
                            pressedScale = 0.90f,
                            onClick = onBack,
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.ChevronLeft, contentDescription = "Back", tint = textMain, modifier = Modifier.size(22.dp))
                }
            } else {
                Spacer(Modifier.size(38.dp))
            }

            Row(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                for (i in 0 until totalSteps) {
                    val segColor by animateColorAsState(
                        targetValue = if (i <= stepIndex) activeSeg else inactiveSeg,
                        animationSpec = MotionTokens.tweenStandard(),
                    )
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .height(4.dp)
                            .clip(CircleShape)
                            .background(segColor)
                    )
                }
            }

            Spacer(Modifier.size(38.dp))
        }

        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = titlePrimary.uppercase(),
                color = textMain,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 0.8.sp,
            )
            Text(
                text = titleSecondary.uppercase(),
                color = textSub,
                fontSize = 11.sp,
                fontWeight = FontWeight.Medium,
                letterSpacing = 0.8.sp,
            )
        }
    }
}

@Composable
private fun OnboardingSwipeFooter(
    pageCount: Int,
    currentPage: Int,
    isDark: Boolean,
    swipeHint: String,
    ctaText: String,
    onPrev: () -> Unit,
    onNext: () -> Unit,
    onContinue: () -> Unit,
) {
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }

    val activeDot by animateColorAsState(if (isDark) Color.White else Color(0xFF141416), MotionTokens.tweenFast())
    val inactiveDot by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.22f) else Color.Black.copy(alpha = 0.16f),
        MotionTokens.tweenFast(),
    )
    val hintColor by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.48f) else Color.Black.copy(alpha = 0.45f),
        MotionTokens.tweenFast(),
    )
    val dockFill by animateColorAsState(
        if (isDark) Color(0xFF131417) else Color(0xFFFFFFFF),
        MotionTokens.tweenEmphasized(),
    )
    val dockRim by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.10f) else Color.Black.copy(alpha = 0.08f),
        MotionTokens.tweenEmphasized(),
    )
    val btnFill by animateColorAsState(
        if (isDark) Color.White else Color(0xFF141416),
        MotionTokens.tweenEmphasized(),
    )
    val btnText by animateColorAsState(
        if (isDark) Color(0xFF111214) else Color.White,
        MotionTokens.tweenEmphasized(),
    )

    Column(
        modifier = Modifier.widthIn(max = 460.dp).fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        // Pagination dots with spring-stretched active pill
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (i in 0 until pageCount) {
                val active = i == currentPage
                val width by animateDpAsState(
                    targetValue = if (active) 28.dp else 7.dp,
                    animationSpec = MotionTokens.springSurface(),
                    label = "dotWidth",
                )
                Box(
                    modifier = Modifier
                        .size(width = width, height = 7.dp)
                        .clip(CircleShape)
                        .background(if (active) activeDot else inactiveDot)
                )
            }
        }

        // Interactive "<  swipe to change  >" row
        Row(
            horizontalArrangement = Arrangement.spacedBy(18.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .vetroClickable(shape = CircleShape, pressedScale = 0.88f, onClick = onPrev),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.ChevronLeft, null, tint = hintColor, modifier = Modifier.size(18.dp))
            }
            Text(
                text = swipeHint,
                color = hintColor,
                fontSize = 13.sp,
                fontWeight = FontWeight.Normal,
            )
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .vetroClickable(shape = CircleShape, pressedScale = 0.88f, onClick = onNext),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.ChevronRight, null, tint = hintColor, modifier = Modifier.size(18.dp))
            }
        }

        // Docked rounded bottom CTA tray
        val trayShape = RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp, bottomStart = 20.dp, bottomEnd = 20.dp)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp)
                .clip(trayShape)
                .background(dockFill, trayShape)
                .border(hairline, dockRim, trayShape)
                .padding(horizontal = 16.dp, vertical = 14.dp),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(54.dp)
                    .clip(CircleShape)
                    .background(btnFill, CircleShape)
                    .vetroClickable(
                        shape = CircleShape,
                        hoverColor = if (isDark) Color.Black.copy(alpha = 0.06f) else Color.White.copy(alpha = 0.10f),
                        pressColor = if (isDark) Color.Black.copy(alpha = 0.12f) else Color.White.copy(alpha = 0.18f),
                        pressedScale = 0.97f,
                        onClick = onContinue,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = ctaText,
                    color = btnText,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
    }
}

@Composable
private fun LanguageSwipeStep(
    initialLang: String,
    isDark: Boolean,
    onContinue: (String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val options = remember {
        listOf(
            Triple("en", "En", "English"),
            Triple("ru", "Ru", "Русский"),
        )
    }
    val startPage = if (initialLang == "en") 0 else 1
    val pagerState = rememberPagerState(initialPage = startPage, pageCount = { options.size })
    val selectedCode = options[pagerState.currentPage].first
    val strings = if (selectedCode == "en") EnStrings else RuStrings
    val heroText = if (isDark) Color(0xFFF4F4F6) else Color(0xFF141416)
    val subText = if (isDark) Color.White.copy(alpha = 0.56f) else Color.Black.copy(alpha = 0.52f)

    OnboardingTopGlowBackdrop(isDark = isDark) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding()
                .padding(bottom = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            OnboardingHeaderBar(
                stepIndex = 0,
                totalSteps = 3,
                isDark = isDark,
                showBack = false,
                onBack = {},
                titlePrimary = if (selectedCode == "ru") "ВЫБОР ЯЗЫКА" else "CHOOSE LANGUAGE",
                titleSecondary = if (selectedCode == "ru") "LANGUAGE" else "ЯЗЫК",
            )

            HorizontalPager(
                state = pagerState,
                modifier = Modifier.weight(1f).widthIn(max = 520.dp).fillMaxWidth(),
            ) { page ->
                val (_, codeLabel, fullName) = options[page]
                val pageOffset = ((pagerState.currentPage - page) + pagerState.currentPageOffsetFraction).absoluteValue
                val scale = (1f - 0.10f * pageOffset).coerceIn(0.88f, 1f)
                val alpha = (1f - 0.55f * pageOffset).coerceIn(0.35f, 1f)

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .graphicsLayer {
                            scaleX = scale
                            scaleY = scale
                            this.alpha = alpha
                        },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Text(
                        text = codeLabel,
                        color = heroText,
                        fontSize = 124.sp,
                        lineHeight = 128.sp,
                        fontWeight = FontWeight.Black,
                        letterSpacing = (-4).sp,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(10.dp))
                    Text(
                        text = fullName,
                        color = subText,
                        fontSize = 22.sp,
                        fontWeight = FontWeight.Normal,
                    )
                }
            }

            OnboardingSwipeFooter(
                pageCount = options.size,
                currentPage = pagerState.currentPage,
                isDark = isDark,
                swipeHint = if (selectedCode == "en") "swipe to change" else "свайп для смены",
                ctaText = strings.continueBtn,
                onPrev = {
                    val next = (pagerState.currentPage - 1 + options.size) % options.size
                    scope.launch { pagerState.animateScrollToPage(next) }
                },
                onNext = {
                    val next = (pagerState.currentPage + 1) % options.size
                    scope.launch { pagerState.animateScrollToPage(next) }
                },
                onContinue = { onContinue(selectedCode) },
            )
        }
    }
}

@Composable
private fun ThemeSwipeStep(
    language: String,
    initialDark: Boolean,
    onBack: () -> Unit,
    onLiveThemeChange: (Boolean) -> Unit,
    onContinue: (Boolean) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val isRu = language != "en"
    val startPage = if (initialDark) 0 else 1
    val pagerState = rememberPagerState(initialPage = startPage, pageCount = { 2 })
    val isDark = pagerState.currentPage == 0

    LaunchedEffect(isDark) {
        onLiveThemeChange(isDark)
    }

    val heroText by animateColorAsState(if (isDark) Color(0xFFF4F4F6) else Color(0xFF141416), MotionTokens.tweenEmphasized())
    val subText by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.65f) else Color(0xFF141416).copy(alpha = 0.78f),
        MotionTokens.tweenEmphasized(),
    )
    val mutedText by animateColorAsState(
        if (isDark) Color.White.copy(alpha = 0.42f) else Color.Black.copy(alpha = 0.45f),
        MotionTokens.tweenEmphasized(),
    )

    OnboardingTopGlowBackdrop(isDark = isDark) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding()
                .padding(bottom = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            OnboardingHeaderBar(
                stepIndex = 1,
                totalSteps = 3,
                isDark = isDark,
                showBack = true,
                onBack = onBack,
                titlePrimary = if (isRu) "ВЫБОР ТЕМЫ" else "CHOOSE THEME",
                titleSecondary = if (isRu) "THEME" else "ТЕМА",
            )

            HorizontalPager(
                state = pagerState,
                modifier = Modifier.weight(1f).widthIn(max = 520.dp).fillMaxWidth(),
            ) { page ->
                val darkCard = page == 0
                val pageOffset = ((pagerState.currentPage - page) + pagerState.currentPageOffsetFraction).absoluteValue
                val scale = (1f - 0.10f * pageOffset).coerceIn(0.88f, 1f)
                val alpha = (1f - 0.55f * pageOffset).coerceIn(0.35f, 1f)

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .graphicsLayer {
                            scaleX = scale
                            scaleY = scale
                            this.alpha = alpha
                        },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    Icon(
                        imageVector = if (darkCard) Icons.Outlined.DarkMode else Icons.Outlined.LightMode,
                        contentDescription = null,
                        tint = heroText,
                        modifier = Modifier.size(66.dp),
                    )
                    Spacer(Modifier.height(14.dp))
                    Text(
                        text = if (darkCard) "DARK" else "LIGHT",
                        color = heroText,
                        fontSize = 72.sp,
                        lineHeight = 76.sp,
                        fontWeight = FontWeight.Black,
                        letterSpacing = 1.sp,
                    )
                    Spacer(Modifier.height(14.dp))
                    Text(
                        text = when {
                            darkCard && isRu -> "Тёмная тема"
                            !darkCard && isRu -> "Светлая тема"
                            darkCard -> "Dark Theme"
                            else -> "Light Theme"
                        },
                        color = subText,
                        fontSize = 20.sp,
                        fontWeight = FontWeight.Medium,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = if (darkCard) "Dark Theme" else "Light Theme",
                        color = mutedText,
                        fontSize = 13.sp,
                    )
                }
            }

            OnboardingSwipeFooter(
                pageCount = 2,
                currentPage = pagerState.currentPage,
                isDark = isDark,
                swipeHint = if (isRu) "свайп для смены" else "swipe to change",
                ctaText = if (isRu) RuStrings.continueBtn else EnStrings.continueBtn,
                onPrev = {
                    scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1) % 2) }
                },
                onNext = {
                    scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1) % 2) }
                },
                onContinue = { onContinue(isDark) },
            )
        }
    }
}

@Composable
private fun ConnectHeroStep(
    language: String,
    isDark: Boolean,
    hardware: HardwareSnapshot?,
    currentHostUrl: String,
    onBack: () -> Unit,
    onSelectInferenceHost: (autoStart: Boolean) -> Unit,
    onConnectRemoteClient: (hostUrl: String) -> Unit,
) {
    val strings = if (language == "en") EnStrings else RuStrings
    val canBeHost = isInferenceHostSupported()
    val heroBitmap = rememberOnboardingHeroBitmap()
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val hairline = with(density) { 1f.toDp() }

    // On Desktop user can toggle between Local Host (default) and Remote Client; on Android always Remote Client
    var desktopModeHost by remember { mutableStateOf(canBeHost) }
    var autoStart by remember { mutableStateOf(true) }
    var hostUrlInput by remember { mutableStateOf(currentHostUrl) }
    var showQrScanner by remember { mutableStateOf(false) }
    var pairingBusy by remember { mutableStateOf(false) }
    var statusError by remember { mutableStateOf<String?>(null) }

    val ground = if (isDark) Color(0xFF0B0C0E) else Color(0xFFFFFFFF)
    val textMain = if (isDark) Color(0xFFF3F3F5) else Color(0xFF141416)
    val textMuted = if (isDark) Color.White.copy(alpha = 0.50f) else Color.Black.copy(alpha = 0.48f)
    val fieldBg = if (isDark) Color(0xFF18191D) else Color(0xFFF3F4F6)
    val fieldRim = if (isDark) Color.White.copy(alpha = 0.14f) else Color.Black.copy(alpha = 0.10f)
    val primaryFill = if (isDark) Color.White else Color(0xFF141416)
    val primaryText = if (isDark) Color(0xFF111214) else Color.White
    val secondaryFill = if (isDark) Color(0xFF18191D) else Color(0xFFF3F4F6)

    fun handleScannedQr(raw: String) {
        showQrScanner = false
        val parsed = parsePairingInput(raw)
        if (parsed == null) {
            statusError = strings.qrInvalidCode
            return
        }
        hostUrlInput = parsed.lanUrl
        statusError = null

        if (parsed.oneTimeToken.isBlank()) {
            onConnectRemoteClient(parsed.lanUrl)
            return
        }

        pairingBusy = true
        scope.launch {
            val tempClient = VetroHostClient(parsed.lanUrl)
            val result = runCatching {
                tempClient.completePairing(
                    oneTimeToken = parsed.oneTimeToken,
                    appName = AppMeta.NAME,
                    deviceName = deviceDisplayName(),
                    publicKeyB64 = generateClientPublicKeyB64(),
                )
            }
            tempClient.close()
            pairingBusy = false
            result.onSuccess {
                onConnectRemoteClient(parsed.lanUrl)
            }.onFailure { err ->
                val hint = if (language == "en") {
                    "Check that LAN access is enabled on your PC and Windows Firewall allows port 11435."
                } else {
                    "Проверьте, что на ПК включён LAN-доступ и брандмауэр Windows разрешает порт 11435."
                }
                statusError = "${strings.pairingFailed}: ${err.message ?: parsed.lanUrl}\n$hint"
            }
        }
    }

    Box(modifier = Modifier.fillMaxSize().background(ground)) {
        BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
            val wideDesktop = maxWidth >= 860.dp

            if (wideDesktop) {
                // Desktop wide split: Cobalt Hero left, crisp Monochrome controls right
                Row(modifier = Modifier.fillMaxSize()) {
                    Box(
                        modifier = Modifier
                            .weight(1.05f)
                            .fillMaxHeight()
                            .padding(16.dp)
                            .clip(RoundedCornerShape(32.dp))
                            .background(Color(0xFF124AA3)),
                    ) {
                        HeroArtworkLayer(heroBitmap, language, onBack)
                    }
                    Column(
                        modifier = Modifier
                            .weight(0.95f)
                            .fillMaxHeight()
                            .verticalScroll(rememberScrollState())
                            .padding(horizontal = 36.dp, vertical = 40.dp),
                        verticalArrangement = Arrangement.Center,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        ConnectControlsBlock(
                            modifier = Modifier.widthIn(max = 420.dp).fillMaxWidth(),
                            language = language,
                            isDark = isDark,
                            canBeHost = canBeHost,
                            desktopModeHost = desktopModeHost,
                            onToggleMode = { desktopModeHost = it },
                            hardware = hardware,
                            autoStart = autoStart,
                            onAutoStartChange = { autoStart = it },
                            hostUrlInput = hostUrlInput,
                            onHostUrlChange = { hostUrlInput = it; statusError = null },
                            pairingBusy = pairingBusy,
                            statusError = statusError,
                            textMain = textMain,
                            textMuted = textMuted,
                            fieldBg = fieldBg,
                            fieldRim = fieldRim,
                            primaryFill = primaryFill,
                            primaryText = primaryText,
                            secondaryFill = secondaryFill,
                            hairline = hairline,
                            onStartHost = { onSelectInferenceHost(autoStart) },
                            onConnectManual = {
                                val clean = hostUrlInput.trim().trimEnd('/')
                                if (validHostAddress(clean)) {
                                    statusError = null
                                    onConnectRemoteClient(clean)
                                } else {
                                    statusError = strings.invalidAddressError
                                }
                            },
                            onOpenQr = { showQrScanner = true },
                        )
                    }
                }
            } else {
                // Mobile / Portrait layout: EXACT match to Mockup #2!
                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState()),
                ) {
                    val heroShape = RoundedCornerShape(bottomStart = 32.dp, bottomEnd = 32.dp)
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(390.dp)
                            .clip(heroShape)
                            .background(Color(0xFF124AA3)),
                    ) {
                        HeroArtworkLayer(heroBitmap, language, onBack)
                    }

                    ConnectControlsBlock(
                        modifier = Modifier
                            .fillMaxWidth()
                            .navigationBarsPadding()
                            .imePadding()
                            .padding(horizontal = 24.dp, vertical = 26.dp),
                        language = language,
                        isDark = isDark,
                        canBeHost = canBeHost,
                        desktopModeHost = desktopModeHost,
                        onToggleMode = { desktopModeHost = it },
                        hardware = hardware,
                        autoStart = autoStart,
                        onAutoStartChange = { autoStart = it },
                        hostUrlInput = hostUrlInput,
                        onHostUrlChange = { hostUrlInput = it; statusError = null },
                        pairingBusy = pairingBusy,
                        statusError = statusError,
                        textMain = textMain,
                        textMuted = textMuted,
                        fieldBg = fieldBg,
                        fieldRim = fieldRim,
                        primaryFill = primaryFill,
                        primaryText = primaryText,
                        secondaryFill = secondaryFill,
                        hairline = hairline,
                        onStartHost = { onSelectInferenceHost(autoStart) },
                        onConnectManual = {
                            val clean = hostUrlInput.trim().trimEnd('/')
                            if (validHostAddress(clean)) {
                                statusError = null
                                onConnectRemoteClient(clean)
                            } else {
                                statusError = strings.invalidAddressError
                            }
                        },
                        onOpenQr = { showQrScanner = true },
                    )
                }
            }
        }

        if (showQrScanner) {
            QrScannerOverlay(
                onScanned = ::handleScannedQr,
                onDismiss = { showQrScanner = false },
            )
        }
    }
}

@Composable
private fun BoxScope.HeroArtworkLayer(
    heroBitmap: androidx.compose.ui.graphics.ImageBitmap?,
    language: String,
    onBack: () -> Unit,
) {
    if (heroBitmap != null) {
        Image(
            bitmap = heroBitmap,
            contentDescription = null,
            contentScale = ContentScale.Crop,
            alignment = Alignment.BottomCenter,
            modifier = Modifier.fillMaxSize(),
        )
    }
    // Subtle top cobalt gradient so headline & subtitle always sit over crisp solid cobalt blue
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(
                Brush.verticalGradient(
                    0f to Color(0xCC0E4399),
                    0.42f to Color(0x880E4399),
                    0.66f to Color.Transparent,
                )
            )
    )

    Column(
        modifier = Modifier
            .align(Alignment.TopStart)
            .statusBarsPadding()
            .padding(horizontal = 24.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(CircleShape)
                .background(Color.White.copy(alpha = 0.16f), CircleShape)
                .vetroClickable(shape = CircleShape, pressedScale = 0.90f, onClick = onBack),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Rounded.ChevronLeft, contentDescription = "Back", tint = Color.White, modifier = Modifier.size(22.dp))
        }

        Text(
            text = "VETRO MIND.\nLOCAL AI.\nPOWERED BY PC.",
            color = Color.White,
            fontSize = 30.sp,
            lineHeight = 32.sp,
            fontWeight = FontWeight.Black,
            letterSpacing = (-0.8).sp,
        )
        Text(
            text = if (language == "en") {
                "Run open-source models on your PC, controlled directly from your phone. Seamless, private, instant."
            } else {
                "Запускайте открытые модели на ПК и управляйте ими со смартфона. Приватно и мгновенно."
            },
            color = Color.White.copy(alpha = 0.88f),
            fontSize = 12.sp,
            lineHeight = 16.sp,
            modifier = Modifier.widthIn(max = 265.dp),
        )
    }
}

@Composable
private fun ConnectControlsBlock(
    modifier: Modifier,
    language: String,
    isDark: Boolean,
    canBeHost: Boolean,
    desktopModeHost: Boolean,
    onToggleMode: (Boolean) -> Unit,
    hardware: HardwareSnapshot?,
    autoStart: Boolean,
    onAutoStartChange: (Boolean) -> Unit,
    hostUrlInput: String,
    onHostUrlChange: (String) -> Unit,
    pairingBusy: Boolean,
    statusError: String?,
    textMain: Color,
    textMuted: Color,
    fieldBg: Color,
    fieldRim: Color,
    primaryFill: Color,
    primaryText: Color,
    secondaryFill: Color,
    hairline: androidx.compose.ui.unit.Dp,
    onStartHost: () -> Unit,
    onConnectManual: () -> Unit,
    onOpenQr: () -> Unit,
) {
    val strings = if (language == "en") EnStrings else RuStrings

    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (canBeHost) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(CircleShape)
                    .background(fieldBg, CircleShape)
                    .border(hairline, fieldRim, CircleShape)
                    .padding(4.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                listOf(
                    true to (if (language == "en") "This PC (Host)" else "Этот ПК (Хост)"),
                    false to (if (language == "en") "Remote Client" else "Удалённый клиент"),
                ).forEach { (isHostTab, label) ->
                    val active = desktopModeHost == isHostTab
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .height(38.dp)
                            .clip(CircleShape)
                            .background(if (active) primaryFill else Color.Transparent, CircleShape)
                            .vetroClickable(shape = CircleShape, pressedScale = 0.97f, onClick = { onToggleMode(isHostTab) }),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = label,
                            color = if (active) primaryText else textMuted,
                            fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }

        if (canBeHost && desktopModeHost) {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = strings.roleHostTitle,
                    color = textMain,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = strings.roleHostSubtitle,
                    color = textMuted,
                    fontSize = 13.sp,
                    lineHeight = 19.sp,
                )
                if (hardware != null) {
                    val gpuLine = hardware.gpus.firstOrNull()?.let { "${it.name} (${it.vramTotalMb / 1024} GB)" } ?: "CPU"
                    Text(
                        text = "${hardware.ramTotalMb / 1024} GB RAM · $gpuLine",
                        color = textMain.copy(alpha = 0.78f),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
                VetroSwitchRow(
                    title = strings.roleHostAutoStart,
                    checked = autoStart,
                    onCheckedChange = onAutoStartChange,
                )
                Spacer(Modifier.height(4.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(54.dp)
                        .clip(CircleShape)
                        .background(primaryFill, CircleShape)
                        .vetroClickable(shape = CircleShape, pressedScale = 0.97f, onClick = onStartHost),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = strings.roleHostAction,
                        color = primaryText,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        } else {
            // Exact Mockup #2 controls: label + capsule URL input + White Connect pill + "ИЛИ" + Dark Scan QR pill
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Computer, null, tint = textMuted, modifier = Modifier.size(16.dp))
                Text(
                    text = if (language == "en") "Inference Host Address" else "Адрес Inference Host",
                    color = textMuted,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                )
            }

            // Sleek capsule text input
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp)
                    .clip(CircleShape)
                    .background(fieldBg, CircleShape)
                    .border(hairline, fieldRim, CircleShape)
                    .padding(horizontal = 20.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (hostUrlInput.isEmpty()) {
                    Text(
                        text = if (language == "en") "Host URL (http://192.168.1.x:11435)" else "URL хоста",
                        color = textMuted,
                        fontSize = 15.sp,
                    )
                }
                BasicTextField(
                    value = hostUrlInput,
                    onValueChange = onHostUrlChange,
                    singleLine = true,
                    textStyle = TextStyle(color = textMain, fontSize = 15.sp),
                    cursorBrush = SolidColor(textMain),
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            // High-contrast Primary Pill CTA ("Подключиться")
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(54.dp)
                    .clip(CircleShape)
                    .background(primaryFill, CircleShape)
                    .vetroClickable(
                        shape = CircleShape,
                        pressedScale = 0.97f,
                        enabled = !pairingBusy,
                        onClick = onConnectManual,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                if (pairingBusy) {
                    CircularProgressIndicator(modifier = Modifier.size(20.dp), strokeWidth = 2.dp, color = primaryText)
                } else {
                    Text(
                        text = strings.connect,
                        color = primaryText,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }

            // Centered "ИЛИ" / "OR" divider
            Text(
                text = if (language == "en") "OR" else "ИЛИ",
                color = textMuted,
                fontSize = 11.sp,
                fontWeight = FontWeight.Medium,
                letterSpacing = 1.sp,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(vertical = 2.dp),
            )

            // Sleek dark/tinted capsule Scan QR button
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(54.dp)
                    .clip(CircleShape)
                    .background(secondaryFill, CircleShape)
                    .border(hairline, fieldRim, CircleShape)
                    .vetroClickable(
                        shape = CircleShape,
                        hoverColor = fieldRim,
                        pressColor = fieldRim,
                        pressedScale = 0.97f,
                        enabled = !pairingBusy,
                        onClick = onOpenQr,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.QrCodeScanner, null, tint = textMain, modifier = Modifier.size(19.dp))
                    Text(
                        text = strings.scanQrAction,
                        color = textMain,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }

            if (statusError != null) {
                Text(
                    text = statusError,
                    color = Color(0xFFF87171),
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                )
            }
        }
    }
}
