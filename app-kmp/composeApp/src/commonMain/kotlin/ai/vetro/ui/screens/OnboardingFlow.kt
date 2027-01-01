package ai.vetro.ui.screens

import ai.vetro.ui.design.isNext
import ai.vetro.panoramaTransition
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.components.MindIcons
import ai.vetro.AppMeta
import ai.vetro.startVetroTunnel
import ai.vetro.newTunnelKey
import ai.vetro.finishTunnelPairing
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import ai.vetro.TUNNEL_ONLY_ADDRESS
import ai.vetro.isInferenceHostSupported
import ai.vetro.model.HardwareSnapshot
import ai.vetro.net.VetroHostClient
import ai.vetro.qr.QrScannerOverlay
import ai.vetro.qr.deviceDisplayName
import ai.vetro.qr.generateClientPublicKeyB64
import ai.vetro.qr.freshConnectionCode
import ai.vetro.qr.parsePairingInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalWindowInfo
import ai.vetro.ui.components.VetroSwitchRow
import ai.vetro.ui.components.rememberOnboardingHeroBitmap
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.motion.easyPageFling
import ai.vetro.ui.motion.vetroClickable
import ai.vetro.hostOrigin
import ai.vetro.hostFailureHint
import ai.vetro.ui.components.heroFont
import androidx.compose.animation.*
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.animation.AnimatedContent
import ai.vetro.ui.theme.VetroSky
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
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.LightMode
import ai.vetro.ui.design.CircularProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.BiasAlignment
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.Constraints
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
 * 1) Language: swipeable giant "En" / "Ru" over obsidian/white + cool top glow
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
    onConnectRemoteClient: (hostUrl: String, token: String, tunnel: String) -> Unit,
    onEnterAlone: () -> Unit,
) {
    var step by remember { mutableStateOf(initialStep) }
    var chosenLang by remember { mutableStateOf(if (initialLanguage == "en") "en" else "ru") }
    var chosenDark by remember { mutableStateOf(initialDarkTheme) }

    val next = isNext
    val steps: @Composable () -> Unit = { AnimatedContent(
        targetState = step,
        transitionSpec = {
            val direction = if (targetState.ordinal > initialState.ordinal) 1 else -1
            if (next) panoramaTransition(direction > 0) else
            slideInHorizontally(MotionTokens.springObject()) { it * direction } togetherWith
                slideOutHorizontally(MotionTokens.springSurface()) { -it * direction }
        },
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
                onEnterAlone = onEnterAlone,
            )
        }
    } }
    if (next) {
        val back = { if (step != OnboardingStep.Language) step = OnboardingStep.entries[step.ordinal - 1] }
        ai.vetro.PageBack(step != OnboardingStep.Language, back)
        NextOnboardingStage(step, chosenDark, chosenLang == "en", back) { steps() }
    } else steps()
}

@Composable
private fun OnboardingTopGlowBackdrop(
    isDark: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable BoxScope.() -> Unit,
) {
    val bgColor by animateColorAsState(
        targetValue = if (isDark) Color(0xFF0F0F10) else Color(0xFFFFFFFF),
        animationSpec = MotionTokens.tweenEmphasized(),
        label = "onboardBg",
    )
    val glowPrimary by animateColorAsState(
        targetValue = if (isDark) VetroSky.Dark else VetroSky.Light,
        animationSpec = MotionTokens.tweenEmphasized(),
        label = "glowPrimary",
    )
    val glowSecondary by animateColorAsState(
        targetValue = if (isDark) VetroSky.Slate else VetroSky.Mist,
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
        verticalArrangement = spacedBy(18.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = spacedBy(14.dp),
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
                    Icon(MindIcons.Left, contentDescription = "Back", tint = textMain, modifier = Modifier.size(22.dp))
                }
            } else {
                Spacer(Modifier.size(38.dp))
            }

            Row(
                modifier = Modifier.weight(1f),
                horizontalArrangement = spacedBy(7.dp),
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
            verticalArrangement = spacedBy(2.dp),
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
        verticalArrangement = spacedBy(18.dp),
    ) {
        // Pagination dots with spring-stretched active pill
        Row(
            horizontalArrangement = spacedBy(8.dp),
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

        // Touch devices swipe; on a PC the big arrows beside the pager do the work.
        if (!isInferenceHostSupported()) Row(
            horizontalArrangement = spacedBy(18.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .vetroClickable(shape = CircleShape, pressedScale = 0.88f, onClick = onPrev),
                contentAlignment = Alignment.Center,
            ) {
                Icon(MindIcons.Left, null, tint = hintColor, modifier = Modifier.size(18.dp))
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
                Icon(MindIcons.Right, null, tint = hintColor, modifier = Modifier.size(18.dp))
            }
        } else Text(text = swipeHint, color = hintColor, fontSize = 13.sp)

        // The call-to-action floats on its own: no gray tray behind it.
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 28.dp, vertical = 8.dp),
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

private fun swipeHintText(ru: Boolean): String = when {
    isInferenceHostSupported() -> if (ru) "стрелки по бокам меняют вариант" else "use the side arrows to change"
    ru -> "свайп для смены"
    else -> "swipe to change"
}

/** Big round arrows at both edges of a pager: a mouse cannot swipe, so a PC needs something to press. */
@Composable
private fun BoxScope.PagerSideArrows(isDark: Boolean, visible: Boolean, onPrev: () -> Unit, onNext: () -> Unit) {
    if (!isInferenceHostSupported() || !visible) return
    val fill = if (isDark) Color.White.copy(alpha = 0.10f) else Color.Black.copy(alpha = 0.06f)
    val tint = if (isDark) Color.White else Color(0xFF141416)
    @Composable fun arrow(icon: androidx.compose.ui.graphics.vector.ImageVector, align: Alignment, click: () -> Unit) {
        Box(
            Modifier.align(align).padding(horizontal = 28.dp).size(72.dp).clip(CircleShape).background(fill, CircleShape)
                .vetroClickable(shape = CircleShape, pressedScale = 0.9f, onClick = click),
            contentAlignment = Alignment.Center,
        ) { Icon(icon, null, tint = tint, modifier = Modifier.size(34.dp)) }
    }
    arrow(MindIcons.Left, Alignment.CenterStart, onPrev)
    arrow(MindIcons.Right, Alignment.CenterEnd, onNext)
}

@Composable
private fun LanguageSwipeStep(
    initialLang: String,
    isDark: Boolean,
    onContinue: (String) -> Unit,
) {
    if (isNext) return NextLanguageStep(initialLang, onContinue)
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

            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            HorizontalPager(
                state = pagerState,
                flingBehavior = easyPageFling(pagerState),
                modifier = Modifier.widthIn(max = 520.dp).fillMaxWidth(),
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
            PagerSideArrows(isDark, pagerState.currentPage > 0 || options.size > 1,
                onPrev = { scope.launch { pagerState.animateScrollToPage((pagerState.currentPage - 1 + options.size) % options.size) } },
                onNext = { scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1) % options.size) } })
            }

            OnboardingSwipeFooter(
                pageCount = options.size,
                currentPage = pagerState.currentPage,
                isDark = isDark,
                swipeHint = swipeHintText(selectedCode != "en"),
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
    if (isNext) return NextThemeStep(language == "en", initialDark, onLiveThemeChange, onContinue)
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

            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            HorizontalPager(
                state = pagerState,
                flingBehavior = easyPageFling(pagerState),
                modifier = Modifier.widthIn(max = 520.dp).fillMaxWidth(),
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
            PagerSideArrows(isDark, true,
                onPrev = { scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1) % 2) } },
                onNext = { scope.launch { pagerState.animateScrollToPage((pagerState.currentPage + 1) % 2) } })
            }

            OnboardingSwipeFooter(
                pageCount = 2,
                currentPage = pagerState.currentPage,
                isDark = isDark,
                swipeHint = swipeHintText(isRu),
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
    onConnectRemoteClient: (hostUrl: String, token: String, tunnel: String) -> Unit,
    onEnterAlone: () -> Unit,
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

    val ground = if (isDark) Color(0xFF0F0F10) else Color(0xFFFFFFFF)
    val textMain = if (isDark) Color(0xFFF3F3F5) else Color(0xFF141416)
    val textMuted = if (isDark) Color.White.copy(alpha = 0.50f) else Color.Black.copy(alpha = 0.48f)
    val fieldBg = if (isDark) Color(0xFF202021) else Color(0xFFF3F4F6)
    val fieldRim = if (isDark) Color.White.copy(alpha = 0.14f) else Color.Black.copy(alpha = 0.10f)
    val primaryFill = if (isDark) Color.White else Color(0xFF141416)
    val primaryText = if (isDark) Color(0xFF111214) else Color.White
    val secondaryFill = if (isDark) Color(0xFF1A1A1B) else Color(0xFFF3F4F6)

    fun connect(raw: String, scanned: Boolean) {
        if (pairingBusy) return
        showQrScanner = false
        val parsed = parsePairingInput(raw)
        // A code with routes (the bot, or the LAN address) goes through the native tunnel proxy behind one loopback port.
        val tunnelPort = parsed?.tunnelJson?.takeIf { it.isNotBlank() }?.let(::startVetroTunnel)?.takeIf { it > 0 }
        val origin = if (tunnelPort != null) "http://127.0.0.1:$tunnelPort"
        else parsed?.lanUrl ?: if (scanned) null else hostOrigin(raw)
        if (origin == null) {
            statusError = if (scanned) strings.qrInvalidCode else strings.invalidAddressError
            return
        }
        // A connection code has no address worth showing; what was typed stays.
        if (parsed?.lanUrl != TUNNEL_ONLY_ADDRESS) {
            hostUrlInput = if (raw.trim().equals("usb", true)) "usb" else parsed?.lanUrl ?: origin
        }
        pairingBusy = true
        statusError = null
        scope.launch {
            var probe = VetroHostClient(origin)
            try {
                probe.health()
                var token = ""
                var tunnel = parsed?.tunnelJson.orEmpty()
                var live: String = origin
                if (parsed != null && parsed.oneTimeToken.isNotBlank()) {
                    val record = probe.completePairing(
                        parsed.oneTimeToken, AppMeta.NAME, deviceDisplayName(),
                        newTunnelKey() ?: generateClientPublicKeyB64(),
                    )
                    token = record.accessToken.orEmpty()
                    probe.close()
                    val hostPublic = record.tgPublicKey
                    // Through Telegram the access comes only under a new key; without one the code would stay as good as it.
                    check(hostPublic != null || parsed.lanUrl != TUNNEL_ONLY_ADDRESS) { "the host gave no key of its own" }
                    if (hostPublic != null) {
                        // From here on the link uses a key the connection code does not reveal.
                        val finished = Json.parseToJsonElement(
                            checkNotNull(finishTunnelPairing(tunnel, hostPublic, record.tgSealedToken.orEmpty()))
                        ).jsonObject
                        tunnel = finished.getValue("tunnel").jsonPrimitive.content
                        token = finished.getValue("access_token").jsonPrimitive.content
                        live = "http://127.0.0.1:${startVetroTunnel(tunnel)}"
                    }
                    probe = VetroHostClient(live, token)
                }
                probe.getSettings()
                onConnectRemoteClient(parsed?.lanUrl ?: origin, token, tunnel)
            } catch (cancel: kotlinx.coroutines.CancellationException) {
                throw cancel
            } catch (err: Exception) {
                statusError = if (parsed?.oneTimeToken?.isNotBlank() == true && err is IllegalStateException)
                    strings.pairingFailed + " · " + (if (language == "en") "Refresh the QR code." else "Обновите QR-код на ПК.")
                else hostFailureHint(origin, language, err)
            } finally {
                probe.close()
                pairingBusy = false
            }
        }
    }

    // A code copied on another device or from the host is offered at once. The clipboard is readable only while
    // the window has focus, so it is looked at again each time the user comes back.
    val clipboard = LocalClipboardManager.current
    val windowFocused = LocalWindowInfo.current.isWindowFocused
    var clipboardCode by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(windowFocused) {
        if (windowFocused) clipboardCode = freshConnectionCode(clipboard.getText()?.text, System.currentTimeMillis())
    }
    val pasteCode: (() -> Unit)? = clipboardCode?.let { code -> { connect(code, false) } }

    if (isNext) return Box(Modifier.fillMaxSize()) {
        NextConnectStep(language == "en", canBeHost, desktopModeHost, { desktopModeHost = it },
            hardware?.let { pc -> "${pc.ramTotalMb / 1024} GB RAM · " + (pc.gpus.firstOrNull()?.let { "${it.name} (${it.vramTotalMb / 1024} GB)" } ?: "CPU") },
            autoStart, { autoStart = it }, { onSelectInferenceHost(autoStart) },
            hostUrlInput, { hostUrlInput = it; statusError = null }, pairingBusy, statusError, { connect(hostUrlInput, false) },
            { connect("usb", false) }.takeIf { !canBeHost && !hostUrlInput.equals("usb", true) }, { showQrScanner = true }, pasteCode, onEnterAlone)
        if (showQrScanner) QrScannerOverlay(onScanned = { connect(it, true) }, onDismiss = { showQrScanner = false })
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
                            .background(HeroDusk),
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
                            onConnectManual = { connect(hostUrlInput, false) },
                            onConnectUsb = { connect("usb", false) },
                            onOpenQr = { showQrScanner = true },
                            onEnterAlone = onEnterAlone,
                            onPasteCode = pasteCode,
                        )
                    }
                }
            } else {
                val tall = maxHeight
                val heroShape = RoundedCornerShape(bottomStart = 32.dp, bottomEnd = 32.dp)
                HeroOverControls(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).heightIn(min = tall), hero = {
                    Box(Modifier.fillMaxSize().clip(heroShape).background(HeroDusk)) { HeroArtworkLayer(heroBitmap, language, onBack) }
                }, controls = {
                    ConnectControlsBlock(
                        modifier = Modifier
                            .fillMaxWidth()
                            .navigationBarsPadding()
                            .imePadding()
                            .padding(horizontal = 24.dp, vertical = 16.dp),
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
                        onConnectManual = { connect(hostUrlInput, false) },
                            onConnectUsb = { connect("usb", false) },
                        onOpenQr = { showQrScanner = true },
                        onEnterAlone = onEnterAlone,
                        onPasteCode = pasteCode,
                    )
                })
            }
        }

        if (showQrScanner) {
            QrScannerOverlay(
                onScanned = { connect(it, true) },
                onDismiss = { showQrScanner = false },
            )
        }
    }
}

/** The colour of the picture's sky, for the moment before it is there and for the veil under the words. */
private val HeroDusk = Color(0xFF2A3346)

/** How long the scan button is held to go into the app with no computer. Nothing on the screen tells about it. */
internal const val HOLD_TO_ENTER_MS = 10_000L

/**
 * A press of [HOLD_TO_ENTER_MS] does [act]; a shorter one stays an ordinary click. It only watches the finger and lets
 * it wander, and takes the release after the long press for itself, so that the click does not follow.
 */
@Composable
internal fun Modifier.heldLong(enabled: Boolean, act: () -> Unit): Modifier {
    val now by rememberUpdatedState(act)
    val haptic = LocalHapticFeedback.current
    return if (!enabled) this else pointerInput(Unit) {
        awaitEachGesture {
            val finger = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial).id
            val released = withTimeoutOrNull(HOLD_TO_ENTER_MS) {
                while (awaitPointerEvent(PointerEventPass.Initial).changes.any { it.id == finger && it.pressed }) Unit
                true
            }
            if (released == null) {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                now()
                do {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    event.changes.forEach { it.consume() }
                } while (event.changes.any { it.pressed })
            }
        }
    }
}

/** The picture above, the controls below: it fills exactly what they leave, and only a screen too low for both is scrolled. */
@Composable
private fun HeroOverControls(modifier: Modifier, hero: @Composable () -> Unit, controls: @Composable () -> Unit) =
    Layout({ Box { hero() }; Box { controls() } }, modifier) { parts, limits ->
        val below = parts[1].measure(Constraints.fixedWidth(limits.maxWidth))
        val rest = (limits.minHeight - below.height).coerceAtLeast(184.dp.roundToPx())
        val above = parts[0].measure(Constraints.fixed(limits.maxWidth, rest))
        layout(limits.maxWidth, rest + below.height) {
            above.place(0, 0)
            below.place(0, rest)
        }
    }

@Composable
private fun BoxScope.HeroArtworkLayer(
    heroBitmap: androidx.compose.ui.graphics.ImageBitmap?,
    language: String,
    onBack: () -> Unit,
) {
    BoxWithConstraints(Modifier.fillMaxSize().background(HeroDusk)) {
        // The picture takes what the controls leave, so the words follow its height.
        val headline = when {
            maxHeight < 250.dp -> 26
            maxHeight < 360.dp || maxWidth < 340.dp -> 34
            maxHeight < 480.dp -> 42
            else -> 47
        }
        if (heroBitmap != null) Image(bitmap = heroBitmap, contentDescription = null, contentScale = ContentScale.Crop,
            // The house with the lit window stays in view at any ratio.
            alignment = BiasAlignment(.4f, .72f), modifier = Modifier.fillMaxSize())
        Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0f to HeroDusk.copy(.72f), .55f to HeroDusk.copy(.30f), .8f to Color.Transparent)))
        Column(Modifier.statusBarsPadding().padding(start = 24.dp, end = 12.dp, top = 52.dp).widthIn(max = 340.dp)) {
            Text("VETRO MIND.\nLOCAL AI.\nPOWERED BY PC.", color = Color.White, fontFamily = heroFont(),
                fontSize = headline.sp, lineHeight = (headline * .98f).sp, letterSpacing = .1.sp)
            if (headline >= 42) Text(
                if (language == "en") "Run open-source models on your PC. Control them from your phone."
                else "Запускайте модели на компьютере и управляйте ими с телефона.",
                color = Color.White, fontSize = 12.sp, lineHeight = 15.sp,
                modifier = Modifier.padding(top = 5.dp).widthIn(max = 242.dp))
        }
        Box(Modifier.statusBarsPadding().padding(start = 12.dp, top = 2.dp).size(44.dp)
            .vetroClickable(shape = CircleShape, pressColor = Color.White.copy(.15f), onClick = onBack),
            contentAlignment = Alignment.Center) {
            Icon(MindIcons.Left, if (language=="en") "Back" else "Назад",
                tint = Color.White, modifier = Modifier.size(23.dp))
        }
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
    onConnectUsb: () -> Unit,
    onOpenQr: () -> Unit,
    onEnterAlone: () -> Unit,
    onPasteCode: (() -> Unit)? = null,
) {
    val strings = if (language == "en") EnStrings else RuStrings

    Column(
        modifier = modifier,
        verticalArrangement = spacedBy(12.dp),
    ) {
        if (canBeHost) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(CircleShape)
                    .background(fieldBg, CircleShape)
                    .border(hairline, fieldRim, CircleShape)
                    .padding(4.dp),
                horizontalArrangement = spacedBy(4.dp),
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
            Column(verticalArrangement = spacedBy(12.dp)) {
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
            Text(
                if (language == "en") "Open \"Connect a device\" on the PC, then scan its code or paste it here."
                else "Откройте на ПК «Подключение устройства», затем отсканируйте код или вставьте его сюда.",
                color = textMuted, fontSize = 13.sp, lineHeight = 18.sp,
            )
            val focus = LocalFocusManager.current
            var focused by remember { mutableStateOf(false) }
            val outline by animateColorAsState(if (focused) textMain.copy(.72f) else fieldRim,
                MotionTokens.springSurface(), label = "hostOutline")
            AnimatedVisibility(onPasteCode != null && !pairingBusy,
                enter = expandVertically(MotionTokens.springSurface()) + fadeIn(),
                exit = shrinkVertically(MotionTokens.springExit()) + fadeOut()) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(50.dp)
                        .clip(CircleShape)
                        .background(fieldBg, CircleShape)
                        .border(hairline, textMain.copy(.72f), CircleShape)
                        .vetroClickable(shape = CircleShape, pressedScale = 0.97f, onClick = { onPasteCode?.invoke() }),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        if (language == "en") "Paste the copied code and connect" else "Вставить скопированный код и подключиться",
                        color = textMain, fontSize = 14.sp, fontWeight = FontWeight.SemiBold,
                        maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(50.dp)
                    .clip(CircleShape)
                    .background(fieldBg, CircleShape)
                    .border(hairline, outline, CircleShape)
                    .padding(horizontal = 20.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (hostUrlInput.isEmpty()) {
                    Text(
                        text = if (language == "en") "Connection code or host URL" else "Код подключения или URL хоста",
                        color = textMuted,
                        fontSize = 15.sp,
                    )
                }
                ai.vetro.ui.components.SpringyBasicTextField(
                    value = hostUrlInput,
                    onValueChange = onHostUrlChange,
                    enabled = !pairingBusy,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { focus.clearFocus(); onConnectManual() }),
                    singleLine = true,
                    textStyle = TextStyle(color = textMain, fontSize = 15.sp),
                    cursorBrush = SolidColor(textMain),
                    modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused },
                )
            }

            AnimatedVisibility(statusError != null, enter = expandVertically(MotionTokens.springSurface()) + fadeIn(),
                exit = shrinkVertically(MotionTokens.springExit()) + fadeOut()) {
                Column(verticalArrangement = spacedBy(6.dp)) {
                    Text(statusError.orEmpty(), color = if (isDark) Color(0xFFFFBCAB) else Color(0xFF9E3120),
                        fontSize = 13.sp, lineHeight = 18.sp)
                    if (!canBeHost && !hostUrlInput.equals("usb", true)) {
                        ai.vetro.ui.motion.MotionTextButton(onClick = onConnectUsb) {
                            Text(if (language == "en") "Try USB" else "Подключиться по USB", color = textMain)
                        }
                    }
                }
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
                        onClick = { focus.clearFocus(); onConnectManual() },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                if (pairingBusy) {
                    CircularProgressIndicator(modifier = Modifier.size(20.dp), strokeWidth = 2.dp, color = primaryText)
                } else {
                    Text(
                        text = if (language == "en") "Connect" else "Подключиться",
                        color = primaryText,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }

            Row(Modifier.fillMaxWidth().height(22.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = spacedBy(12.dp)) {
                Box(Modifier.weight(1f).height(hairline).background(fieldRim))
                Text(if (language == "en") "or" else "или", color = textMuted, fontSize = 12.sp)
                Box(Modifier.weight(1f).height(hairline).background(fieldRim))
            }

            // Sleek dark/tinted capsule Scan QR button
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(54.dp)
                    .heldLong(!pairingBusy, onEnterAlone)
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
                    horizontalArrangement = spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(MindIcons.Scan, null, tint = textMain, modifier = Modifier.size(19.dp))
                    Text(
                        text = strings.scanQrAction,
                        color = textMain,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }


        }
    }
}
