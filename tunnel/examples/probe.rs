//! Plays the phone: scans a pairing QR (given as text), starts the loopback proxy over the routes you allow, pairs, and
//! makes an authenticated request. Used to prove the whole path against a real host.
//!
//!   cargo run --example probe -- "<vetromind://pair?...>" [lan|iroh|cf|all]

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use vetro_tunnel::config::parse_pairing_uri;
use vetro_tunnel::iroh_link::Options;
use vetro_tunnel::Tunnel;

async fn http(port: u16, method: &str, path: &str, bearer: Option<&str>, body: &str) -> (u16, String) {
    let mut sock = TcpStream::connect(("127.0.0.1", port)).await.expect("proxy");
    let auth = bearer.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: host\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(request.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    sock.read_to_end(&mut reply).await.unwrap();
    let text = String::from_utf8_lossy(&reply).into_owned();
    let code = text.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (code, text.split("\r\n\r\n").nth(1).unwrap_or("").to_string())
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let uri = args.next().expect("QR text");
    let only = args.next().unwrap_or_else(|| "all".into());
    let pairing = parse_pairing_uri(&uri).expect("a valid v2 QR");
    let mut tunnel_cfg = pairing.tunnel.clone();
    if only != "all" {
        if only != "lan" {
            tunnel_cfg.lan.clear();
        }
        if only != "iroh" {
            tunnel_cfg.iroh = None;
        }
        if only != "cf" {
            tunnel_cfg.cf = None;
        }
    }
    println!("QR: host {} ({}), routes: lan={} iroh={} cf={}", pairing.host_name, pairing.host_id, !tunnel_cfg.lan.is_empty(), tunnel_cfg.iroh.is_some(), tunnel_cfg.cf.is_some());
    let tunnel = Tunnel::start(tunnel_cfg, Options::default()).await.expect("tunnel");

    let (code, body) = http(tunnel.port, "GET", "/api/v1/health", None, "").await;
    println!("health -> {code} {body}");
    let status = tunnel.status().await;
    println!("route used: {:?}", status.active);

    let pair_body = format!(
        "{{\"one_time_token\":\"{}\",\"app_name\":\"probe\",\"device_name\":\"probe-phone\",\"public_key_b64\":\"AAAA\"}}",
        pairing.token
    );
    let (code, body) = http(tunnel.port, "POST", "/api/v1/pairing/complete", None, &pair_body).await;
    println!("pairing/complete -> {code}");
    let token = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v["access_token"].as_str().map(str::to_string));
    let (code, _) = http(tunnel.port, "GET", "/api/v1/settings", None, "").await;
    println!("settings without token -> {code} (must be 401)");
    if let Some(token) = token {
        let (code, _) = http(tunnel.port, "GET", "/api/v1/settings", Some(&token), "").await;
        println!("settings with the paired token -> {code} (must be 200)");
    }
    let (code, _) = http(tunnel.port, "POST", "/api/v1/pairing/qr", None, "").await;
    println!("pairing/qr from the phone -> {code} (must be 403)");
}
