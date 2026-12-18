package ai.vetro

internal actual fun newMediaId(): String = java.util.UUID.randomUUID().toString()

/** The desktop app is the host, so the file goes to the loopback API without a phone-side server. */
internal actual fun startLanServer(file: PickedFile, id: String, token: String): LanServer? = null
