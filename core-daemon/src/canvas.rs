//! Snapshot rendering, with no model-provided script execution or app bridges.
use anyhow::{ensure, Context, Result};
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{io::Read, process::Stdio, time::Duration};
use tokio::{process::Command, sync::Semaphore};

static RENDER: Semaphore = Semaphore::const_new(1);

#[derive(serde::Deserialize)]
pub struct Preview {
    kind: String,
    source: String,
}

pub async fn preview(Json(item): Json<Preview>) -> Response {
    match render(&item).await {
        Ok(png) => (
            [("content-type", "image/png"), ("cache-control", "no-store")],
            png,
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":e.to_string()})),
        )
            .into_response(),
    }
}

async fn render(item: &Preview) -> Result<Vec<u8>> {
    ensure!(
        matches!(item.kind.as_str(), "html" | "svg" | "mermaid"),
        "Unsupported format"
    );
    ensure!(
        item.source.len() <= 512 * 1024 && (item.kind != "mermaid" || item.source.len() <= 50_000),
        "Preview is too large"
    );
    let _slot = tokio::time::timeout(Duration::from_secs(20), RENDER.acquire()).await??;
    let browser = crate::tool_binaries::find_system_browser()
        .context("Для Canvas на ПК нужен Chrome, Chromium или Edge")?;
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let src = STANDARD.encode(item.source.as_bytes());
    let mut scripts = String::new();
    for (name, data) in [
        (
            "purify",
            include_bytes!("../assets/canvas/purify.js.gz").as_slice(),
        ),
        (
            "mermaid",
            include_bytes!("../assets/canvas/mermaid.js.gz").as_slice(),
        ),
    ] {
        if name == "mermaid" && item.kind != "mermaid" {
            continue;
        }
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(data).read_to_end(&mut bytes)?;
        tokio::fs::write(dir.join(format!("{name}.js")), bytes).await?;
        scripts.push_str(&format!(
            r#"<script nonce="{nonce}" src="{name}.js"></script>"#
        ));
    }
    let page = include_str!("../assets/canvas/preview.html")
        .replace("@libraries@", &scripts)
        .replace("@nonce@", &nonce)
        .replace("@kind@", &item.kind)
        .replace("@source@", &src);
    let input = dir.join("canvas.html");
    let output = dir.join("preview.png");
    tokio::fs::write(&input, page).await?;
    let url = reqwest::Url::from_file_path(&input).map_err(|_| anyhow::anyhow!("Preview path"))?;
    let mut cmd = Command::new(browser);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.args([
        "--headless",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-gpu",
        "--host-resolver-rules=MAP * ~NOTFOUND",
        "--proxy-server=127.0.0.1:1",
        "--proxy-bypass-list=<-loopback>",
        "--hide-scrollbars",
        "--window-size=1200,1000",
        "--virtual-time-budget=4000",
        "--force-device-scale-factor=1",
    ])
    .arg(format!("--user-data-dir={}", dir.join("profile").display()))
    .arg(format!("--screenshot={}", output.display()))
    .arg(url.as_str())
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    let status = tokio::time::timeout(Duration::from_secs(20), cmd.status()).await??;
    ensure!(status.success(), "Preview failed");
    let png = tokio::fs::read(output).await?;
    ensure!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "Missing preview");
    Ok(png)
}

#[tokio::test]
async fn rejects_unknown_formats_before_starting_browser() {
    assert!(render(&Preview {
        kind: "js".into(),
        source: String::new()
    })
    .await
    .is_err());
    assert!(render(&Preview {
        kind: "mermaid".into(),
        source: "X".repeat(50001)
    })
    .await
    .is_err());
}
