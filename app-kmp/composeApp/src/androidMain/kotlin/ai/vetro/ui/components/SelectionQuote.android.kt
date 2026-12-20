package ai.vetro.ui.components

import androidx.compose.foundation.text.contextmenu.data.TextContextMenuData
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuItem
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuKeys
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuSession
import androidx.compose.ui.platform.ClipEntry

internal actual fun extractClipText(entry: ClipEntry): String? = runCatching {
    if (entry.clipData.itemCount <= 0) return null
    entry.clipData.getItemAt(0)?.text?.toString()
}.getOrNull()

internal actual fun triggerCopyMenuItem(
    data: TextContextMenuData,
    session: TextContextMenuSession,
): Boolean {
    val copyItem = data.components
        .filterIsInstance<TextContextMenuItem>()
        .firstOrNull { it.key == TextContextMenuKeys.CopyKey }
        ?: return false
    copyItem.onClick(session)
    return true
}
