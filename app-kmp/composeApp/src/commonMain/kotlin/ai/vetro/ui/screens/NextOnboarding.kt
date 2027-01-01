package ai.vetro.ui.screens

import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.Orb
import ai.vetro.ui.components.SpringyOutlinedField
import ai.vetro.ui.components.VetroSwitchRow
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.LocalSceneryControl
import ai.vetro.ui.design.NextButton
import ai.vetro.ui.design.NextSegments
import ai.vetro.ui.design.PaneShape
import ai.vetro.ui.design.Scenery
import ai.vetro.ui.design.Sight
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.TextRole
import ai.vetro.ui.design.VetroDesign
import ai.vetro.ui.design.Weight
import ai.vetro.ui.design.entering
import ai.vetro.ui.design.lerp
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.pane
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.i18n.EnStrings
import ai.vetro.ui.i18n.RuStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.VetroAtmosphericCanvas
import ai.vetro.ui.theme.VetroTheme
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.floor
import androidx.compose.ui.graphics.lerp as mix

/** Where the camera stands at each of the three steps: it comes up to the headland with the house. */
private val stops = listOf(Sight(.18f, .50f), Sight(.27f, .46f), Sight(.34f, .42f))

/**
 * The three first steps of the new design stand on one landscape: the camera goes along it from step to step, the time
 * of day is the chosen theme, and the house is dark for as long as no computer has been found.
 */
@Composable
internal fun NextOnboardingStage(step: OnboardingStep, dark: Boolean, en: Boolean, back: () -> Unit, content: @Composable () -> Unit) {
    val scenery = remember { Scenery() }
    val way = remember { Animatable(step.ordinal.toFloat()) }
    LaunchedEffect(step) { way.animateTo(step.ordinal.toFloat(), MotionTokens.camera()) }
    LaunchedEffect(step) { scenery.lamp.animateTo(if (step == OnboardingStep.Connect) .12f else .62f, MotionTokens.camera()) }
    val look = remember(scenery) {
        {
            val left = floor(way.value).toInt().coerceIn(0, stops.lastIndex - 1)
            lerp(stops[left], stops[left + 1], way.value - left)
        }
    }
    SideEffect { scenery.sight = look }
    VetroTheme(dark, VetroDesign.Next) {
        CompositionLocalProvider(LocalSceneryControl provides scenery) {
            VetroAtmosphericCanvas {
                content()
                // The way back and the count of steps stay where they are while the pages change under them.
                Box(Modifier.align(Alignment.TopCenter).safeDrawingPadding().padding(16.dp).widthIn(max = 560.dp).fillMaxWidth().height(48.dp)) {
                    if (step != OnboardingStep.Language) Orb(MindIcons.Left, if (en) "Back" else "Назад", Modifier.align(Alignment.CenterStart), onClick = back)
                    StepDots(step, en, Modifier.align(Alignment.Center))
                }
            }
        }
    }
}

/** The long dot is this step; it runs on to the next one and the others make room for it. */
@Composable
private fun StepDots(step: OnboardingStep, en: Boolean, modifier: Modifier) {
    val tones = LocalDesignTones.current
    val at by animateFloatAsState(step.ordinal.toFloat(), MotionTokens.glide(), label = "stepDot")
    val count = OnboardingStep.entries.size
    Canvas(modifier.size(56.dp, 8.dp).semantics {
        contentDescription = if (en) "Step ${step.ordinal + 1} of $count" else "Шаг ${step.ordinal + 1} из $count"
    }) {
        var x = 0f
        repeat(count) { i ->
            val near = (1f - abs(at - i)).coerceAtLeast(0f)
            val width = (8f + 16f * near).dp.toPx()
            drawRoundRect(mix(tones.main[60], tones.ink, near.coerceAtMost(1f)), Offset(x, 0f), Size(width, size.height), CornerRadius(size.height / 2f))
            x += width + 8.dp.toPx()
        }
    }
}

/** One step: the question in the sky, the landscape open in the middle, the answer and the one main button below. */
@Composable
private fun NextOnboardingPage(title: String, note: String?, content: @Composable ColumnScope.() -> Unit) =
    BoxWithConstraints(Modifier.fillMaxSize().safeDrawingPadding().imePadding()) {
        val tones = LocalDesignTones.current
        val tall = maxHeight
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).heightIn(min = tall).padding(16.dp),
            Arrangement.SpaceBetween, Alignment.CenterHorizontally) {
            Column(Modifier.padding(top = 72.dp, bottom = 24.dp).widthIn(max = 480.dp).fillMaxWidth(),
                spacedBy(8.dp), Alignment.CenterHorizontally) {
                Text(title, Modifier.entering(0), tones.ink, TextRole.Display.size, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                if (note != null) Text(note, Modifier.entering(1), tones.ink, TextRole.Body.size, textAlign = TextAlign.Center)
            }
            Column(Modifier.widthIn(max = 480.dp).fillMaxWidth().entering(2).pane(PaneShape).padding(16.dp), spacedBy(16.dp), content = content)
        }
    }

@Composable
private fun MainButton(text: String, enabled: Boolean = true, act: () -> Unit) =
    NextButton(text, act, Modifier.fillMaxWidth(), null, enabled, 48.dp, Weight.Action)

@Composable
internal fun NextLanguageStep(initial: String, done: (String) -> Unit) {
    val codes = listOf("ru", "en")
    var index by remember { mutableIntStateOf(codes.indexOf(initial).coerceAtLeast(0)) }
    val en = codes[index] == "en"
    // The second line is for those who cannot read the first one.
    NextOnboardingPage(if (en) "Choose your language" else "Выберите язык", if (en) "Выберите язык" else "Choose your language") {
        NextSegments(2, index, { index = it }) { listOf("Русский", "English")[it] }
        MainButton((if (en) EnStrings else RuStrings).continueBtn) { done(codes[index]) }
    }
}

@Composable
internal fun NextThemeStep(en: Boolean, initialDark: Boolean, change: (Boolean) -> Unit, done: (Boolean) -> Unit) {
    var index by remember { mutableIntStateOf(if (initialDark) 1 else 0) }
    LaunchedEffect(index) { change(index == 1) }
    NextOnboardingPage(if (en) "Choose a theme" else "Выберите тему", null) {
        NextSegments(2, index, { index = it }) { (if (en) listOf("Light", "Dark") else listOf("Светлая", "Тёмная"))[it] }
        MainButton((if (en) EnStrings else RuStrings).continueBtn) { done(index == 1) }
    }
}

@Composable
internal fun NextConnectStep(
    en: Boolean,
    /** Only a computer can run the models itself; a phone always connects to one. */
    canBeHost: Boolean, host: Boolean, onHost: (Boolean) -> Unit,
    hardware: String?, autoStart: Boolean, onAutoStart: (Boolean) -> Unit, startHost: () -> Unit,
    address: String, onAddress: (String) -> Unit, busy: Boolean, error: String?,
    connect: () -> Unit, connectUsb: (() -> Unit)?, scan: () -> Unit, paste: (() -> Unit)?, enterAlone: () -> Unit,
) {
    val strings = if (en) EnStrings else RuStrings
    val tones = LocalDesignTones.current
    val here = canBeHost && host
    NextOnboardingPage(
        if (here) strings.roleHostTitle else if (en) "Connect your computer" else "Подключите компьютер",
        if (here) strings.roleHostSubtitle
        else if (en) "Open \"Connect a device\" on the PC, then scan its code or paste it here."
        else "Откройте на ПК «Подключение устройства», затем отсканируйте код или вставьте его сюда.",
    ) {
        if (canBeHost) NextSegments(2, if (host) 0 else 1, { onHost(it == 0) }) {
            (if (en) listOf("This PC", "Another PC") else listOf("Этот ПК", "Другой ПК"))[it]
        }
        if (here) {
            if (hardware != null) Text(hardware, color = tones.inkSoft, fontSize = TextRole.Caption.size)
            VetroSwitchRow(title = strings.roleHostAutoStart, checked = autoStart, onCheckedChange = onAutoStart)
            MainButton(strings.roleHostAction, act = startHost)
        } else {
            val focus = LocalFocusManager.current
            Unfolding(paste != null && !busy) {
                NextButton(if (en) "Paste the copied code" else "Вставить скопированный код", { paste?.invoke() }, Modifier.fillMaxWidth(), MindIcons.Copy, true, 48.dp, Weight.Tonal)
            }
            SpringyOutlinedField(address, onAddress, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true, isError = error != null,
                placeholder = { Text(if (en) "Code or host address" else "Код или адрес хоста") },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false, imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { focus.clearFocus(); connect() }))
            Unfolding(error != null) {
                Column(verticalArrangement = spacedBy(8.dp)) {
                    Text(error.orEmpty(), color = tones.ink, fontSize = TextRole.Caption.size)
                    if (connectUsb != null) NextButton(if (en) "Try USB" else "Подключиться по USB", connectUsb, Modifier, null, !busy, 32.dp, Weight.Quiet)
                }
            }
            MainButton(if (busy) { if (en) "Connecting…" else "Подключаюсь…" } else if (en) "Connect" else "Подключиться", !busy) { focus.clearFocus(); connect() }
            NextButton(strings.scanQrAction, scan, Modifier.fillMaxWidth().heldLong(!busy, enterAlone), MindIcons.Scan, !busy, 48.dp, Weight.Quiet)
        }
    }
}

/** Something that is there only at times: it opens its own room on a spring and takes it back faster. */
@Composable
private fun ColumnScope.Unfolding(open: Boolean, content: @Composable () -> Unit) = AnimatedVisibility(open,
    enter = expandVertically(MotionTokens.present()) + fadeIn(MotionTokens.easeEnter()),
    exit = shrinkVertically(MotionTokens.retire()) + fadeOut(MotionTokens.easeExit())) { content() }
