//! The Telegram route against the real Bot API, with two bots that have bot-to-bot mode on.
//!
//! `VETRO_TG_HOST_TOKEN_FILE=… VETRO_TG_CLIENT_TOKEN_FILE=… cargo test --test tg_live -- --ignored --nocapture`

use base64::Engine;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vetro_tunnel::tg::{connect, host_link, sender_is, spawn_sender, Bot, TgRoute};

fn token(variable: &str) -> String {
    let path = std::env::var(variable).unwrap_or_else(|_| panic!("set {variable}"));
    std::fs::read_to_string(path).expect("token file").trim().to_string()
}

async fn username(bot: &Bot) -> String {
    bot.call("getMe", serde_json::json!({})).await.expect("getMe")["username"].as_str().expect("username").to_string()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs two real bots"]
async fn streams_travel_between_two_bots() {
    let host = Bot::new(token("VETRO_TG_HOST_TOKEN_FILE"));
    let client_token = token("VETRO_TG_CLIENT_TOKEN_FILE");
    let (host_name, client_name) = (username(&host).await, username(&Bot::new(client_token.clone())).await);
    let psk = [42u8; 32];

    let (to_host, mut streams) = host_link(&psk, spawn_sender(host.clone(), client_name.clone()), None, |_| {});
    tokio::spawn(async move {
        let mut offset = 0;
        loop {
            for update in host.updates(offset).await.expect("host getUpdates") {
                offset = update["update_id"].as_i64().unwrap() + 1;
                let message = &update["message"];
                if sender_is(message, &client_name) {
                    if let Some(packet) = host.packet(message).await.expect("packet") {
                        to_host.send(packet).await.unwrap();
                    }
                }
            }
        }
    });
    // The host side echoes.
    tokio::spawn(async move {
        while let Some(stream) = streams.recv().await {
            tokio::spawn(async move {
                let (mut r, mut w) = tokio::io::split(stream);
                let _ = tokio::io::copy(&mut r, &mut w).await;
                let _ = w.shutdown().await;
            });
        }
    });

    let psk = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(psk);
    let link = connect(&TgRoute { token: client_token, host_bot: host_name, psk }).expect("connect");
    for size in [200usize, 200, 300_000, 5_000_000] {
        let data: Vec<u8> = (0..size).map(|i| (i * 31) as u8).collect();
        let started = Instant::now();
        let (mut r, mut w) = tokio::io::split(link.open().await.expect("open"));
        let sent = data.clone();
        tokio::spawn(async move {
            w.write_all(&sent).await.unwrap();
            w.shutdown().await.unwrap();
        });
        let mut back = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(120), r.read_to_end(&mut back))
            .await
            .expect("no answer in two minutes")
            .expect("read");
        assert_eq!(back.len(), data.len());
        assert!(back == data);
        println!("{size} bytes there and back in {:.2}s", started.elapsed().as_secs_f64());
    }
}

/// One HTTP request through the link, as a paired device makes it.
async fn request(link: &vetro_tunnel::tg::Connector, method: &str, path: &str, bearer: &str, body: &str) -> (u16, String) {
    let (mut r, mut w) = tokio::io::split(link.open().await.expect("open"));
    let auth = if bearer.is_empty() { String::new() } else { format!("Authorization: Bearer {bearer}\r\n") };
    let text = format!(
        "{method} {path} HTTP/1.1\r\nHost: vetro\r\nConnection: close\r\nContent-Type: application/json\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    w.write_all(text.as_bytes()).await.expect("write");
    let mut back = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(60), r.read_to_end(&mut back)).await.expect("no answer").expect("read");
    let back = String::from_utf8_lossy(&back).into_owned();
    let status = back.split_whitespace().nth(1).and_then(|s| s.parse().ok()).expect("status line");
    (status, back.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default())
}

/// A device pairs with a running host using nothing but its connection code.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a running host and a fresh connection code"]
async fn a_device_pairs_with_the_code() {
    let code = vetro_tunnel::tg::PairingCode::parse(&token("VETRO_TG_CODE_FILE")).expect("code");
    let link = connect(&code.tg).expect("connect");
    let (secret, public) = vetro_tunnel::tg::new_exchange();
    let body = serde_json::json!({
        "one_time_token": code.token, "app_name": "live-test", "device_name": "Telegram test client", "public_key_b64": public
    })
    .to_string();
    let started = Instant::now();
    let (status, answer) = request(&link, "POST", "/api/v1/pairing/complete", "", &body).await;
    println!("pairing: {status} in {:.2}s", started.elapsed().as_secs_f64());
    assert_eq!(status, 200, "{answer}");
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("json");
    assert!(answer["access_token"].is_null(), "the token must not travel under the key of the code");
    let code_key = code.tg.key().expect("key");
    let host_public = answer["tg_public_key"].as_str().expect("host public key");
    let key = vetro_tunnel::tg::exchange_key(&code_key, secret, host_public).expect("exchange");
    let access = vetro_tunnel::tg::open_text(&key, answer["tg_sealed_token"].as_str().expect("sealed token")).expect("open");
    drop(link);
    let link = connect(&TgRoute { psk: vetro_tunnel::tg::encode_key(&key), ..code.tg.clone() }).expect("reconnect");

    let started = Instant::now();
    let (status, _) = request(&link, "GET", "/api/v1/health", &access, "").await;
    println!("health: {status} in {:.2}s", started.elapsed().as_secs_f64());
    assert_eq!(status, 200);
    let (status, _) = request(&link, "GET", "/api/v1/telegram", &access, "").await;
    println!("host-only settings from the device: {status}");
    assert_eq!(status, 403);
}
