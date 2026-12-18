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

fn data_path(id: &str) -> Result<PathBuf> {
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
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// The host fetches only from private LAN addresses or from the relay the user configured.
/// Loopback is refused so a client cannot make the host call its own API.
pub fn allowed_pull_url(url: &reqwest::Url, relay: Option<&str>) -> bool {
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if let Some(relay) = relay.and_then(|r| reqwest::Url::parse(r).ok()) {
        if relay.scheme() == "https"
            && url.scheme() == "https"
            && relay.host_str() == url.host_str()
            && relay.port_or_known_default() == url.port_or_known_default()
        {
            return true;
        }
    }
    url.host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']'))
        .and_then(|h| h.parse::<IpAddr>().ok())
        .is_some_and(private_ip)
}

/// Writes a byte stream into the media directory, enforcing the size limit while it arrives.
pub async fn store_stream<S, B, E>(id: &str, name: &str, mime: Option<&str>, source: &str, mut stream: S) -> Result<MediaMeta>
where
    S: futures_util::Stream<Item = std::result::Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    E: std::fmt::Display,
{
    let final_path = data_path(id)?;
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
        let Some(text) = message.get("content").and_then(|c| c.as_str()).map(str::to_string) else { continue };
        if !text.contains(MARKER_OPEN) {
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
        let ok = |s: &str| allowed_pull_url(&reqwest::Url::parse(s).unwrap(), Some("https://relay.example.workers.dev"));
        assert!(ok("http://192.168.1.20:4000/m/x"));
        assert!(ok("http://10.0.0.3/m/x"));
        assert!(ok("https://relay.example.workers.dev/m/abc"));
        assert!(!ok("http://127.0.0.1:11435/api/v1/settings"));
        assert!(!ok("http://8.8.8.8/m/x"));
        assert!(!ok("http://relay.example.workers.dev/m/abc"));
        assert!(!ok("http://user:pw@192.168.1.2/"));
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
}
