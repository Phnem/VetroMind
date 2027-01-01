package ai.vetro.net

/**
 * Bridge to `libvetro_tunnel.so` (Rust crate `tunnel/`). The library runs a loopback proxy that reaches the host over
 * the LAN when it answers and through Telegram otherwise.
 */
object VetroTunnelNative {
    val available: Boolean = runCatching { System.loadLibrary("vetro_tunnel") }.isSuccess

    /** Starts (or restarts) the proxy with the routes from the QR; returns its loopback port or -1. */
    @JvmStatic external fun start(config: String): Int

    /** A public key to send with the pairing request. */
    @JvmStatic external fun newKey(): String

    /** JSON with the routes under the new key and the access token; empty if the host's answer does not open. */
    @JvmStatic external fun finishPairing(config: String, hostPublic: String, sealedToken: String): String

    /** JSON: the active route and each route's last error. */
    @JvmStatic external fun status(): String

    @JvmStatic external fun stop()
}
