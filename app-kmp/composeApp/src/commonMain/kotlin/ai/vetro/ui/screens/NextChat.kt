package ai.vetro.ui.screens

import ai.vetro.ui.components.MindIcons
import ai.vetro.ui.components.VetroSecondaryButton
import ai.vetro.ui.design.LocalDesignTones
import ai.vetro.ui.design.NextList
import ai.vetro.ui.design.NextRow
import ai.vetro.ui.design.Text
import ai.vetro.ui.design.TextRole
import ai.vetro.ui.design.dissolving
import ai.vetro.ui.design.entering
import ai.vetro.ui.design.padding
import ai.vetro.ui.design.spacedBy
import ai.vetro.ui.i18n.vetroStrings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * A chat with nothing in it yet: the question stands in the sky, the landscape lies open below it, and what to begin with
 * waits at the bottom, next to the field and the thumb.
 */
@Composable
internal fun NextWelcome(top: Dp, bottom: Dp, title: String, text: String?, starters: @Composable ColumnScope.() -> Unit) {
    val tones = LocalDesignTones.current
    val density = LocalDensity.current
    Column(Modifier.fillMaxSize().dissolving(top = { with(density) { top.toPx() } }).verticalScroll(rememberScrollState())
        .padding(start = 16.dp, top = top, end = 16.dp, bottom = bottom).wrapContentWidth().widthIn(max = 756.dp).fillMaxWidth(),
        Arrangement.SpaceBetween) {
        // The pill about the link to the PC (SyncPill) hangs under the header and may stay there: the question begins below it.
        Column(Modifier.entering(0).fillMaxWidth().padding(start = 8.dp, top = 32.dp, end = 8.dp), spacedBy(8.dp)) {
            Text(title, color = tones.ink, fontSize = TextRole.Display.size, fontWeight = FontWeight.SemiBold)
            if (text != null) Text(text, color = tones.inkSoft, fontSize = TextRole.Body.size, maxLines = 4, overflow = TextOverflow.Ellipsis)
        }
        Column(Modifier.fillMaxWidth()) {
            Spacer(Modifier.height(24.dp))
            starters()
        }
    }
}

/** What to begin a chat with. */
@Composable
internal fun NextStarters(note: String, onModels: (() -> Unit)?, onPick: (String) -> Unit) {
    val strings = vetroStrings()
    if (onModels != null) VetroSecondaryButton(strings.openModelsHub, onModels, Modifier.padding(bottom = 16.dp), MindIcons.Models, height = 48.dp)
    NextList(Modifier.entering(2)) {
        NextRow(strings.chatStarter1, Modifier.entering(3), icon = MindIcons.Pipeline) { onPick(strings.chatStarter1) }
        NextRow(strings.chatStarter2, Modifier.entering(4), icon = MindIcons.Code) { onPick(strings.chatStarter2) }
        NextRow(strings.chatStarter3, Modifier.entering(5), icon = MindIcons.File) { onPick(strings.chatStarter3) }
        Text(note, Modifier.padding(horizontal = 16.dp, vertical = 16.dp), LocalDesignTones.current.inkSoft, TextRole.Caption.size)
    }
}
