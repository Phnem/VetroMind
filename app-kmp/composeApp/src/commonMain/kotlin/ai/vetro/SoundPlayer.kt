package ai.vetro

/** A recording that is played, paused and rewound. Times are in milliseconds. */
internal interface SoundPlayer {
    val length: Long
    val position: Long
    /** False after the end too: the sound does not start over by itself. */
    val playing: Boolean
    fun play()
    fun pause()
    fun seek(to: Long)
    fun close()
}

/** Java on the computer reads WAV only; a phone plays the saved Ogg Opus as it is. */
internal expect val soundWantsWav: Boolean

internal expect suspend fun openSound(sound: ByteArray): SoundPlayer
