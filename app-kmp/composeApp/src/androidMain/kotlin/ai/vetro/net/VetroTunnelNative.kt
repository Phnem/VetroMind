package ai.vetro.net

/**
 * Bridge to `libvetro_tunnel.so` (Rust crate `tunnel/`). The library runs a loopback proxy that reaches the host over
 * LAN, iroh P2P or the user's Cloudflare relay, whichever answers.
 */
object VetroTunnelNative {
    val available: Boolean = runCatching { System.loadLibrary("vetro_tunnel") }.isSuccess

    /** Starts (or restarts) the proxy with the routes from the QR; returns its loopback port or -1. */
    @JvmStatic external fun start(context: android.content.Context, config: String): Int

    /** JSON: the active route and each route's last error. */
    @JvmStatic external fun status(): String

    @JvmStatic external fun stop()
}
