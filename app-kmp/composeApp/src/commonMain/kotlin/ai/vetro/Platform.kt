package ai.vetro

enum class PlatformKind {
    Windows,
    Linux,
    MacOs,
    Android,
}

expect fun currentPlatform(): PlatformKind

/** На Android доступен только Remote Client; на десктопах доступны Inference Host и Remote Client (док. 02, раздел 1). */
fun isInferenceHostSupported(): Boolean = currentPlatform() != PlatformKind.Android

expect fun pickLocalModelFile(): String?

expect fun saveTextFile(suggestedName: String, content: String): Boolean

expect fun copyToClipboard(text: String)

internal expect fun pickProjectFolder(): String?
