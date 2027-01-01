package ai.vetro.net

/** Speech recognition in the same native library as the tunnel (`tunnel/src/asr.rs`); `VetroTunnelNative` loads it. */
object VetroAsrNative {
    @JvmStatic external fun start(dir: String, lang: String)
    @JvmStatic external fun push(pcm: ByteArray): String
    @JvmStatic external fun finish(): String?
}
