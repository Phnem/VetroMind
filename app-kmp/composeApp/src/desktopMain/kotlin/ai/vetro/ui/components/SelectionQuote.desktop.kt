package ai.vetro.ui.components

import androidx.compose.foundation.text.contextmenu.data.TextContextMenuData
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuKeys
import androidx.compose.foundation.text.contextmenu.data.TextContextMenuSession
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.ClipEntry
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.Transferable

@OptIn(ExperimentalComposeUiApi::class)
internal actual fun extractClipText(entry: ClipEntry): String? = runCatching {
    val transferable = entry.nativeClipEntry as? Transferable ?: return null
    if (transferable.isDataFlavorSupported(DataFlavor.stringFlavor)) {
        transferable.getTransferData(DataFlavor.stringFlavor) as? String
    } else {
        null
    }
}.getOrNull()

internal actual fun triggerCopyMenuItem(
    data: TextContextMenuData,
    session: TextContextMenuSession,
): Boolean {
    val component = data.components.firstOrNull { it.key == TextContextMenuKeys.CopyKey } ?: return false
    return runCatching {
        val getter = component.javaClass.getMethod("getOnClick")
        @Suppress("UNCHECKED_CAST")
        val onClick = getter.invoke(component) as? (TextContextMenuSession) -> Unit ?: return false
        onClick(session)
        true
    }.getOrDefault(false)
}
