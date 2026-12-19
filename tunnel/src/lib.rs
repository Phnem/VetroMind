//! Remote access for Vetro Mind: one QR, three ways home.
//!
//! * LAN: plain TCP to the address on the host's network.
//! * iroh: QUIC peer to peer by public key, hole punching with a relay fallback.
//! * Cloudflare: a Worker in the owner's own account that pipes WebSockets, end to end encrypted with a key that only
//!   the QR carries.
//!
//! Every route ends in a byte stream that carries ordinary HTTP/1.1 to the host's API. The phone side runs a loopback
//! proxy (`Tunnel`) so the app's HTTP client keeps talking to `127.0.0.1`; the host side serves each incoming stream
//! with its own router (see `core-daemon`).

#[cfg(target_os = "android")]
mod android;
pub mod cf;
pub mod config;
pub mod crypt;
pub mod iroh_link;
pub mod proxy;

pub use config::{CfRoute, IrohRoute, TunnelConfig};
pub use proxy::{RouteKind, Tunnel, TunnelStatus};

/// Anything a route hands back: an ordered, reliable, bidirectional byte stream.
pub trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static> Stream for T {}

/// rustls needs one process-wide crypto provider; several dependencies pull in more than one.
#[allow(deprecated)]
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
