package ai.vetro

import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal actual val soundWantsWav = false

internal actual suspend fun openSound(sound: ByteArray): SoundPlayer = withContext(Dispatchers.IO) {
    val context = checkNotNull(AndroidPlatformHolder.appContext?.get())
    val file = File.createTempFile("show-", ".opus", context.cacheDir)
    val player = MediaPlayer()
    try {
        file.writeBytes(sound)
        val speech = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
        player.setAudioAttributes(speech)
        player.setDataSource(file.path)
        player.prepare()
        PhoneSound(player, file, context.getSystemService(AudioManager::class.java), speech)
    } catch (e: Exception) {
        player.release()
        file.delete()
        throw e
    }
}

/** Music of another app stops while the recording plays, and the recording stops for a call. */
private class PhoneSound(
    private val player: MediaPlayer, private val file: File, private val audio: AudioManager, speech: AudioAttributes,
) : SoundPlayer {
    private var closed = false
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN).setAudioAttributes(speech)
        .setOnAudioFocusChangeListener { change -> if (change < 0 && !closed) pause() }.build()

    init {
        player.setOnCompletionListener { audio.abandonAudioFocusRequest(focus) }
    }

    override val length = player.duration.toLong()
    override val position get() = if (closed) 0 else player.currentPosition.toLong()
    override val playing get() = !closed && player.isPlaying

    override fun play() {
        if (!closed && audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) player.start()
    }

    override fun pause() {
        if (!closed && player.isPlaying) player.pause()
    }

    override fun seek(to: Long) {
        if (!closed) player.seekTo(to, MediaPlayer.SEEK_CLOSEST)
    }

    override fun close() {
        if (closed) return
        closed = true
        audio.abandonAudioFocusRequest(focus)
        player.release()
        file.delete()
    }
}
