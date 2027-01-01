package ai.vetro.net

import java.io.File

/**
 * Bridge to the Rust tunnel (crate `tunnel/`), shipped next to the host binary. A desktop that is a client of another
 * computer reaches it through the loopback proxy this library runs.
 */
object VetroTunnelNative {
    val available: Boolean = runCatching {
        val resources = checkNotNull(System.getProperty("compose.application.resources.dir"))
        System.load(File(resources, System.mapLibraryName("vetro_tunnel")).absolutePath)
    }.isSuccess

    /** Starts (or restarts) the proxy with the routes from the connection code; returns its loopback port or -1. */
    @JvmStatic external fun start(config: String): Int

    /** A public key to send with the pairing request. */
    @JvmStatic external fun newKey(): String

    /** JSON with the routes under the new key and the access token; empty if the host's answer does not open. */
    @JvmStatic external fun finishPairing(config: String, hostPublic: String, sealedToken: String): String
}
