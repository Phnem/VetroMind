package ai.vetro

import kotlinx.coroutines.*

// Java has no portable master-volume query, so only a missing output device counts as "muted".
internal actual fun soundMuted(): Boolean = runCatching {
    javax.sound.sampled.AudioSystem.getMixerInfo().none {
        javax.sound.sampled.AudioSystem.getMixer(it)
            .isLineSupported(javax.sound.sampled.Line.Info(javax.sound.sampled.Clip::class.java))
    }
}.getOrDefault(false)

internal actual suspend fun playSpeech(wav: ByteArray): Unit = withContext(Dispatchers.IO) {
    val clip = javax.sound.sampled.AudioSystem.getClip()
    try {
        javax.sound.sampled.AudioSystem.getAudioInputStream(wav.inputStream()).use { clip.open(it) }
        clip.start()
        while (clip.isRunning || clip.framePosition < clip.frameLength) delay(30)
    } finally {
        clip.stop()
        clip.close()
    }
    Unit
}
