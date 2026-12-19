//! One-click deployment of the Vetro Mind relay (media hand-off and the encrypted tunnel) to the user's own Cloudflare account.
//!
//! Cloudflare offers no third-party OAuth for Workers, so the user brings an API token (template
//! "Edit Cloudflare Workers") and their Account ID. The host uploads `relay/cloudflare/worker.js` as a
//! module Worker with a SQLite-backed Durable Object (the only kind the free plan allows), generates the
//! relay secret itself, switches on the workers.dev address and stores URL + secret for the media path.

use anyhow::{anyhow, bail, Context, Result};
use rand::RngCore;
use reqwest::Client;
use serde_json::{json, Value};

pub const WORKER_SOURCE: &str = include_str!("../../relay/cloudflare/worker.js");
pub const DEFAULT_WORKER_NAME: &str = "vetro-mind-relay";
const API: &str = "https://api.cloudflare.com/client/v4";

pub struct Deployed {
    pub url: String,
    pub relay_secret: String,
    pub redeployed: bool,
}

pub fn valid_account_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn valid_worker_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn new_relay_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// The upload endpoint takes multipart/form-data; building the two parts by hand avoids pulling in a
/// multipart dependency for one request.
pub fn multipart_body(boundary: &str, metadata: &Value, script: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(script.len() + 1024);
    let mut part = |name: &str, filename: Option<&str>, content_type: &str, data: &[u8]| {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"").as_bytes());
        if let Some(f) = filename {
            body.extend_from_slice(format!("; filename=\"{f}\"").as_bytes());
        }
        body.extend_from_slice(format!("\r\nContent-Type: {content_type}\r\n\r\n").as_bytes());
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    };
    part("metadata", None, "application/json", metadata.to_string().as_bytes());
    part("worker.js", Some("worker.js"), "application/javascript+module", script.as_bytes());
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

/// Which Durable Object migration the upload carries. Workers made by 0.4 hold only `MediaObject` (tag v1);
/// 0.5 adds `TunnelRoom` (tag v2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Migration {
    /// Nothing deployed yet: create both classes.
    Fresh,
    /// A 0.4 relay is live: add the tunnel class on top of it.
    FromV1,
    /// Already at the current tag: upload code only.
    Current,
}

pub fn worker_metadata(relay_secret: &str, migration: Migration) -> Value {
    let mut meta = json!({
        "main_module": "worker.js",
        "compatibility_date": "2025-01-01",
        "bindings": [
            { "type": "durable_object_namespace", "name": "MEDIA", "class_name": "MediaObject" },
            { "type": "durable_object_namespace", "name": "TUNNEL", "class_name": "TunnelRoom" },
            { "type": "secret_text", "name": "RELAY_TOKEN", "text": relay_secret },
        ],
    });
    match migration {
        Migration::Fresh => {
            meta["migrations"] = json!({ "new_tag": "v2", "new_sqlite_classes": ["MediaObject", "TunnelRoom"] });
        }
        Migration::FromV1 => {
            meta["migrations"] = json!({ "old_tag": "v1", "new_tag": "v2", "new_sqlite_classes": ["TunnelRoom"] });
        }
        Migration::Current => {}
    }
    meta
}

/// The migration tag Cloudflare has on record for an existing Worker, if it reports one.
async fn migration_tag(http: &Client, account: &str, token: &str, worker: &str) -> Option<String> {
    let list = call(http.get(format!("{API}/accounts/{account}/workers/scripts")).bearer_auth(token)).await.ok()?;
    list["result"]
        .as_array()?
        .iter()
        .find(|w| w["id"].as_str() == Some(worker))
        .and_then(|w| w["migration_tag"].as_str().map(str::to_string))
}

/// Cloudflare's errors are `{ "errors": [{ "code", "message" }] }`; surface them without the token.
fn api_error(status: reqwest::StatusCode, body: &Value) -> anyhow::Error {
    let detail = body["errors"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|e| Some(format!("{} (код {})", e["message"].as_str()?, e["code"])))
                .collect::<Vec<_>>()
                .join("; ")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("HTTP {status}"));
    let hint = match status.as_u16() {
        401 | 403 => ". Проверьте токен: нужен шаблон «Edit Cloudflare Workers» и доступ к этому аккаунту",
        _ => "",
    };
    anyhow!("Cloudflare: {detail}{hint}")
}

async fn call(req: reqwest::RequestBuilder) -> Result<Value> {
    let resp = req.send().await.context("Cloudflare недоступен")?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if status.is_success() && body["success"].as_bool().unwrap_or(true) {
        Ok(body)
    } else {
        Err(api_error(status, &body))
    }
}

/// workers.dev needs an account subdomain; most accounts already have one, otherwise register a random one.
async fn ensure_subdomain(http: &Client, account: &str, token: &str) -> Result<String> {
    let url = format!("{API}/accounts/{account}/workers/subdomain");
    let existing = http.get(&url).bearer_auth(token).send().await.context("Cloudflare недоступен")?;
    if existing.status().is_success() {
        let body: Value = existing.json().await.unwrap_or(Value::Null);
        if let Some(sub) = body["result"]["subdomain"].as_str().filter(|s| !s.is_empty()) {
            return Ok(sub.to_string());
        }
    } else if matches!(existing.status().as_u16(), 401 | 403) {
        let body: Value = existing.json().await.unwrap_or(Value::Null);
        return Err(api_error(reqwest::StatusCode::FORBIDDEN, &body));
    }
    let mut suffix = [0u8; 3];
    rand::thread_rng().fill_bytes(&mut suffix);
    let wanted = format!("vetro-{}", hex::encode(suffix));
    call(http.put(&url).bearer_auth(token).json(&json!({ "subdomain": wanted }))).await?;
    Ok(wanted)
}

pub async fn deploy(
    http: &Client,
    account: &str,
    token: &str,
    worker: &str,
    reuse_secret: Option<String>,
) -> Result<Deployed> {
    if !valid_account_id(account) {
        bail!("Account ID — это 32 символа 0-9 a-f, его видно на главной странице Cloudflare справа");
    }
    if !valid_worker_name(worker) {
        bail!("Имя Worker: строчные латинские буквы, цифры и дефис");
    }
    let script_url = format!("{API}/accounts/{account}/workers/scripts/{worker}");
    // A redeploy must not repeat a Durable Object migration that already ran.
    let exists = http.get(&script_url).bearer_auth(token).send().await.context("Cloudflare недоступен")?;
    if matches!(exists.status().as_u16(), 401 | 403) {
        let body: Value = exists.json().await.unwrap_or(Value::Null);
        return Err(api_error(reqwest::StatusCode::FORBIDDEN, &body));
    }
    let redeployed = exists.status().is_success();
    let secret = reuse_secret.filter(|s| s.len() >= 32).unwrap_or_else(new_relay_secret);

    let first = if !redeployed {
        Migration::Fresh
    } else if migration_tag(http, account, token, worker).await.as_deref() == Some("v2") {
        Migration::Current
    } else {
        Migration::FromV1
    };
    let upload = |migration: Migration| {
        let boundary = format!("vetro{}", new_relay_secret());
        let body = multipart_body(&boundary, &worker_metadata(&secret, migration), WORKER_SOURCE);
        call(
            http.put(&script_url)
                .bearer_auth(token)
                .header("content-type", format!("multipart/form-data; boundary={boundary}"))
                .body(body),
        )
    };
    if let Err(e) = upload(first).await {
        // Cloudflare did not report a tag we could read and our guess was wrong: try the other redeploy form once.
        let text = format!("{e:#}").to_lowercase();
        let other = match first {
            Migration::FromV1 if text.contains("migration") || text.contains("tag") => Migration::Current,
            Migration::Current if text.contains("migration") || text.contains("class") => Migration::FromV1,
            _ => return Err(e),
        };
        upload(other).await?;
    }

    call(
        http.post(format!("{script_url}/subdomain"))
            .bearer_auth(token)
            .json(&json!({ "enabled": true })),
    )
    .await?;
    let sub = ensure_subdomain(http, account, token).await?;
    Ok(Deployed { url: format!("https://{worker}.{sub}.workers.dev"), relay_secret: secret, redeployed })
}

pub async fn remove(http: &Client, account: &str, token: &str, worker: &str) -> Result<()> {
    if !valid_account_id(account) || !valid_worker_name(worker) {
        bail!("Некорректные данные аккаунта");
    }
    let resp = http
        .delete(format!("{API}/accounts/{account}/workers/scripts/{worker}?force=true"))
        .bearer_auth(token)
        .send()
        .await
        .context("Cloudflare недоступен")?;
    if resp.status().is_success() || resp.status().as_u16() == 404 {
        return Ok(());
    }
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    Err(api_error(status, &body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids() {
        assert!(valid_account_id("0123456789abcdef0123456789ABCDEF"));
        assert!(!valid_account_id("abc"));
        assert!(!valid_account_id("zzzz456789abcdef0123456789abcdef"));
        assert!(valid_worker_name("vetro-mind-relay"));
        assert!(!valid_worker_name("Bad_Name"));
        assert!(!valid_worker_name("-x"));
    }

    #[test]
    fn multipart_has_both_parts_and_closing_boundary() {
        let meta = worker_metadata("s".repeat(64).as_str(), Migration::Fresh);
        let body = String::from_utf8(multipart_body("B", &meta, "export default {};")).unwrap();
        assert!(body.contains("name=\"metadata\""));
        assert!(body.contains("name=\"worker.js\"; filename=\"worker.js\""));
        assert!(body.contains("application/javascript+module"));
        assert!(body.ends_with("--B--\r\n"));
        assert!(body.contains("new_sqlite_classes"));
    }

    #[test]
    fn migrations_follow_what_is_already_deployed() {
        let fresh = worker_metadata("secret", Migration::Fresh);
        assert_eq!(fresh["migrations"]["new_sqlite_classes"], json!(["MediaObject", "TunnelRoom"]));
        let upgrade = worker_metadata("secret", Migration::FromV1);
        assert_eq!(upgrade["migrations"]["old_tag"], "v1");
        assert_eq!(upgrade["migrations"]["new_sqlite_classes"], json!(["TunnelRoom"]));
        let current = worker_metadata("secret", Migration::Current);
        assert!(current.get("migrations").is_none());
        assert_eq!(current["bindings"][2]["name"], "RELAY_TOKEN");
        assert_eq!(current["bindings"][1]["name"], "TUNNEL");
    }

    #[test]
    fn worker_source_is_embedded_and_exports_durable_object() {
        assert!(WORKER_SOURCE.contains("export class MediaObject"));
        assert!(WORKER_SOURCE.contains("export class TunnelRoom"));
        assert_eq!(new_relay_secret().len(), 64);
    }
}
