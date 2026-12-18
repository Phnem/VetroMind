//! Встроенный Web Search / Fetch (без обязательного Docker).
//! - Лёгкий headless-фетчер страниц на Rust с защитой от SSRF, лимитом размера и очисткой HTML.
//! - Поиск через локальный SearXNG (если настроен) или лёгкий публичный fallback (DuckDuckGo / Wikipedia).

use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;

const MAX_FETCH_BYTES: usize = 256 * 1024;
const FETCH_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebFetchResult {
    pub url: String,
    pub title: String,
    pub text: String,
    pub truncated: bool,
    pub fetched_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebSearchItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebSearchResponse {
    pub query: String,
    pub engine: String,
    pub fetched_at_ms: i64,
    pub disclosure: String,
    pub results: Vec<WebSearchItem>,
}

/// Загружает страницу без cookies и профиля пользователя, извлекая чистый текст и заголовок.
pub async fn fetch_page(client: &Client, raw_url: &str, allow_localhost: bool) -> Result<WebFetchResult> {
    let parsed = reqwest::Url::parse(raw_url.trim()).context("Некорректный URL")?;
    ensure!(
        matches!(parsed.scheme(), "http" | "https"),
        "Поддерживаются только http:// и https://"
    );
    let host = parsed.host_str().context("URL без имени хоста")?;
    validate_target_host(host, allow_localhost)?;

    let resp = client
        .get(parsed.clone())
        .header("Accept", "text/html, text/plain, application/json;q=0.9")
        .timeout(Duration::from_secs(FETCH_TIMEOUT_SECS))
        .send()
        .await
        .context("Не удалось загрузить страницу")?;
    ensure!(
        resp.status().is_success(),
        "Сервер вернул HTTP {}",
        resp.status().as_u16()
    );

    let bytes = resp.bytes().await?;
    let truncated = bytes.len() > MAX_FETCH_BYTES;
    let slice = &bytes[..bytes.len().min(MAX_FETCH_BYTES)];
    let raw_html = String::from_utf8_lossy(slice);
    let title = extract_html_title(&raw_html).unwrap_or_else(|| host.to_string());
    let text = html_to_clean_text(&raw_html);

    Ok(WebFetchResult {
        url: parsed.to_string(),
        title,
        text: text.chars().take(16_000).collect(),
        truncated,
        fetched_at_ms: chrono::Utc::now().timestamp_millis(),
    })
}

/// Веб-поиск: при наличии локального SearXNG опрашивает его, иначе использует приватный запрос к Wikipedia/DDG.
pub async fn web_search(
    client: &Client,
    query: &str,
    searxng_url: Option<&str>,
    limit: usize,
) -> Result<WebSearchResponse> {
    let q = query.trim();
    ensure!(!q.is_empty(), "Введите поисковый запрос");
    let cap = limit.clamp(1, 10);
    let now = chrono::Utc::now().timestamp_millis();

    if let Some(base) = searxng_url.filter(|s| !s.trim().is_empty()) {
        let url = format!("{}/search?format=json&q={}", base.trim_end_matches('/'), encode_q(q));
        if let Ok(resp) = client
            .get(&url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<serde_json::Value>().await {
                    let items: Vec<WebSearchItem> = val["results"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .take(cap)
                        .filter_map(|r| {
                            Some(WebSearchItem {
                                title: r["title"].as_str()?.to_string(),
                                url: r["url"].as_str()?.to_string(),
                                snippet: r["content"].as_str().unwrap_or("").to_string(),
                                source: r["engine"].as_str().unwrap_or("searxng").to_string(),
                            })
                        })
                        .collect();
                    if !items.is_empty() {
                        return Ok(WebSearchResponse {
                            query: q.into(),
                            engine: "searxng".into(),
                            fetched_at_ms: now,
                            disclosure: "Поиск выполнен через локальный SearXNG без передачи истории чата и cookies.".into(),
                            results: items,
                        });
                    }
                }
            }
        }
    }

    // Лёгкий fallback без Docker: DuckDuckGo Instant Answer + Wikipedia OpenSearch
    let mut results = Vec::new();

    // 1. DuckDuckGo Instant Answer API
    let ddg_url = format!(
        "https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1",
        encode_q(q)
    );
    if let Ok(resp) = client
        .get(&ddg_url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        if let Ok(val) = resp.json::<serde_json::Value>().await {
            if let (Some(abs), Some(u)) = (
                val["AbstractText"].as_str().filter(|s| !s.is_empty()),
                val["AbstractURL"].as_str().filter(|s| !s.is_empty()),
            ) {
                results.push(WebSearchItem {
                    title: val["Heading"].as_str().unwrap_or(q).to_string(),
                    url: u.to_string(),
                    snippet: abs.to_string(),
                    source: "duckduckgo".into(),
                });
            }
            if let Some(topics) = val["RelatedTopics"].as_array() {
                for t in topics.iter().take(cap) {
                    if let (Some(txt), Some(u)) = (t["Text"].as_str(), t["FirstURL"].as_str()) {
                        results.push(WebSearchItem {
                            title: txt.split(" - ").next().unwrap_or(txt).to_string(),
                            url: u.to_string(),
                            snippet: txt.to_string(),
                            source: "duckduckgo".into(),
                        });
                    }
                }
            }
        }
    }

    // 2. Wikipedia OpenSearch (поддерживает и RU, и EN запросы)
    if results.len() < cap {
        let is_cyrillic = q.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
        let wiki_host = if is_cyrillic { "ru.wikipedia.org" } else { "en.wikipedia.org" };
        let wiki_url = format!(
            "https://{wiki_host}/w/api.php?action=opensearch&search={}&limit={}&format=json",
            encode_q(q),
            cap - results.len()
        );
        if let Ok(resp) = client
            .get(&wiki_url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            if let Ok(arr) = resp.json::<serde_json::Value>().await {
                let titles = arr[1].as_array();
                let descs = arr[2].as_array();
                let urls = arr[3].as_array();
                if let (Some(ts), Some(ds), Some(us)) = (titles, descs, urls) {
                    for i in 0..ts.len().min(us.len()) {
                        let title = ts[i].as_str().unwrap_or("").to_string();
                        let snippet = ds.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let url = us[i].as_str().unwrap_or("").to_string();
                        if !title.is_empty() && !url.is_empty() {
                            results.push(WebSearchItem {
                                title,
                                url,
                                snippet,
                                source: "wikipedia".into(),
                            });
                        }
                    }
                }
            }
        }
    }

    results.truncate(cap);
    Ok(WebSearchResponse {
        query: q.into(),
        engine: "lightweight_fetcher".into(),
        fetched_at_ms: now,
        disclosure: "Отправлен только текст поискового запроса (без истории диалога и cookies); внешний сервис видит IP-адрес хоста.".into(),
        results,
    })
}

fn validate_target_host(host: &str, allow_localhost: bool) -> Result<()> {
    let lower = host.to_ascii_lowercase();
    if lower == "metadata.google.internal" || lower == "169.254.169.254" {
        bail!("Доступ к внутренним metadata-адресам запрещён");
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip, allow_localhost) {
            bail!("Адрес {ip} заблокирован политикой безопасности Web Fetch");
        }
        return Ok(());
    }
    if let Ok(addrs) = (host, 80).to_socket_addrs() {
        for sa in addrs {
            if is_blocked_ip(sa.ip(), allow_localhost) {
                bail!("Хост {host} указывает на внутренний адрес {}", sa.ip());
            }
        }
    }
    Ok(())
}

fn is_blocked_ip(ip: IpAddr, allow_localhost: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                !allow_localhost
            } else {
                v4.is_link_local() || v4.is_unspecified() || v4.is_multicast()
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                !allow_localhost
            } else {
                v6.is_unspecified() || v6.is_multicast()
            }
        }
    }
}

pub fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let start = lower.find("<title")?;
    let gt = lower[start..].find('>')? + start + 1;
    let end = lower[gt..].find("</title>")? + gt;
    let raw = decode_html_entities(html[gt..end].trim());
    if raw.is_empty() {
        None
    } else {
        Some(raw)
    }
}

pub fn html_to_clean_text(html: &str) -> String {
    // Вырезаем <script>, <style>, <noscript>
    let mut cleaned = strip_tag_block(html, "script");
    cleaned = strip_tag_block(&cleaned, "style");
    cleaned = strip_tag_block(&cleaned, "noscript");

    let mut out = String::with_capacity(cleaned.len() / 2);
    let mut in_tag = false;
    let mut tag_buf = String::new();

    for ch in cleaned.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            let name = t.trim_start_matches('/').split_whitespace().next().unwrap_or("");
            if matches!(name, "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "tr" | "section" | "article") {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
        } else if in_tag {
            if tag_buf.len() < 32 {
                tag_buf.push(ch);
            }
        } else {
            out.push(ch);
        }
    }

    let decoded = decode_html_entities(&out);
    decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_tag_block(input: &str, tag: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let lower = input.to_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(&open) {
        let start = pos + rel;
        result.push_str(&input[pos..start]);
        if let Some(end_rel) = lower[start..].find(&close) {
            pos = start + end_rel + close.len();
        } else {
            return result;
        }
    }
    result.push_str(&input[pos..]);
    result
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

fn encode_q(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_scripts_and_extracts_title_cleanly() {
        let html = "<html><head><title>Vetro &amp; AI</title><style>body{color:red}</style></head><body><h1>Hello</h1><script>alert(1)</script><p>Local &nbsp; search</p></body></html>";
        assert_eq!(extract_html_title(html).as_deref(), Some("Vetro & AI"));
        let txt = html_to_clean_text(html);
        assert!(txt.contains("Hello"));
        assert!(txt.contains("Local search"));
        assert!(!txt.contains("alert"));
        assert!(!txt.contains("color:red"));
    }

    #[test]
    fn blocks_cloud_metadata_ssrf() {
        assert!(validate_target_host("169.254.169.254", true).is_err());
        assert!(validate_target_host("metadata.google.internal", true).is_err());
        assert!(validate_target_host("127.0.0.1", false).is_err());
        assert!(validate_target_host("127.0.0.1", true).is_ok());
    }
}
