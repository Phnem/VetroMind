package ai.vetro

import ai.vetro.net.VetroHostClient
import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.BitmapFactory
import android.media.MediaPlayer
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.MediaController
import android.widget.VideoView
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import java.io.ByteArrayInputStream
import java.io.File

private fun app(): Context = checkNotNull(AndroidPlatformHolder.appContext?.get())

internal fun writeDownload(name: String, mime: String, write: (java.io.OutputStream) -> Unit): String {
    val context = app()
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, mime.substringBefore(';'))
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Vetro Mind")
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = checkNotNull(resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)) { "Нет доступа к Загрузкам" }
        try {
            resolver.openOutputStream(uri)!!.use(write)
            resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
        return "Сохранено: Загрузки / Vetro Mind"
    }
    val dir = checkNotNull(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)) { "Нет доступа к памяти" }
    File(dir, name).outputStream().use(write)
    return "Сохранено в папку приложения"
}

internal actual suspend fun exportFile(source: File, name: String, mime: String): String? = withContext(Dispatchers.IO) {
    writeDownload(name, mime) { out -> source.inputStream().use { it.copyTo(out) } }
}

internal actual fun openLocalFile(file: File, mime: String, choose: Boolean): Boolean {
    val context = app()
    val uri = FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
    val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime.substringBefore(';').ifBlank { "*/*" })
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    val intent = if (choose) Intent.createChooser(view, "Открыть с помощью").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) else view
    return runCatching { context.startActivity(intent) }.isSuccess
}

internal actual fun shareFile(file: File, mime: String): String? {
    val context = app()
    val uri = FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
    val send = Intent(Intent.ACTION_SEND).setType(mime.substringBefore(';').ifBlank { "*/*" }).putExtra(Intent.EXTRA_STREAM, uri)
    // The clip carries the read permission through the chooser to the program that is picked.
    send.clipData = android.content.ClipData.newRawUri(file.name, uri)
    send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    return if (runCatching { context.startActivity(Intent.createChooser(send, "Отправить").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess) null
    else "Некуда отправить файл"
}

internal actual suspend fun videoPoster(file: File): ImageBitmap? = withContext(Dispatchers.IO) {
    val reader = android.media.MediaMetadataRetriever()
    try {
        reader.setDataSource(file.path)
        reader.getFrameAtTime(0, android.media.MediaMetadataRetriever.OPTION_CLOSEST_SYNC)?.asImageBitmap()
    } catch (e: Exception) {
        null
    } finally {
        runCatching { reader.release() }
    }
}

internal actual fun copyPicture(file: File, mime: String): Boolean = runCatching {
    val context = app()
    val uri = FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
    val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
    manager.setPrimaryClip(android.content.ClipData.newUri(context.contentResolver, file.name, uri))
}.isSuccess

@Composable
internal actual fun FullScreenDialog(
    canvas: androidx.compose.ui.graphics.Color, dark: Boolean, close: () -> Unit, bare: Boolean, content: @Composable () -> Unit,
) = androidx.compose.ui.window.Dialog(close, androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val view = androidx.compose.ui.platform.LocalView.current
        androidx.compose.runtime.SideEffect {
            val window = (view.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window ?: return@SideEffect
            // Without the flag and the background the system paints the strips under its bars black.
            window.addFlags(android.view.WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS)
            window.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(canvas.toArgb()))
            @Suppress("DEPRECATION") run { window.statusBarColor = 0; window.navigationBarColor = 0 }
            if (bare) { window.setDimAmount(0f); window.setWindowAnimations(0) }
            if (Build.VERSION.SDK_INT >= 28) window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= 30) android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                else android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
            window.setLayout(android.view.WindowManager.LayoutParams.MATCH_PARENT, android.view.WindowManager.LayoutParams.MATCH_PARENT)
            androidx.core.view.WindowInsetsControllerCompat(window, view).run { isAppearanceLightStatusBars = !dark; isAppearanceLightNavigationBars = !dark }
        }
        content()
    }

internal actual val shareTitle = "Отправить"

internal actual fun sharedCache(): File {
    val dir = File(app().cacheDir, "outbox/files").apply { mkdirs() }
    dir.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 86_400_000L }?.forEach { it.deleteRecursively() }
    return dir
}

internal actual fun decodePicture(bytes: ByteArray): ImageBitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 2400) sample *= 2
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
}

internal actual val sitePagesSupported = true

private const val SANDBOX_HOST = "sandbox.vetro.invalid"

/**
 * Pages written by a model run on an address that does not exist. Every request to it is answered here from the
 * host's folder of this chat, so the page never sees the host's real address or its token.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
internal actual fun SitePage(client: VetroHostClient, remote: String, modifier: Modifier) {
    AndroidView(modifier = modifier, onRelease = { it.stopLoading(); it.destroy() }, factory = { context ->
        WebView(context).apply {
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                allowFileAccess = false
                allowContentAccess = false
                setGeolocationEnabled(false)
                useWideViewPort = true
                loadWithOverviewMode = true
                builtInZoomControls = true
                displayZoomControls = false
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            }
            webViewClient = object : WebViewClient() {
                private fun refuse(code: Int) = WebResourceResponse("text/plain", "utf-8", code, "Refused", emptyMap(), ByteArrayInputStream(ByteArray(0)))

                override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
                    val url = request.url
                    if (url.host != SANDBOX_HOST) return if (url.scheme == "https" || url.scheme == "data" || url.scheme == "blob") null else refuse(403)
                    val path = sitePath(remote, url.encodedPath.orEmpty(), url.encodedQuery) ?: return refuse(403)
                    return runCatching {
                        val got = runBlocking { client.fetch(path) }
                        val headers = mapOf("Content-Security-Policy" to got.policy, "Cache-Control" to "no-store").filterValues { it.isNotEmpty() }
                        WebResourceResponse(got.mime.substringBefore(';').ifBlank { "application/octet-stream" }, "utf-8",
                            got.status.takeIf { it !in 300..399 } ?: 502, if (got.status < 400) "OK" else "Error", headers, ByteArrayInputStream(got.bytes))
                    }.getOrElse { refuse(502) }
                }

                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    if (request.url.host == SANDBOX_HOST) return false
                    if (request.hasGesture() && request.url.scheme == "https") runCatching {
                        context.startActivity(Intent(Intent.ACTION_VIEW, request.url).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    }
                    return true
                }
            }
            val page = remote.substringAfter("/site/", "").ifEmpty { remote.substringAfter("/dev/", "index.html") }
            loadUrl("https://$SANDBOX_HOST/$page")
        }
    })
}

internal actual val videoSupported = true

@Composable
internal actual fun VideoPlayer(file: File, modifier: Modifier) {
    AndroidView(modifier = modifier, onRelease = { it.stopPlayback() }, factory = { context ->
        VideoView(context).apply {
            setMediaController(MediaController(context).also { it.setAnchorView(this) })
            setVideoPath(file.path)
            setOnPreparedListener { start() }
        }
    })
}

internal actual fun openSound(file: File): Sound? = runCatching {
    val player = MediaPlayer().apply { setDataSource(file.path); prepare() }
    object : Sound {
        override val durationMs get() = player.duration
        override val positionMs get() = player.currentPosition
        override val playing get() = player.isPlaying
        override fun play() = player.start()
        override fun pause() = player.pause()
        override fun seek(ms: Int) = player.seekTo(ms)
        override fun close() = player.release()
    }
}.getOrNull()
