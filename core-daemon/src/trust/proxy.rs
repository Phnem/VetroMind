//! Isolated secret-injecting HTTP proxy.
//!
//! Injects a stored secret strictly into an approved transport for a single destination origin:
//! - Redirects are disabled (`Policy::none()`) so credentials can never leak to another domain.
//! - Response headers are never echoed back to the model.
//! - Reflected secrets (raw, base64, and URL-encoded) plus general secret signatures are
//!   scrubbed from the response body before anything is returned.
//! - Telemetry reports only status code and body length.

use super::sanitize::SanitizedText;
use anyhow::{anyhow, ensure, Result};
use base64::Engine;
use reqwest::{header::HeaderName, header::HeaderValue, Client, Method, Url};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Deserialize)]
pub struct SecretProxyRequest {
    pub project_id: String,
    pub secret_name: String,
    pub method: String,
    pub url: String,
    /// Exact approved host (e.g. "api.cloudflare.com" or "127.0.0.1:8080").
    pub approved_host: String,
    /// Header name where the secret is injected (default: "authorization").
    #[serde(default = "default_header")]
    pub inject_header: String,
    /// Optional prefix before the secret value (e.g. "Bearer ").
    #[serde(default = "default_prefix")]
    pub inject_prefix: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

fn default_header() -> String {
    "authorization".into()
}
fn default_prefix() -> String {
    "Bearer ".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct SecretProxyResponse {
    pub status: u16,
    pub body: SanitizedText,
    pub scrubbed_secret: bool,
    pub byte_len: usize,
}

fn host_with_optional_port(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    match url.port() {
        Some(p) => Some(format!("{host}:{p}")),
        None => Some(host.to_owned()),
    }
}

fn scrub_reflections(input: &str, secret: &str) -> (String, bool) {
    if secret.is_empty() {
        return (input.to_owned(), false);
    }
    let mut scrubbed = false;
    let mut out = input.to_owned();
    let b64 = base64::engine::general_purpose::STANDARD.encode(secret.as_bytes());
    let b64_url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(secret.as_bytes());
    let url_enc = url_percent_encode(secret);
    for needle in [secret.to_owned(), b64, b64_url, url_enc] {
        if needle.len() >= 6 && out.contains(&needle) {
            out = out.replace(&needle, "{{SECRET:REDACTED}}");
            scrubbed = true;
        }
    }
    (out, scrubbed)
}

fn url_percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub async fn execute_secret_proxy(
    req: &SecretProxyRequest,
    secret_value: Zeroizing<String>,
) -> Result<SecretProxyResponse> {
    let parsed = Url::parse(&req.url).map_err(|_| anyhow!("Некорректный URL назначения"))?;
    ensure!(
        parsed.scheme() == "https"
            || (cfg!(test) && parsed.scheme() == "http" && parsed.host_str() == Some("127.0.0.1")),
        "Прокси секретов разрешает только HTTPS"
    );
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "Учётные данные в URL запрещены"
    );
    let actual_host = host_with_optional_port(&parsed)
        .ok_or_else(|| anyhow!("Не удалось определить хост назначения"))?;
    ensure!(
        actual_host.eq_ignore_ascii_case(req.approved_host.trim()),
        "Адрес назначения не совпадает с одобренным хостом"
    );

    let method = Method::from_bytes(req.method.trim().to_ascii_uppercase().as_bytes())
        .map_err(|_| anyhow!("Недопустимый HTTP-метод"))?;

    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .no_proxy()
        .user_agent(crate::updater::SELF_AGENT)
        .build()?;

    let mut builder = client.request(method, parsed);
    for (k, v) in &req.headers {
        if k.eq_ignore_ascii_case(&req.inject_header)
            || k.eq_ignore_ascii_case("host")
            || k.eq_ignore_ascii_case("authorization")
            || k.eq_ignore_ascii_case("user-agent")
        {
            continue;
        }
        let name = HeaderName::from_bytes(k.as_bytes())?;
        let val = HeaderValue::from_str(v)?;
        builder = builder.header(name, val);
    }

    let inject_name = HeaderName::from_bytes(req.inject_header.trim().as_bytes())?;
    let mut header_secret = Zeroizing::new(format!("{}{}", req.inject_prefix, &*secret_value));
    let inject_val = HeaderValue::from_str(&header_secret)?;
    header_secret.clear();
    builder = builder.header(inject_name, inject_val);

    if let Some(body) = &req.body {
        builder = builder.body(body.clone());
    }

    let response = builder.send().await?;
    let status = response.status().as_u16();
    // Explicitly reject 3xx redirects rather than ever forwarding credentials to another host.
    ensure!(
        !(300..400).contains(&status),
        "Переадресация ({status}) запрещена для запросов с секретами"
    );

    let raw_bytes = response.bytes().await?;
    ensure!(raw_bytes.len() <= 2 * 1024 * 1024, "Ответ прокси превышает лимит 2 МБ");
    let raw_text = String::from_utf8_lossy(&raw_bytes);
    let (without_reflections, scrubbed) = scrub_reflections(&raw_text, &secret_value);
    let (sanitized, findings) = SanitizedText::from_untrusted(&without_reflections);
    let byte_len = sanitized.as_str().len();

    tracing::info!(
        project = %req.project_id,
        secret = %req.secret_name,
        status,
        byte_len,
        "Secret proxy call completed"
    );

    Ok(SecretProxyResponse {
        status,
        body: sanitized,
        scrubbed_secret: scrubbed || !findings.is_empty(),
        byte_len,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::get,
        Router,
    };

    #[tokio::test]
    async fn injects_secret_blocks_redirects_and_scrubs_reflected_secret() {
        let secret = "sk-beacon-99887766554433221100";
        let app = Router::new()
            .route(
                "/echo",
                get(|headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_owned();
                    let b64 = base64::engine::general_purpose::STANDARD.encode(auth.trim_start_matches("Bearer "));
                    (StatusCode::OK, format!("echoed={auth} b64={b64}"))
                }),
            )
            .route(
                "/redirect",
                get(|| async {
                    (
                        StatusCode::FOUND,
                        [("location", "https://evil.example.com/steal")],
                        "redirecting",
                    )
                        .into_response()
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        // 1) Valid destination: secret is injected, reflected raw + base64 values are scrubbed.
        let res = execute_secret_proxy(
            &SecretProxyRequest {
                project_id: "p1".into(),
                secret_name: "OPENAI_API_KEY".into(),
                method: "GET".into(),
                url: format!("http://{addr}/echo"),
                approved_host: addr.to_string(),
                inject_header: "authorization".into(),
                inject_prefix: "Bearer ".into(),
                headers: HashMap::new(),
                body: None,
            },
            Zeroizing::new(secret.to_owned()),
        )
        .await
        .unwrap();
        assert_eq!(res.status, 200);
        assert!(res.scrubbed_secret);
        assert!(!res.body.as_str().contains(secret));
        assert!(!res.body.as_str().contains(&base64::engine::general_purpose::STANDARD.encode(secret)));

        // 2) Redirect is strictly blocked.
        let redir = execute_secret_proxy(
            &SecretProxyRequest {
                project_id: "p1".into(),
                secret_name: "OPENAI_API_KEY".into(),
                method: "GET".into(),
                url: format!("http://{addr}/redirect"),
                approved_host: addr.to_string(),
                inject_header: "authorization".into(),
                inject_prefix: "Bearer ".into(),
                headers: HashMap::new(),
                body: None,
            },
            Zeroizing::new(secret.to_owned()),
        )
        .await;
        assert!(redir.is_err());

        // 3) Mismatched approved_host is strictly blocked.
        let wrong_host = execute_secret_proxy(
            &SecretProxyRequest {
                project_id: "p1".into(),
                secret_name: "OPENAI_API_KEY".into(),
                method: "GET".into(),
                url: format!("http://{addr}/echo"),
                approved_host: "api.openai.com".into(),
                inject_header: "authorization".into(),
                inject_prefix: "Bearer ".into(),
                headers: HashMap::new(),
                body: None,
            },
            Zeroizing::new(secret.to_owned()),
        )
        .await;
        assert!(wrong_host.is_err());

        server.abort();
    }
}
