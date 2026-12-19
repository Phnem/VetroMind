package ai.vetro.ui.components

import ai.vetro.net.VetroHostClient
import androidx.compose.runtime.staticCompositionLocalOf
import kotlinx.serialization.json.JsonObject

/** What the blocks of a message can do. The chat screen provides it, so a block never needs to know about the session. */
internal class ChatActions(
    val client: VetroHostClient?,
    /** True when the app runs on the same computer as the files. */
    val onPc: Boolean,
    val notify: (String) -> Unit = {},
    val send: (String) -> Unit = {},
    val retry: () -> Unit = {},
    val answer: (JsonObject) -> Unit = {},
    val check: (messageId: String, index: Int, checked: Boolean) -> Unit = { _, _, _ -> },
)

/** The message a block sits in. [space] is the folder of its chat on the host. */
internal class MessageScope(val id: String?, val space: String, val last: Boolean)

internal val LocalChatActions = staticCompositionLocalOf { ChatActions(null, false) }
internal val LocalMessage = staticCompositionLocalOf { MessageScope(null, "", false) }
