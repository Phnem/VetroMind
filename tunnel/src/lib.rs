//! Remote access for Vetro Mind.
//!
//! * Telegram: two bots of the owner carry end to end encrypted packets; works from any network.
//! * LAN: an optional shortcut, plain TCP to the address on the host's network.
//!
//! Every route ends in a byte stream that carries ordinary HTTP/1.1 to the host's API. The client side runs a loopback
//! proxy (`Tunnel`) so the app's HTTP client keeps talking to `127.0.0.1`; the host side serves each incoming stream
//! with its own router (see `core-daemon`).

pub mod asr;
mod bridge;
pub mod config;
pub mod proxy;
pub mod tg;

pub use config::TunnelConfig;
pub use proxy::{RouteKind, Tunnel, TunnelStatus};

/// Anything a route hands back: an ordered, reliable, bidirectional byte stream.
pub trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static> Stream for T {}

/// rustls needs one process-wide crypto provider; several dependencies pull in more than one.
#[allow(deprecated)]
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
