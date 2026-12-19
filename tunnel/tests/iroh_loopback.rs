use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use vetro_tunnel::iroh_link::{IrohHost, Options};
use vetro_tunnel::{IrohRoute, Tunnel, TunnelConfig};

/// Two iroh endpoints on this machine with relays and address lookup switched off: proves the QUIC stream, the
/// per-request stream mapping and the phone-side loopback proxy end to end without needing the internet.
#[tokio::test(flavor = "multi_thread")]
async fn phone_proxy_reaches_host_over_iroh() {
    vetro_tunnel::install_crypto_provider();
    let opts = Options { offline: true };
    let host = IrohHost::start([42u8; 32], opts.clone()).await.expect("host endpoint");
    host.spawn_accept(|mut stream| {
        tokio::spawn(async move {
            let mut buf = [0u8; 5];
            if stream.read_exact(&mut buf).await.is_ok() {
                let _ = stream.write_all(&buf.to_ascii_uppercase()).await;
                let _ = stream.shutdown().await;
            }
        });
    });
    let port = host.endpoint.bound_sockets().iter().map(|a| a.port()).next().expect("bound port");
    let cfg = TunnelConfig {
        iroh: Some(IrohRoute { id: host.id(), relay: None, addrs: vec![format!("127.0.0.1:{port}")] }),
        ..Default::default()
    };
    let tunnel = Tunnel::start(cfg, opts).await.expect("tunnel");

    for round in 0..2 {
        let mut app = TcpStream::connect(("127.0.0.1", tunnel.port)).await.expect("loopback");
        app.write_all(b"hello").await.unwrap();
        let mut reply = Vec::new();
        tokio::time::timeout(Duration::from_secs(15), app.read_to_end(&mut reply))
            .await
            .unwrap_or_else(|_| panic!("round {round}: no reply"))
            .unwrap();
        assert_eq!(reply, b"HELLO", "round {round}");
    }
    let status = tunnel.status().await;
    assert_eq!(status.active, Some(vetro_tunnel::RouteKind::Iroh));
}
