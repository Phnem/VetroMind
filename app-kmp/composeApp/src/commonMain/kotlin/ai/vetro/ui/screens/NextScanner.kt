package ai.vetro.ui.screens

import ai.vetro.FullScreenDialog
import androidx.compose.ui.graphics.Color
import ai.vetro.PageBackGesture
import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.SpringyOutlinedField
import ai.vetro.ui.components.VetroPrimaryButton
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.NightTones
import ai.vetro.ui.design.RoundedCornerShape
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.pressable
import ai.vetro.ui.i18n.vetroStrings
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ImageSearch
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/**
 * Scanning a code. The page covers itself and opens like an iris onto the camera: the frame arrives on a spring, the words
 * come in from the edges, and leaving takes the same way back; [found] is told the code once the page is there again.
 * A code read from a saved picture comes as [fromPicture] and leaves the same way.
 * Compose cannot blur what a camera shows, so the plates over it are honest dark ones, by day and by night.
 */
@Composable
internal fun NextScanner(
    title: String, hint: String, closeLabel: String, found: (String) -> Unit, close: () -> Unit,
    pictureLabel: String, openPicture: () -> Unit, fromPicture: String?,
    camera: @Composable (found: (String) -> Unit) -> Unit,
) {
    val cover = LocalDesignTones.current.page
    val tones = NightTones
    val scope = rememberCoroutineScope()
    val tell by rememberUpdatedState(found)
    val finish by rememberUpdatedState(close)
    /** The page below under its cover, the cover over the camera, and the place of the frame. */
    val shade = remember { Animatable(0f) }
    val light = remember { Animatable(0f) }
    val iris = remember { Animatable(0f) }
    val pulled = remember { Animatable(0f) }
    var filming by remember { mutableStateOf(false) }
    var leaving by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        shade.animateTo(1f, MotionTokens.easeEnter())
        if (leaving) return@LaunchedEffect
        filming = true
        launch { light.animateTo(1f, MotionTokens.easeEnter(MotionTokens.DurationEmphasizedMillis)) }
        iris.animateTo(1f, MotionTokens.present())
    }
    fun leave(code: String? = null) {
        if (leaving) return
        leaving = true
        scope.launch {
            launch { iris.animateTo(0f, MotionTokens.retire()) }
            light.animateTo(0f, MotionTokens.easeExit(MotionTokens.DurationFastMillis))
            // The camera goes while it is covered: its picture cannot fade with the rest.
            filming = false
            shade.animateTo(0f, MotionTokens.easeExit())
            if (code != null) tell(code) else finish()
        }
    }
    LaunchedEffect(fromPicture) { if (fromPicture != null) leave(fromPicture) }
    // A window of its own: the page below has a header that lies over its content.
    FullScreenDialog(Color.Transparent, true, { leave() }, bare = true) {
        PageBackGesture(true, drag = { pulled.snapTo(it) }, cancel = { scope.launch { pulled.animateTo(0f, MotionTokens.present()) } }, back = { leave() })

        Box(Modifier.fillMaxSize().graphicsLayer { alpha = shade.value }.background(cover).pointerInput(Unit) { detectTapGestures {} }) {
            if (filming) camera { leave(it) }
            val around = remember { Path().apply { fillType = PathFillType.EvenOdd } }
            val corner = remember { Path() }
            Canvas(Modifier.fillMaxSize()) {
                val open = iris.value - pulled.value * .6f
                val frame = Rect(center, size.minDimension * .33f * (1.24f - .24f * open))
                val round = 32.dp.toPx()
                val arm = 24.dp.toPx()
                drawRect(cover, alpha = 1f - light.value)
                around.rewind()
                around.fillType = PathFillType.EvenOdd
                around.addRect(Rect(Offset.Zero, size))
                around.addRoundRect(RoundRect(frame, CornerRadius(round)))
                drawPath(around, tones.ground, alpha = .62f * light.value)
                corner.rewind()
                corner.moveTo(frame.left, frame.top + round + arm)
                corner.lineTo(frame.left, frame.top + round)
                corner.arcTo(Rect(frame.left, frame.top, frame.left + 2 * round, frame.top + 2 * round), 180f, 90f, false)
                corner.lineTo(frame.left + round + arm, frame.top)
                repeat(4) { turn ->
                    rotate(90f * turn, center) { drawPath(corner, tones.ink, light.value, Stroke(4.dp.toPx(), cap = StrokeCap.Round)) }
                }
            }
            val plate = tones.panel.copy(alpha = .88f)
            Row(Modifier.align(Alignment.TopCenter).statusBarsPadding().fillMaxWidth().padding(16.dp).graphicsLayer {
                alpha = light.value
                translationY = (iris.value - 1f) * 24.dp.toPx()
            }, Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Box(Modifier.height(48.dp).background(plate, CircleShape).padding(horizontal = 24.dp), Alignment.Center) {
                    Text(title, color = tones.ink, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                }
                Box(Modifier.size(48.dp).pressable(CircleShape, fill = plate) { leave() }, Alignment.Center) {
                    Icon(MindIcons.Close, closeLabel, Modifier.size(20.dp), tones.ink)
                }
            }
            Column(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(24.dp).graphicsLayer {
                alpha = light.value
                translationY = (1f - iris.value) * 24.dp.toPx()
            }, Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
                Box(Modifier.background(plate, RoundedCornerShape(24.dp)).padding(horizontal = 24.dp, vertical = 16.dp)) {
                    Text(hint, color = tones.ink, fontSize = 13.sp, textAlign = TextAlign.Center)
                }
                Row(Modifier.height(48.dp).pressable(CircleShape, fill = plate, onClick = openPicture).padding(horizontal = 24.dp),
                    Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                    Icon(Icons.Rounded.ImageSearch, null, Modifier.size(20.dp), tones.ink)
                    Text(pictureLabel, color = tones.ink, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

/** Pairing without a camera: the way without typing on top, the link below it. The main button is the one that can go on. */
@Composable
internal fun NextLinkSheet(
    title: String, note: String?, action: String, icon: ImageVector, act: () -> Unit,
    link: String, onLink: (String) -> Unit, problem: String?, connect: () -> Unit, close: () -> Unit,
    openPicture: (() -> Unit)? = null,
) = CollectionSheet(title, close) {
    val strings = vetroStrings()
    val colors = LocalVetroColors.current
    if (note != null) Text(note, color = colors.textSecondary, fontSize = 16.sp)
    VetroPrimaryButton(action, act, Modifier.fillMaxWidth(), icon, lead = link.isBlank())
    if (openPicture != null) VetroSecondaryButton(strings.loadQrImageAction, openPicture, Modifier.fillMaxWidth(), Icons.Rounded.ImageSearch)
    SpringyOutlinedField(link, onLink, Modifier.fillMaxWidth(), placeholder = { Text(strings.qrPasteUriFallback) }, singleLine = true)
    if (problem != null) Text(problem, color = colors.textPrimary, fontSize = 13.sp)
    VetroPrimaryButton(strings.connect, connect, Modifier.fillMaxWidth(), enabled = link.isNotBlank(), lead = link.isNotBlank())
}
