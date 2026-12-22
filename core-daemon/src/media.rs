//! Chat attachments (photos and files) delivered by a phone or any other client.
//!
//! Direct path: the client caches the file, gives it a UUID and sends only that UUID plus its LAN
//! addresses to `POST /api/v1/media/pull`. The host then fetches the bytes itself.
//! Fallback path: the client uploads to a Cloudflare relay and sends the relay URL to the same
//! endpoint. Last resort: the client streams the bytes straight to `PUT /api/v1/media/{id}`.

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::OnceLock;
use tokio::io::AsyncWriteExt;

static MEDIA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The relay accepts up to 100 MB on the free Cloudflare plan; the host mirrors that limit.
pub const MAX_BYTES: u64 = 100 * 1024 * 1024;
const MARKER_OPEN: &str = "⟦media:";
const MARKER_CLOSE: char = '⟧';
/// Local models only get pictures they can decode. Larger ones are skipped, not sent truncated.
const MAX_INLINE_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaMeta {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub source: String,
    pub created_at_ms: i64,
}

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = MEDIA_DIR.set(dir);
    cleanup_old(30);
}

fn dir() -> Result<&'static PathBuf> {
    MEDIA_DIR.get().ok_or_else(|| anyhow!("Хранилище вложений не готово"))
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::parse_str(id).is_ok()
}

pub fn data_path(id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        bail!("Некорректный идентификатор вложения");
    }
    Ok(dir()?.join(id))
}

fn meta_path(id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        bail!("Некорректный идентификатор вложения");
    }
    Ok(dir()?.join(format!("{id}.json")))
}

pub fn read_meta(id: &str) -> Option<MediaMeta> {
    let text = std::fs::read_to_string(meta_path(id).ok()?).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let limited: String = trimmed.chars().take(120).collect();
    if limited.is_empty() { "file".into() } else { limited }
}

pub fn guess_mime(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("heic") => "image/heic",
        Some("txt" | "md" | "log") => "text/plain",
        Some("json") => "application/json",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn private_ip(ip: IpAddr) -> bool {
    match ip {
        // Link-local (169.254/16, fe80::/10) is excluded: that is where cloud metadata services live.
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

/// The host fetches only `/m/<id>` from a private LAN address on an unprivileged port (the phone's
/// one-file server), or `/m/<uuid>` from the relay the user configured. Loopback and link-local
/// addresses are refused so a client cannot make the host call its own API or a metadata service.
pub fn allowed_pull_url(url: &reqwest::Url, id: &str, relay: Option<&str>) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    if let Some(relay) = relay.and_then(|r| reqwest::Url::parse(r).ok()) {
        if relay.scheme() == "https"
            && url.scheme() == "https"
            && relay.host_str() == url.host_str()
            && relay.port_or_known_default() == url.port_or_known_default()
            && url.path().strip_prefix("/m/").is_some_and(valid_id)
        {
            return true;
        }
    }
    url.path() == format!("/m/{id}")
        && url.port().is_some_and(|p| p >= 1024)
        && url
            .host_str()
            .map(|h| h.trim_start_matches('[').trim_end_matches(']'))
            .and_then(|h| h.parse::<IpAddr>().ok())
            .is_some_and(private_ip)
}

/// A short-lived upload ticket for the relay: `<expiry unix s>.<hex HMAC-SHA256>`. The relay holds the
/// same secret and verifies it, so paired clients never see the secret itself.
pub fn mint_relay_ticket(secret: &str, max_bytes: u64) -> String {
    let exp = chrono::Utc::now().timestamp() + 300;
    format!("{exp}.{}", hex::encode(hmac_sha256(secret.as_bytes(), format!("upload|{exp}|{max_bytes}").as_bytes())))
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Writes a byte stream into the media directory, enforcing the size limit while it arrives.
pub async fn store_stream<S, B, E>(id: &str, name: &str, mime: Option<&str>, source: &str, mut stream: S) -> Result<MediaMeta>
where
    S: futures_util::Stream<Item = std::result::Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
{
    let final_path = data_path(id)?;
    if final_path.exists() {
        bail!("Вложение с таким идентификатором уже существует");
    }
    let tmp = final_path.with_extension("part");
    let mut file = tokio::fs::File::create(&tmp).await?;
    let mut size = 0u64;
    let outcome: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| anyhow!("{e}"))?;
            size += chunk.as_ref().len() as u64;
            if size > MAX_BYTES {
                bail!("Вложение больше 100 МБ");
            }
            file.write_all(chunk.as_ref()).await?;
        }
        file.flush().await?;
        if size == 0 {
            bail!("Пустое вложение");
        }
        Ok(())
    }
    .await;
    drop(file);
    if let Err(e) = outcome {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    if final_path.exists() {
        let _ = tokio::fs::remove_file(&tmp).await;
        bail!("Вложение с таким идентификатором уже существует");
    }
    tokio::fs::rename(&tmp, &final_path).await?;
    let name = sanitize_name(name);
    let meta = MediaMeta {
        id: id.to_string(),
        mime: mime
            .filter(|m| !m.is_empty() && m.len() < 100)
            .map(str::to_string)
            .unwrap_or_else(|| guess_mime(&name).into()),
        name,
        size,
        source: source.to_string(),
        created_at_ms: chrono::Utc::now().timestamp_millis(),
    };
    tokio::fs::write(meta_path(id)?, serde_json::to_vec(&meta)?).await?;
    Ok(meta)
}

pub async fn read_bytes(id: &str) -> Result<(MediaMeta, Vec<u8>)> {
    let meta = read_meta(id).ok_or_else(|| anyhow!("Вложение не найдено"))?;
    let bytes = tokio::fs::read(data_path(id)?).await?;
    Ok((meta, bytes))
}

pub fn cleanup_old(days: u64) {
    let Ok(dir) = dir() else { return };
    let limit = std::time::Duration::from_secs(days * 86_400);
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > limit);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Replaces `⟦media:UUID|name|size⟧` markers in chat messages with OpenAI-style image parts.
/// Pictures are read from the media directory; other attachments become a plain text note.
pub fn inline_images(body: &mut serde_json::Value) {
    let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) else { return };
    for message in messages {
        // Only the user attaches things. A marker anywhere else, a tool's output sent as a user message in
        // textual tool mode included, is just text: it must not pull a stored picture into the request.
        if message["role"] != "user" {
            continue;
        }
        let Some(text) = message.get("content").and_then(|c| c.as_str()).map(str::to_string) else { continue };
        if !text.contains(MARKER_OPEN) || text.starts_with("<tool_response") {
            continue;
        }
        let mut parts = Vec::new();
        let mut plain = String::new();
        let mut rest = text.as_str();
        while let Some(start) = rest.find(MARKER_OPEN) {
            plain.push_str(&rest[..start]);
            let after = &rest[start + MARKER_OPEN.len()..];
            let Some(end) = after.find(MARKER_CLOSE) else {
                plain.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let mut fields = after[..end].split('|');
            let id = fields.next().unwrap_or_default();
            let label = fields.next().unwrap_or("файл");
            match read_meta(id) {
                Some(meta) if meta.mime.starts_with("image/") && meta.size <= MAX_INLINE_IMAGE_BYTES => {
                    if let Some(bytes) = data_path(id).ok().and_then(|p| std::fs::read(p).ok()) {
                        if !plain.trim().is_empty() {
                            parts.push(serde_json::json!({ "type": "text", "text": std::mem::take(&mut plain) }));
                        }
                        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                        parts.push(serde_json::json!({
                            "type": "image_url",
                            "image_url": { "url": format!("data:{};base64,{encoded}", meta.mime) }
                        }));
                    }
                }
                Some(meta) if !meta.mime.starts_with("image/") => {
                    plain.push_str(&format!("[вложение: {label}. Его содержимое здесь недоступно: в режиме агента файл можно открыть]"))
                }
                _ => plain.push_str(&format!("[вложение: {label}]")),
            }
            rest = &after[end + MARKER_CLOSE.len_utf8()..];
        }
        plain.push_str(rest);
        if parts.is_empty() {
            message["content"] = serde_json::Value::String(plain);
        } else {
            if !plain.trim().is_empty() {
                parts.push(serde_json::json!({ "type": "text", "text": plain }));
            }
            message["content"] = serde_json::Value::Array(parts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges_only() {
        let id = "0b9f3c0e-6d1a-4c53-9a77-5d2f0e8a1b44";
        let relay_id = "7c1d2e3f-0a4b-4c5d-8e6f-1a2b3c4d5e6f";
        let ok = |s: &str| allowed_pull_url(&reqwest::Url::parse(s).unwrap(), id, Some("https://relay.example.workers.dev"));
        assert!(ok(&format!("http://192.168.1.20:4000/m/{id}")));
        assert!(ok(&format!("http://10.0.0.3:41234/m/{id}")));
        assert!(ok(&format!("https://relay.example.workers.dev/m/{relay_id}")));
        assert!(!ok(&format!("http://10.0.0.3/m/{id}")), "default port is refused");
        assert!(!ok(&format!("http://192.168.1.20:80/m/{id}")), "privileged port is refused");
        assert!(!ok("http://192.168.1.20:4000/api/v1/settings"), "only /m/<id>");
        assert!(!ok(&format!("http://192.168.1.20:4000/m/{relay_id}")), "id must match");
        assert!(!ok("http://127.0.0.1:11435/api/v1/settings"));
        assert!(!ok(&format!("http://169.254.169.254:8080/m/{id}")), "link-local / metadata");
        assert!(!ok(&format!("http://[fe80::1]:4000/m/{id}")));
        assert!(!ok(&format!("http://8.8.8.8:4000/m/{id}")));
        assert!(!ok(&format!("http://relay.example.workers.dev/m/{relay_id}")));
        assert!(!ok("https://relay.example.workers.dev/media"));
        assert!(!ok(&format!("http://user:pw@192.168.1.2:4000/m/{id}")));
    }

    #[test]
    fn relay_ticket_matches_hmac_vector() {
        // RFC 4231 test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex::encode(mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        let t = mint_relay_ticket("secret", MAX_BYTES);
        let (exp, sig) = t.split_once('.').unwrap();
        assert!(exp.parse::<i64>().unwrap() > chrono::Utc::now().timestamp());
        assert_eq!(sig.len(), 64);
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(sanitize_name("../a:b?.png"), "_a_b_.png");
        assert_eq!(sanitize_name("..."), "file");
    }

    #[test]
    fn markers_without_files_become_text() {
        let mut body = serde_json::json!({"messages":[{"role":"user","content":"привет ⟦media:00000000-0000-4000-8000-000000000000|a.jpg|3⟧"}]});
        inline_images(&mut body);
        assert_eq!(body["messages"][0]["content"], "привет [вложение: a.jpg]");
    }

    #[test]
    fn markers_outside_the_users_own_words_stay_text() {
        let marker = "⟦media:00000000-0000-4000-8000-000000000000|a.jpg|3⟧";
        let sent = serde_json::json!({"messages":[
            {"role":"system","content":marker},
            {"role":"assistant","content":marker},
            {"role":"tool","content":marker},
            {"role":"user","content":format!("<tool_response name=\"web_fetch\">\n{marker}\n</tool_response>")},
        ]});
        let mut body = sent.clone();
        inline_images(&mut body);
        assert_eq!(body, sent);
    }
}
