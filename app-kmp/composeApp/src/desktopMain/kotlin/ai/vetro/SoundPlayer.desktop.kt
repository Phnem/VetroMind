package ai.vetro

import javax.sound.sampled.AudioSystem
import javax.sound.sampled.Clip
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal actual val soundWantsWav = true

internal actual suspend fun openSound(sound: ByteArray): SoundPlayer = withContext(Dispatchers.IO) {
    val clip = AudioSystem.getClip()
    try {
        AudioSystem.getAudioInputStream(sound.inputStream()).use { clip.open(it) }
    } catch (e: Exception) {
        clip.close()
        throw e
    }
    ClipSound(clip)
}

private class ClipSound(private val clip: Clip) : SoundPlayer {
    private val rate = clip.format.frameRate
    override val length get() = clip.microsecondLength / 1000
    override val position get() = (clip.framePosition * 1000f / rate).toLong().coerceAtMost(length)
    override val playing get() = clip.isRunning
    override fun play() = clip.start()
    override fun pause() = clip.stop()
    override fun seek(to: Long) { clip.framePosition = (to * rate / 1000).toInt().coerceIn(0, clip.frameLength) }
    override fun close() { clip.stop(); clip.close() }
}
