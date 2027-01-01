package ai.vetro

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.media.*
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import kotlinx.coroutines.*
import java.io.ByteArrayOutputStream
import java.io.File

private const val IMAGE_CAP = 20L * 1024 * 1024

/** Copies a picked document into the app cache so it survives until the host has fetched it. */
private fun copyToOutbox(context: android.content.Context, uri: android.net.Uri): PickedFile {
    val resolver = context.contentResolver
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    } ?: "file"
    val mime = resolver.getType(uri) ?: "application/octet-stream"
    val dir = File(context.cacheDir, "outbox").apply { mkdirs() }
    dir.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 86_400_000L }?.forEach(File::delete)
    val target = File(dir, java.util.UUID.randomUUID().toString() + "-" + name.filter { it.isLetterOrDigit() || it in "._-" }.takeLast(60))
    resolver.openInputStream(uri)!!.use { input -> target.outputStream().use { input.copyTo(it) } }
    return shrinkIfHuge(PickedFile(name, mime, target, ownsFile = true))
}

/** Phones produce 30-50 MB originals. Anything above 20 MB is re-encoded so heating and Wi-Fi time stay low. */
private fun shrinkIfHuge(picked: PickedFile): PickedFile {
    if (!picked.isImage || picked.size <= IMAGE_CAP) return picked
    val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
    android.graphics.BitmapFactory.decodeFile(picked.file.path, bounds)
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 3072) sample *= 2
    val bitmap = android.graphics.BitmapFactory.decodeFile(picked.file.path,
        android.graphics.BitmapFactory.Options().apply { inSampleSize = sample }) ?: return picked
    val small = File(picked.file.parentFile, picked.file.nameWithoutExtension + "-small.jpg")
    small.outputStream().use { bitmap.compress(android.graphics.Bitmap.CompressFormat.JPEG, 86, it) }
    bitmap.recycle()
    picked.file.delete()
    return PickedFile(picked.name.substringBeforeLast('.') + ".jpg", "image/jpeg", small, ownsFile = true)
}

@Composable
internal actual fun rememberChatMedia(
    insert: (String) -> Unit, notify: (String) -> Unit, attach: (PickedFile) -> Unit, start: () -> Unit,
): ChatMedia {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    fun importAttachment(uri: android.net.Uri, textFirst: Boolean) {
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    val resolver = context.contentResolver
                    val mime = resolver.getType(uri) ?: "application/octet-stream"
                    if (textFirst && !mime.startsWith("image/")) {
                        val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                            if (it.moveToFirst()) it.getString(0) else null
                        } ?: "file.txt"
                        val data = ByteArrayOutputStream()
                        resolver.openInputStream(uri)!!.use { stream ->
                            val buf = ByteArray(4096)
                            while (data.size() <= MAX_TEXT_BYTES) {
                                val n = stream.read(buf)
                                if (n < 0) break
                                data.write(buf, 0, n)
                            }
                        }
                        // Small UTF-8 text stays as a removable file card and is inlined on send.
                        runCatching { attachment(name, data.toByteArray()) }.getOrNull()?.let { inline ->
                            return@withContext PickedFile(name, mime, File(name), ownsFile = false, inlineText = inline)
                        }
                    }
                    copyToOutbox(context, uri)
                }
            }.onSuccess { attach(it) }
                .onFailure { notify("Не удалось открыть файл") }
        }
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        uris.take(10).forEach { importAttachment(it, textFirst = true) }
    }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(10)) { uris ->
        uris.forEach { importAttachment(it, textFirst = false) }
    }
    var shot by remember { mutableStateOf<PickedFile?>(null) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        val taken = shot
        shot = null
        if (ok && taken != null && taken.size > 0) attach(shrinkIfHuge(taken)) else taken?.file?.delete()
    }
    fun launchCamera() {
        val dir = File(context.cacheDir, "outbox").apply { mkdirs() }
        val file = File(dir, java.util.UUID.randomUUID().toString() + "-camera.jpg")
        shot = PickedFile("camera-" + System.currentTimeMillis() / 1000 + ".jpg", "image/jpeg", file, ownsFile = true)
        camera.launch(FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file))
    }
    val cameraPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (it) launchCamera() else notify("Нет доступа к камере")
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (it) start() else notify("Нет доступа к микрофону")
    }
    return ChatMedia(
        pick = { picker.launch(arrayOf("*/*")) },
        photo = { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
        camera = {
            // The manifest declares CAMERA for the QR scanner, so the capture intent needs the grant too.
            if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) launchCamera()
            else cameraPermission.launch(Manifest.permission.CAMERA)
        },
        share = { name, text ->
            scope.launch {
                runCatching {
                    val uri = withContext(Dispatchers.IO) {
                        val dir = File(context.cacheDir, "dialogs").apply { mkdirs() }
                        dir.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 86400000L }
                            ?.forEach { it.listFiles()?.forEach(File::delete); it.delete() }
                        val work = File(dir, java.util.UUID.randomUUID().toString()).apply { mkdir() }
                        val file = File(work, name).apply { writeText(text) }
                        FileProvider.getUriForFile(context, context.packageName + ".fileprovider", file)
                    }
                    val intent = Intent(Intent.ACTION_SEND).apply {
                        type = "text/markdown"
                        putExtra(Intent.EXTRA_STREAM, uri)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                    context.startActivity(Intent.createChooser(intent, name))
                }.onFailure { notify("Не удалось передать документ") }
            }
        },
        microphone = {
            if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) start()
            else permission.launch(Manifest.permission.RECORD_AUDIO)
        },
    )
}

@Suppress("MissingPermission")
internal actual suspend fun recordVoice(onLevel: (Float) -> Unit, onAudio: (ByteArray) -> Unit, stop: () -> Boolean): ByteArray = withContext(Dispatchers.IO) {
    val channel = AudioFormat.CHANNEL_IN_MONO
    val encoding = AudioFormat.ENCODING_PCM_16BIT
    val size = AudioRecord.getMinBufferSize(16000, channel, encoding).coerceAtLeast(8192)
    val mic = AudioRecord(MediaRecorder.AudioSource.MIC, 16000, channel, encoding, size)
    try {
        check(mic.state == AudioRecord.STATE_INITIALIZED) { "Микрофон недоступен" }
        mic.startRecording()
        check(mic.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "Не удалось начать запись" }
        val data = ByteArrayOutputStream()
        val buffer = ByteArray(960)
        while (!stop() && data.size() < PCM_LIMIT) {
            ensureActive()
            val n = mic.read(buffer, 0, minOf(buffer.size, PCM_LIMIT - data.size()))
            check(n > 0) { "Запись прервана" }
            data.write(buffer, 0, n)
            onLevel(pcmLevel(buffer, n))
            onAudio(buffer.copyOf(n))
        }
        wav(data.toByteArray())
    } finally {
        mic.release()
    }
}
