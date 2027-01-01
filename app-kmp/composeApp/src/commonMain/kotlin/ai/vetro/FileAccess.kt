package ai.vetro

import ai.vetro.net.VetroHostClient
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import java.io.File

/** Copies [source] to a place the person can find. Returns what to tell them, or null when they changed their mind. */
internal expect suspend fun exportFile(source: File, name: String, mime: String): String?

/** Hands a file to another program. [choose] always asks which one. False when nothing on the device can open it. */
internal expect fun openLocalFile(file: File, mime: String, choose: Boolean): Boolean

/** Sends a file to another program or person. Returns what to tell the user, if anything. */
internal expect fun shareFile(file: File, mime: String): String?

internal expect val shareTitle: String

/** The first frame of a video, or null where the device cannot read one. */
internal expect suspend fun videoPoster(file: File): ImageBitmap?

/** Puts the picture itself, not its address, on the clipboard. False when the system refused. */
internal expect fun copyPicture(file: File, mime: String): Boolean

/** A page over the whole screen, system bars included. [canvas] is the colour of the page, [dark] tells the tone of the system icons. */
@Composable
internal expect fun FullScreenDialog(
    canvas: androidx.compose.ui.graphics.Color, dark: Boolean, close: () -> Unit,
    /** True for a page that brings its own dimming and its own way in and out. */
    bare: Boolean = false,
    content: @Composable () -> Unit,
)

/** A private folder other programs may read from when the app hands them a file. Old copies are removed. */
internal expect fun sharedCache(): File

internal expect fun decodePicture(bytes: ByteArray): ImageBitmap?

/** A generated page in its own origin, without access to the app or the network around the phone. */
internal expect val sitePagesSupported: Boolean

/** [remote] is the host path of the page, e.g. `/api/v1/workspaces/{id}/site/index.html`. */
@Composable
internal expect fun SitePage(client: VetroHostClient, remote: String, modifier: Modifier)

@Composable
internal expect fun VideoPlayer(file: File, modifier: Modifier)

internal expect val videoSupported: Boolean

internal interface Sound {
    val durationMs: Int
    val positionMs: Int
    val playing: Boolean
    fun play()
    fun pause()
    fun seek(ms: Int)
    fun close()
}

/** Null when the device has no built-in decoder for the format. */
internal expect fun openSound(file: File): Sound?

/** The site address a page request belongs to, or null when the page may not ask for it. */
internal fun sitePath(remote: String, encodedPath: String, query: String?): String? {
    val marker = if ("/dev/" in remote) "/dev/" else "/site/"
    val base = remote.substringBefore(marker, "").ifEmpty { return null } + marker
    val path = encodedPath.trimStart('/')
    if (path.split('/').any { it == ".." || it.equals("%2e%2e", ignoreCase = true) }) return null
    return base + path + if (query.isNullOrEmpty()) "" else "?$query"
}
