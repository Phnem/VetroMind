package ai.vetro.ui.motion

import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.isNext
import ai.vetro.ui.design.touch
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.unit.dp
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.RowScope
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer

private val NextButtonPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp)

@Composable
private fun Modifier.pressMotion(source: MutableInteractionSource): Modifier {
    if (isNext) return touch(source)
    val pressed by source.collectIsPressedAsState()
    val scale = animateFloatAsState(if (pressed) .955f else 1f,
        if (pressed) MotionTokens.springPressIn() else MotionTokens.springPressRelease(),
        label = "controlPress")
    return graphicsLayer { scaleX = scale.value; scaleY = scale.value }
}

/** The fill of a button that is not the main one of its screen; the classic look has a single kind of filled button. */
@Composable
internal fun tonalButtonColors(tonal: Boolean = true): ButtonColors = if (!tonal || !isNext) ButtonDefaults.buttonColors()
    else LocalDesignTones.current.let { ButtonDefaults.buttonColors(it.active, it.ink) }

@Composable
internal fun MotionButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.buttonColors(),
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    val tones = LocalDesignTones.current
    Button(onClick, modifier.pressMotion(source).then(if (isNext) Modifier.heightIn(min = 48.dp) else Modifier), enabled = enabled,
        colors = if (isNext) colors.copy(disabledContainerColor = tones.idle, disabledContentColor = tones.inkSoft) else colors,
        contentPadding = contentPadding, interactionSource = source, content = content)
}

@Composable
internal fun MotionTextButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = if (isNext) ButtonDefaults.textButtonColors(contentColor = LocalDesignTones.current.ink) else ButtonDefaults.textButtonColors(),
    contentPadding: PaddingValues = if (isNext) NextButtonPadding else ButtonDefaults.TextButtonContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    TextButton(onClick, modifier.pressMotion(source), enabled = enabled, colors = colors,
        contentPadding = contentPadding, interactionSource = source, content = content)
}

@Composable
internal fun MotionOutlinedButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = if (isNext) ButtonDefaults.outlinedButtonColors(LocalDesignTones.current.idle, LocalDesignTones.current.ink)
        else ButtonDefaults.outlinedButtonColors(),
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    OutlinedButton(onClick, modifier.pressMotion(source).then(if (isNext) Modifier.heightIn(min = 48.dp) else Modifier), enabled = enabled, colors = colors,
        border = if (isNext) null else ButtonDefaults.outlinedButtonBorder(enabled), contentPadding = contentPadding, interactionSource = source, content = content)
}

@Composable
internal fun MotionIconButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    IconButton(onClick, modifier.pressMotion(source), enabled = enabled,
        interactionSource = source, content = content)
}
