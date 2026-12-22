package ai.vetro

import kotlinx.coroutines.*

internal actual fun soundMuted(): Boolean {
    val context = AndroidPlatformHolder.appContext?.get() ?: return false
    val audio = context.getSystemService(android.content.Context.AUDIO_SERVICE) as? android.media.AudioManager
    return audio?.getStreamVolume(android.media.AudioManager.STREAM_MUSIC) == 0
}

internal actual suspend fun playSpeech(wav: ByteArray): Unit = withContext(Dispatchers.IO) {
    val context = checkNotNull(AndroidPlatformHolder.appContext?.get())
    val file = java.io.File.createTempFile("reply-", ".wav", context.cacheDir)
    val player = android.media.MediaPlayer()
    try {
        file.writeBytes(wav)
        player.setDataSource(file.path)
        player.prepare()
        player.start()
        while (player.isPlaying) delay(30)
    } finally {
        player.release()
        file.delete()
    }
    Unit
}
