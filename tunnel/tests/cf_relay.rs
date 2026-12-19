use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use vetro_tunnel::cf::{run_agent, AgentStatus, HostRelay};
use vetro_tunnel::config::new_psk;
use vetro_tunnel::iroh_link::Options;
use vetro_tunnel::{CfRoute, Tunnel, TunnelConfig};

/// Runs against a real Worker (`wrangler dev` or a deployed one): VETRO_CF_TEST_URL and VETRO_CF_TEST_TOKEN.
/// Without them the test does nothing, so plain `cargo test` never needs the network.
#[tokio::test(flavor = "multi_thread")]
async fn phone_reaches_host_through_the_worker_end_to_end_encrypted() {
    let (Ok(url), Ok(token)) = (std::env::var("VETRO_CF_TEST_URL"), std::env::var("VETRO_CF_TEST_TOKEN")) else {
        eprintln!("skipped: no relay under test");
        return;
    };
    vetro_tunnel::install_crypto_provider();
    let psk_text = new_psk();
    let route = CfRoute { url: url.clone(), psk: psk_text.clone() };
    let status = Arc::new(AgentStatus::default());
    let agent = tokio::spawn(run_agent(
        HostRelay { url: url.clone(), relay_token: token, psk: route.psk_bytes().unwrap() },
        status.clone(),
        |mut stream| {
            tokio::spawn(async move {
                let mut buf = [0u8; 5];
                if stream.read_exact(&mut buf).await.is_ok() {
                    let _ = stream.write_all(&buf.to_ascii_uppercase()).await;
                    let _ = stream.shutdown().await;
                }
            });
        },
    ));
    for _ in 0..50 {
        if status.connected.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(status.connected.load(std::sync::atomic::Ordering::Relaxed), "agent never connected: {}", status.last_error.lock().unwrap());

    // 1. Right key: two requests, each on its own relayed stream.
    let tunnel = Tunnel::start(TunnelConfig { cf: Some(route), ..Default::default() }, Options::default()).await.unwrap();
    for round in 0..2 {
        let mut app = TcpStream::connect(("127.0.0.1", tunnel.port)).await.unwrap();
        app.write_all(b"hello").await.unwrap();
        let mut reply = Vec::new();
        tokio::time::timeout(Duration::from_secs(20), app.read_to_end(&mut reply))
            .await
            .unwrap_or_else(|_| panic!("round {round}: no reply through the relay"))
            .unwrap();
        assert_eq!(reply, b"HELLO", "round {round}");
    }
    assert_eq!(status.streams_served.load(std::sync::atomic::Ordering::Relaxed), 2);

    // 2. Wrong key: a different room, nobody home. The phone must get an error, never somebody else's answer.
    let stranger = CfRoute { url, psk: new_psk() };
    assert!(vetro_tunnel::cf::connect_stream(&stranger).await.is_err(), "a phone with the wrong key got through");
    agent.abort();
}
