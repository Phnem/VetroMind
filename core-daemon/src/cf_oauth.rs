//! Sign in to Cloudflare with OAuth 2.0 Authorization Code + PKCE (public client, no client secret in the binary).
//!
//! The Vetro Mind OAuth client is registered once by the developer in Cloudflare (Manage Account → OAuth clients,
//! made public after domain verification). Its client id is not a secret and is compiled in through
//! `VETRO_CF_OAUTH_CLIENT_ID`; for a private client of your own it can instead be stored under the secret
//! `cloudflare_oauth_client_id`. Endpoints are the ones Cloudflare publishes at /.well-known/openid-configuration.

use crate::api::AppState;
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use rand::RngCore;
use reqwest::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const AUTH_URL: &str = "https://dash.cloudflare.com/oauth2/auth";
pub const TOKEN_URL: &str = "https://dash.cloudflare.com/oauth2/token";
/// Scope ids are the ones Cloudflare's documentation shows for Workers clients; override with
/// `VETRO_CF_OAUTH_SCOPES` if the registered client uses different names.
const DEFAULT_SCOPES: &str = "workers-platform.read workers-platform.write offline_access";
const PENDING_TTL: Duration = Duration::from_secs(10 * 60);

pub struct Pending {
    pub verifier: String,
    pub state: String,
    pub redirect: String,
    pub client_id: String,
    pub account_id: Option<String>,
    created: Instant,
}

pub struct Tokens {
    pub access: String,
    pub refresh: Option<String>,
}

fn pending_slot() -> &'static Mutex<Option<Pending>> {
    static SLOT: OnceLock<Mutex<Option<Pending>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub fn client_id(state: &AppState) -> Option<String> {
    state
        .secrets
        .get("cloudflare_oauth_client_id")
        .or_else(|| std::env::var("VETRO_CF_OAUTH_CLIENT_ID").ok())
        .or_else(|| option_env!("VETRO_CF_OAUTH_CLIENT_ID").map(str::to_string))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn scopes() -> String {
    std::env::var("VETRO_CF_OAUTH_SCOPES").unwrap_or_else(|_| DEFAULT_SCOPES.to_string())
}

fn random_url_safe(bytes: usize) -> String {
    let mut raw = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut raw);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
}

/// RFC 7636 S256 challenge.
pub fn challenge(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Remembers the attempt and returns the page the user's browser must open.
pub fn begin(client_id: &str, redirect: &str, account_id: Option<String>) -> Result<String> {
    let verifier = random_url_safe(48);
    let state = random_url_safe(16);
    let url = reqwest::Url::parse_with_params(
        AUTH_URL,
        &[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect),
            ("scope", scopes().as_str()),
            ("state", state.as_str()),
            ("code_challenge", challenge(&verifier).as_str()),
            ("code_challenge_method", "S256"),
        ],
    )?;
    *pending_slot().lock().unwrap() = Some(Pending {
        verifier,
        state,
        redirect: redirect.to_string(),
        client_id: client_id.to_string(),
        account_id,
        created: Instant::now(),
    });
    Ok(url.to_string())
}

/// The callback must carry the `state` we issued, once, within ten minutes.
pub fn take_pending(state_param: &str) -> Result<Pending> {
    let pending = pending_slot().lock().unwrap().take().ok_or_else(|| anyhow!("вход в Cloudflare не был начат"))?;
    if pending.created.elapsed() > PENDING_TTL {
        bail!("ссылка для входа устарела, начните заново");
    }
    if pending.state != state_param {
        bail!("ответ Cloudflare не совпал с запросом (state), вход отменён");
    }
    Ok(pending)
}

pub async fn exchange(http: &Client, pending: &Pending, code: &str) -> Result<Tokens> {
    let resp = http
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", pending.redirect.as_str()),
            ("client_id", pending.client_id.as_str()),
            ("code_verifier", pending.verifier.as_str()),
        ])
        .send()
        .await
        .context("Cloudflare недоступен")?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let reason = body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("отказ");
        bail!("Cloudflare не выдал токен: {reason}");
    }
    Ok(Tokens {
        access: body["access_token"].as_str().ok_or_else(|| anyhow!("в ответе Cloudflare нет access_token"))?.to_string(),
        refresh: body["refresh_token"].as_str().map(str::to_string),
    })
}

/// The first account the signed-in user can see; most people have exactly one.
pub async fn discover_account(http: &Client, access: &str) -> Result<String> {
    let resp = http
        .get("https://api.cloudflare.com/client/v4/accounts?per_page=5")
        .bearer_auth(access)
        .send()
        .await
        .context("Cloudflare недоступен")?;
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    body["result"][0]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| anyhow!("не удалось определить аккаунт Cloudflare, введите Account ID вручную"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s256_challenge_matches_rfc7636_example() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn authorization_url_carries_pkce_and_state_is_single_use() {
        let url = begin("client-123", "http://127.0.0.1:11435/api/v1/cloudflare/oauth/callback", None).unwrap();
        assert!(url.starts_with(AUTH_URL));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("client_id=client-123"));
        let state = url.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
        assert!(take_pending("wrong").is_err(), "a mismatched state must be refused");
        // The failed attempt consumed the pending login: a replay of the right state finds nothing.
        assert!(take_pending(&state).is_err());
        let url = begin("client-123", "http://127.0.0.1:11435/cb", Some("abc".into())).unwrap();
        let state = url.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
        let ok = take_pending(&state).unwrap();
        assert_eq!(ok.account_id.as_deref(), Some("abc"));
        assert!(take_pending(&state).is_err());
    }
}
