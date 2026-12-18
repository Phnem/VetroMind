package ai.vetro

internal actual suspend fun executeTool(call: ToolCall, file: ToolInput?, progress:(String)->Unit): ToolResult =
    error("Инструменты запускаются на локальном ПК")
internal actual fun pickToolInput(): ToolInput? = null
internal actual fun shotPreview(encoded:String): androidx.compose.ui.graphics.ImageBitmap? = null
internal actual fun exportResult(name:String, encoded:String): Boolean = false
