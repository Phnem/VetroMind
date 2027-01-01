package ai.vetro.ui.components

import ai.vetro.ui.design.card
import ai.vetro.ui.design.Icon
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.motion.MotionTextButton
import ai.vetro.ui.motion.MotionTokens
import ai.vetro.ui.theme.LocalVetroColors
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import ai.vetro.ui.design.CircularProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal enum class LinkState { Syncing, Done, Offline }

/** Floats over the chat while the host is being reached and what happened meanwhile is fetched. */
@Composable
internal fun SyncPill(state: LinkState?, en: Boolean, retry: () -> Unit, openSaved: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalVetroColors.current
    // The pill keeps its words while it slides away.
    var last by remember { mutableStateOf(state ?: LinkState.Syncing) }
    LaunchedEffect(state) { if (state != null) last = state }
    AnimatedVisibility(
        state != null, modifier,
        enter = fadeIn(tween(180)) + slideInVertically(MotionTokens.barReveal()) { -it },
        exit = fadeOut(tween(160)) + slideOutVertically(MotionTokens.springExit()) { -it },
    ) {
        Row(
            Modifier.card(CircleShape, colors.surfaceElevated.copy(alpha = .97f))
                .heightIn(min = 36.dp).padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = spacedBy(8.dp),
        ) {
            when (state ?: last) {
                LinkState.Syncing -> {
                    CircularProgressIndicator(Modifier.size(14.dp), color = colors.accentText, strokeWidth = 2.dp)
                    Text(if (en) "Syncing…" else "Синхронизация…", color = colors.textPrimary, fontSize = 13.sp)
                }
                LinkState.Done -> {
                    Icon(MindIcons.Check, null, tint = colors.accentText, modifier = Modifier.size(15.dp))
                    Text(if (en) "Up to date" else "Всё обновлено", color = colors.textPrimary, fontSize = 13.sp)
                }
                LinkState.Offline -> {
                    Text(if (en) "No link to the PC" else "Нет связи с ПК", color = colors.textMuted, fontSize = 13.sp)
                    MotionTextButton(onClick = retry) { Text(if (en) "Retry" else "Повторить", color = colors.accentText, fontSize = 13.sp) }
                    MotionTextButton(onClick = openSaved) { Text(if (en) "Saved" else "Сохранённые", color = colors.accentText, fontSize = 13.sp) }
                }
            }
        }
    }
}
