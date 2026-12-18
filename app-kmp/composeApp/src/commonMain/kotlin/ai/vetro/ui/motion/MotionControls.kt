package ai.vetro.ui.motion

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.RowScope
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer

@Composable
private fun Modifier.pressMotion(source: MutableInteractionSource): Modifier {
    val pressed by source.collectIsPressedAsState()
    val scale = animateFloatAsState(if (pressed) .955f else 1f,
        if (pressed) MotionTokens.springPressIn() else MotionTokens.springPressRelease(),
        label = "controlPress")
    return graphicsLayer { scaleX = scale.value; scaleY = scale.value }
}

@Composable
internal fun MotionButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.buttonColors(),
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    Button(onClick, modifier.pressMotion(source), enabled = enabled, colors = colors,
        contentPadding = contentPadding, interactionSource = source, content = content)
}

@Composable
internal fun MotionTextButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.textButtonColors(),
    contentPadding: PaddingValues = ButtonDefaults.TextButtonContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    TextButton(onClick, modifier.pressMotion(source), enabled = enabled, colors = colors,
        contentPadding = contentPadding, interactionSource = source, content = content)
}

@Composable
internal fun MotionOutlinedButton(
    onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true,
    colors: ButtonColors = ButtonDefaults.outlinedButtonColors(),
    contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
    content: @Composable RowScope.() -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    OutlinedButton(onClick, modifier.pressMotion(source), enabled = enabled, colors = colors,
        contentPadding = contentPadding, interactionSource = source, content = content)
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
