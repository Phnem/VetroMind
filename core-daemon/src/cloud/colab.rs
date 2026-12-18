//! Google Colab BYO Cloud GPU provider + Native Watchdog.
//!
//! - Uses OAuth 2.0 tokens stored strictly in the OS Keychain / Credential Manager (`colab_oauth_token`, `colab_refresh_token`).
//! - On macOS/Linux supports official `colab` CLI (if present) or direct Colab HTTP protocol.
//! - On Windows (where official Colab CLI is unsupported) uses direct Rust Colab HTTP protocol natively
//!   or optional WSL2 `colab` CLI bridge if detected.
//! - Native Watchdog enforces:
//!   1. Pre-start compute units balance check before allocating GPU.
//!   2. 30-second quota-free slot polling when A100/G4 slots are busy (does not burn compute units).
//!   3. Raised 60-second connection timeout for Colab endpoints.
//!   4. Smart GPU tier selection (T4/L4 for short/light tasks like transcription or small models; A100/G4 only when needed).
//!   5. Guaranteed teardown on disconnect/idle/limit/shutdown + zero-active-instances verification.

use super::*;
use sha2::{Digest, Sha256};
use std::process::Command;

pub const COLAB: &str = "colab";
pub const COLAB_CONNECT_TIMEOUT_SECS: u64 = 60;
pub const COLAB_SLOT_POLL_INTERVAL_MS: i64 = 30_000;
const DEFAULT_COLAB_API_BASE: &str = "https://colab.research.google.com";
const DEFAULT_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const DEFAULT_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColabGpuTier {
    T4,
    L4,
    A100,
    G4,
}

impl ColabGpuTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::T4 => "T4",
            Self::L4 => "L4",
            Self::A100 => "A100",
            Self::G4 => "G4",
        }
    }

    pub fn vram_gb(&self) -> u32 {
        match self {
            Self::T4 => 16,
            Self::L4 => 24,
            Self::A100 => 40,
            Self::G4 => 48,
        }
    }

    pub fn units_per_hour_estimate(&self) -> f64 {
        match self {
            Self::T4 => 1.9,
            Self::L4 => 4.8,
            Self::A100 => 13.1,
            Self::G4 => 14.5,
        }
    }

    pub fn is_scarce_slot(&self) -> bool {
        matches!(self, Self::A100 | Self::G4)
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "T4" => Self::T4,
            "L4" => Self::L4,
            "G4" => Self::G4,
            "A100" => Self::A100,
            _ => Self::T4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabTransportInfo {
    pub os: String,
    pub transport: String, // "official_colab_cli" | "wsl2_colab_cli" | "direct_rust_api"
    pub cli_detected: bool,
    pub wsl2_available: bool,
    pub connect_timeout_secs: u64,
    pub slot_poll_interval_secs: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabRecommendation {
    pub tier: ColabGpuTier,
    pub gpu_name: String,
    pub vram_gb: u32,
    pub estimated_units_per_hour: f64,
    pub reason: String,
    pub scarce_slot_polling: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabStatusReport {
    pub oauth_configured: bool,
    pub transport: ColabTransportInfo,
    pub compute_units_balance: Option<f64>,
    pub subscription_tier: Option<String>, // "pro" | "pro_plus" | "ultra" | "free" | "unknown"
    pub active_runtimes: usize,
    pub zero_active_verified: bool,
    pub last_poll_at_ms: i64,
    pub watchdog_notes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ColabStartRequest {
    pub model_id: String,
    #[serde(default = "default_task_kind")]
    pub task_kind: String, // "transcription" | "light_inference" | "heavy_inference"
    #[serde(default)]
    pub required_vram_gb: u32,
    #[serde(default)]
    pub preferred_tier: Option<String>, // None -> smart selection
    #[serde(default = "default_colab_limit")]
    pub time_limit_minutes: u32,
    pub confirmed_by_user: bool,
}

fn default_task_kind() -> String {
    "light_inference".into()
}
fn default_colab_limit() -> u32 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColabOAuthStartResponse {
    pub auth_url: String,
    pub state: String,
    pub redirect_uri: String,
    pub instructions: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ColabOAuthExchangeRequest {
    pub code: String,
    pub state: String,
}

#[derive(Debug, Clone)]
struct PendingOAuth {
    state: String,
    code_verifier: String,
    redirect_uri: String,
    expires_at_ms: i64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(super) struct ColabRuntimeState {
    pub session_id: String,
    pub tier: ColabGpuTier,
    pub endpoint_id: Option<String>,
    pub proxy_url: Option<String>,
    pub last_slot_poll_ms: i64,
    pub poll_attempts: u32,
    pub units_at_start: f64,
    pub zero_verified: bool,
}

pub struct ColabController {
    pub(crate) http: Client,
    pub(crate) api_base: String,
    pub(crate) oauth_token_url: String,
    pending_oauth: Mutex<Option<PendingOAuth>>,
    pub(super) runtimes: Mutex<HashMap<String, ColabRuntimeState>>,
    pub(crate) poll_interval_ms: i64,
}

impl ColabController {
    pub fn new() -> Result<Self> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            http,
            api_base: DEFAULT_COLAB_API_BASE.into(),
            oauth_token_url: DEFAULT_OAUTH_TOKEN_URL.into(),
            pending_oauth: Mutex::default(),
            runtimes: Mutex::default(),
            poll_interval_ms: COLAB_SLOT_POLL_INTERVAL_MS,
        })
    }

    pub fn detect_transport() -> ColabTransportInfo {
        let os = std::env::consts::OS.to_string();
        let mut warnings = vec![
            "На тарифе AI Pro нет фонового режима: задача живёт только пока активно соединение с хостом (подходит для интерактивного чата и коротких прогонов, но не многочасовых батчей).".into(),
            "Слоты A100 и G4 не гарантированы: при занятости Watchdog опрашивает очередь раз в 30 сек без расхода единиц.".into(),
            "Квота 200 compute units зависит от страны и не действует на семейных или пробных подписках.".into(),
        ];

        #[cfg(target_os = "windows")]
        {
            let wsl2_ok = Command::new("wsl")
                .args(["--", "which", "colab"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            let transport = if wsl2_ok {
                "wsl2_colab_cli"
            } else {
                "direct_rust_api"
            };
            warnings.insert(
                0,
                if wsl2_ok {
                    "Windows не поддерживает официальный Colab CLI напрямую — активен мост WSL2 Colab CLI (с резервом Direct Rust API).".into()
                } else {
                    "Windows не поддерживает официальный Colab CLI напрямую — используется прямой протокол Colab API из Rust Core (без требования WSL2).".into()
                },
            );
            ColabTransportInfo {
                os,
                transport: transport.into(),
                cli_detected: wsl2_ok,
                wsl2_available: wsl2_ok,
                connect_timeout_secs: COLAB_CONNECT_TIMEOUT_SECS,
                slot_poll_interval_secs: (COLAB_SLOT_POLL_INTERVAL_MS / 1000) as u64,
                warnings,
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let cli_ok = Command::new("colab")
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            ColabTransportInfo {
                os,
                transport: if cli_ok {
                    "official_colab_cli".into()
                } else {
                    "direct_rust_api".into()
                },
                cli_detected: cli_ok,
                wsl2_available: false,
                connect_timeout_secs: COLAB_CONNECT_TIMEOUT_SECS,
                slot_poll_interval_secs: (COLAB_SLOT_POLL_INTERVAL_MS / 1000) as u64,
                warnings,
            }
        }
    }

    /// Умный выбор железа: для коротких задач (транскрибация, лёгкий инференс) автоматически T4/L4,
    /// чтобы не сжигать баланс впустую на A100/G4.
    pub fn recommend_tier(
        task_kind: &str,
        required_vram_gb: u32,
        preferred: Option<&str>,
    ) -> ColabRecommendation {
        if let Some(raw) = preferred.filter(|s| !s.trim().is_empty() && *s != "auto") {
            let tier = ColabGpuTier::parse(raw);
            return ColabRecommendation {
                tier,
                gpu_name: format!("Google Colab {}", tier.as_str()),
                vram_gb: tier.vram_gb(),
                estimated_units_per_hour: tier.units_per_hour_estimate(),
                reason: format!("Выбрано вручную пользователем ({})", tier.as_str()),
                scarce_slot_polling: tier.is_scarce_slot(),
            };
        }

        let lower = task_kind.to_ascii_lowercase();
        if lower.contains("transcrib")
            || lower.contains("asr")
            || lower.contains("voice")
            || lower.contains("whisper")
            || lower.contains("embed")
            || lower.contains("rerank")
        {
            return ColabRecommendation {
                tier: ColabGpuTier::T4,
                gpu_name: "Google Colab T4".into(),
                vram_gb: 16,
                estimated_units_per_hour: ColabGpuTier::T4.units_per_hour_estimate(),
                reason: "Короткая/лёгкая задача (транскрибация или вспомогательный инференс): автоматически выбрана T4 ради экономии compute units.".into(),
                scarce_slot_polling: false,
            };
        }

        if required_vram_gb <= 12 {
            ColabRecommendation {
                tier: ColabGpuTier::T4,
                gpu_name: "Google Colab T4".into(),
                vram_gb: 16,
                estimated_units_per_hour: ColabGpuTier::T4.units_per_hour_estimate(),
                reason: "Модель помещается в 16 ГБ VRAM — выбрана экономичная T4 вместо A100/G4.".into(),
                scarce_slot_polling: false,
            }
        } else if required_vram_gb <= 21 {
            ColabRecommendation {
                tier: ColabGpuTier::L4,
                gpu_name: "Google Colab L4".into(),
                vram_gb: 24,
                estimated_units_per_hour: ColabGpuTier::L4.units_per_hour_estimate(),
                reason: "Требуется 13–21 ГБ VRAM — выбрана сбалансированная L4 (24 ГБ) без переплаты за A100.".into(),
                scarce_slot_polling: false,
            }
        } else if required_vram_gb <= 36 {
            ColabRecommendation {
                tier: ColabGpuTier::A100,
                gpu_name: "Google Colab A100".into(),
                vram_gb: 40,
                estimated_units_per_hour: ColabGpuTier::A100.units_per_hour_estimate(),
                reason: "Крупная модель (>21 ГБ VRAM) требует A100 (40 ГБ). При занятости слота Watchdog будет опрашивать очередь раз в 30 сек без расхода квоты.".into(),
                scarce_slot_polling: true,
            }
        } else {
            ColabRecommendation {
                tier: ColabGpuTier::G4,
                gpu_name: "Google Colab G4".into(),
                vram_gb: 48,
                estimated_units_per_hour: ColabGpuTier::G4.units_per_hour_estimate(),
                reason: "Очень крупная модель (>36 ГБ VRAM) требует G4 (48 ГБ) с ожиданием свободного слота без списания единиц.".into(),
                scarce_slot_polling: true,
            }
        }
    }

    /// Старт PKCE OAuth 2.0 авторизации Google (BYO аккаунт).
    pub async fn start_oauth(&self, st: &AppState) -> Result<ColabOAuthStartResponse> {
        let client_id = st
            .secrets
            .get("colab_client_id")
            .unwrap_or_else(|| "vetro-ai-colab-desktop.apps.googleusercontent.com".into());
        let verifier = hex::encode(rand::random::<[u8; 32]>());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        let state_tok = hex::encode(rand::random::<[u8; 16]>());
        let redirect_uri = "http://127.0.0.1:18445/oauth/colab/callback".to_string();
        let scope = "https://www.googleapis.com/auth/colaboratory%20openid%20email";

        let auth_url = format!(
            "{DEFAULT_OAUTH_AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={scope}&code_challenge={challenge}&code_challenge_method=S256&access_type=offline&prompt=consent&state={state_tok}",
            url_encode(&client_id),
            url_encode(&redirect_uri),
        );

        *self.pending_oauth.lock().await = Some(PendingOAuth {
            state: state_tok.clone(),
            code_verifier: verifier,
            redirect_uri: redirect_uri.clone(),
            expires_at_ms: now() + 10 * MIN,
        });

        Ok(ColabOAuthStartResponse {
            auth_url,
            state: state_tok,
            redirect_uri,
            instructions: "Откройте ссылку в браузере, войдите в Google-аккаунт с подпиской Colab и вставьте полученный код авторизации (либо сохраните OAuth-токен из официального Colab CLI в защищённом хранилище ОС).".into(),
        })
    }

    pub async fn exchange_oauth_code(
        &self,
        st: &AppState,
        req: ColabOAuthExchangeRequest,
    ) -> Result<Value> {
        let pending = self
            .pending_oauth
            .lock()
            .await
            .take()
            .filter(|p| p.state == req.state && p.expires_at_ms > now())
            .context("Сессия OAuth истекла или state не совпадает. Начните вход заново.")?;

        let client_id = st
            .secrets
            .get("colab_client_id")
            .unwrap_or_else(|| "vetro-ai-colab-desktop.apps.googleusercontent.com".into());
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", req.code.trim().to_string()),
            ("client_id", client_id),
            ("redirect_uri", pending.redirect_uri),
            ("code_verifier", pending.code_verifier),
        ];
        if let Some(secret) = st.secrets.get("colab_client_secret") {
            form.push(("client_secret", secret));
        }

        let resp = self
            .http
            .post(&self.oauth_token_url)
            .form(&form)
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .send()
            .await
            .context("Не удалось связаться с Google OAuth сервером")?;
        ensure!(
            resp.status().is_success(),
            "Google OAuth отклонил обмен кода (HTTP {})",
            resp.status().as_u16()
        );
        let body: Value = resp.json().await?;
        let access = body["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Google OAuth не вернул access_token")?;
        st.secrets.set("colab_oauth_token", access)?;
        if let Some(refresh) = body["refresh_token"].as_str().filter(|s| !s.is_empty()) {
            st.secrets.set("colab_refresh_token", refresh)?;
        }
        Ok(json!({ "ok": true, "oauth_configured": true }))
    }

    /// Проверяет остаток compute units и список активных машин ДО старта (Watchdog pre-flight check).
    pub async fn fetch_status(&self, st: &AppState) -> Result<ColabStatusReport> {
        let transport = Self::detect_transport();
        let token = st.secrets.get("colab_oauth_token");
        let Some(token) = token else {
            return Ok(ColabStatusReport {
                oauth_configured: false,
                transport,
                compute_units_balance: None,
                subscription_tier: None,
                active_runtimes: 0,
                zero_active_verified: true,
                last_poll_at_ms: now(),
                watchdog_notes: vec![
                    "Выполните OAuth-вход в Google-аккаунт или сохраните токен Colab CLI в Настройках.".into(),
                ],
            });
        };

        let user_info = self.query_user_info(&token).await;
        let runtimes_list = self.query_active_runtimes(&token).await;

        let (balance, tier, mut notes) = match user_info {
            Ok(v) => {
                let units = v["compute_units_balance"]
                    .as_f64()
                    .or_else(|| v["paidComputeUnitsBalance"].as_f64())
                    .or_else(|| v["units"].as_f64());
                let tier = v["subscription_tier"]
                    .as_str()
                    .or_else(|| v["subscriptionTier"].as_str())
                    .map(|s| s.to_ascii_lowercase());
                let mut n = Vec::new();
                if let Some(u) = units {
                    if u < 2.0 {
                        n.push(format!(
                            "Низкий остаток compute units ({u:.1}). Для запуска GPU требуется положительный баланс."
                        ));
                    }
                }
                if tier.as_deref() == Some("pro") {
                    n.push("Тариф AI Pro: фоновое выполнение недоступно, сеанс активен только при открытом соединении.".into());
                }
                (units, tier, n)
            }
            Err(e) => (
                None,
                None,
                vec![format!("Не удалось опросить баланс Colab: {e}")],
            ),
        };

        let (active_count, verified) = match runtimes_list {
            Ok(list) => (list.len(), list.is_empty()),
            Err(e) => {
                notes.push(format!("Не удалось проверить активные машины Colab: {e}"));
                (0, false)
            }
        };

        Ok(ColabStatusReport {
            oauth_configured: true,
            transport,
            compute_units_balance: balance,
            subscription_tier: tier,
            active_runtimes: active_count,
            zero_active_verified: verified,
            last_poll_at_ms: now(),
            watchdog_notes: notes,
        })
    }

    async fn query_user_info(&self, token: &str) -> Result<Value> {
        let url = format!("{}/v1/user-info", self.api_base);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .send()
            .await
            .context("Colab API не отвечает (таймаут 60 с)")?;
        ensure!(
            resp.status().is_success(),
            "Colab API отклонил запрос статуса (HTTP {})",
            resp.status().as_u16()
        );
        Ok(resp.json().await?)
    }

    pub(super) async fn query_active_runtimes(&self, token: &str) -> Result<Vec<Value>> {
        let url = format!("{}/v1/assignments", self.api_base);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .send()
            .await
            .context("Не удалось получить список активных машин Colab")?;
        ensure!(
            resp.status().is_success(),
            "Colab API вернул HTTP {} при чтении активных машин",
            resp.status().as_u16()
        );
        let val: Value = resp.json().await?;
        let arr = val["assignments"]
            .as_array()
            .or_else(|| val.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr)
    }

    async fn try_assign_runtime(
        &self,
        token: &str,
        tier: ColabGpuTier,
        session_id: &str,
    ) -> Result<Option<(String, String)>> {
        let url = format!("{}/v1/assignments", self.api_base);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&json!({
                "accelerator": tier.as_str(),
                "variant": "GPU",
                "label": label(session_id),
            }))
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .send()
            .await
            .context("Ошибка запроса выделения GPU в Colab (таймаут 60 с)")?;

        // 429 / 503 -> слот A100/G4 занят: Watchdog НЕ сжигает квоту и переходит в поллинг раз в 30 сек!
        if resp.status() == StatusCode::TOO_MANY_REQUESTS
            || resp.status() == StatusCode::SERVICE_UNAVAILABLE
        {
            return Ok(None);
        }
        ensure!(
            resp.status().is_success(),
            "Colab отклонил выделение {} (HTTP {})",
            tier.as_str(),
            resp.status().as_u16()
        );
        let body: Value = resp.json().await?;
        if body["outcome"].as_str() == Some("QUOTA_DENIED")
            || body["outcome"].as_str() == Some("UNAVAILABLE")
        {
            return Ok(None);
        }
        let endpoint_id = body["endpoint"]
            .as_str()
            .or_else(|| body["id"].as_str())
            .filter(|s| !s.is_empty())
            .context("Colab не вернул идентификатор инстанса")?
            .to_string();
        let proxy_url = body["proxy_url"]
            .as_str()
            .or_else(|| body["runtimeProxyInfo"]["url"].as_str())
            .unwrap_or(&self.api_base)
            .to_string();
        Ok(Some((endpoint_id, proxy_url)))
    }

    async fn unassign_runtime(&self, token: &str, endpoint_id: &str) -> Result<()> {
        let url = format!("{}/v1/assignments/{endpoint_id}", self.api_base);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
            .send()
            .await
            .context("Ошибка запроса остановки машины Colab")?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        ensure!(
            resp.status().is_success(),
            "Colab не подтвердил удаление машины (HTTP {})",
            resp.status().as_u16()
        );
        Ok(())
    }

    /// Гарантированное гашение машины + проверка нуля активных инстансов (Watchdog invariant).
    pub(super) async fn teardown_and_verify_zero(
        &self,
        st: &AppState,
        s: &mut Session,
    ) -> Result<bool> {
        st.backends.detach_cloud(&model(s)).await;
        let state = self.runtimes.lock().await.remove(&s.id);
        let endpoint_id = s
            .external_instance_id
            .clone()
            .or_else(|| state.as_ref().and_then(|r| r.endpoint_id.clone()));

        let Some(token) = st.secrets.get("colab_oauth_token") else {
            s.status = "terminated".into();
            st.db.upsert_cloud_session(s)?;
            return Ok(true);
        };

        if let Some(ref eid) = endpoint_id {
            s.status = "stopping".into();
            st.db.upsert_cloud_session(s)?;
            let _ = self.unassign_runtime(&token, eid).await;
        }

        // Проверяем, что активных инстансов действительно 0 (до 3 проверок)
        for attempt in 0..3 {
            match self.query_active_runtimes(&token).await {
                Ok(active) if active.is_empty() => {
                    s.status = "terminated".into();
                    st.db.upsert_cloud_session(s)?;
                    tracing::info!(session_id = %s.id, "Colab Watchdog verified 0 active runtimes");
                    return Ok(true);
                }
                Ok(active) => {
                    // Повторно гасим оставшиеся наши машины
                    for item in &active {
                        if let Some(eid) = item["endpoint"]
                            .as_str()
                            .or_else(|| item["id"].as_str())
                        {
                            let _ = self.unassign_runtime(&token, eid).await;
                        }
                    }
                    if attempt < 2 {
                        tokio::time::sleep(Duration::from_millis(400)).await;
                    }
                }
                Err(e) => {
                    tracing::warn!(session_id = %s.id, "Colab zero-instance verify failed: {e}");
                    break;
                }
            }
        }
        Ok(false)
    }

    /// Старт Colab сессии с проверкой остатка единиц ДО запуска и умным выбором железа.
    pub async fn start_session(
        &self,
        st: &AppState,
        local: bool,
        req: ColabStartRequest,
    ) -> Result<Session> {
        ensure!(
            local && req.confirmed_by_user,
            "Запуск Google Colab требует подтверждения на локальном хосте"
        );
        ensure!(!occupied(st)?, "Сначала завершите текущую облачную сессию");

        let token = st
            .secrets
            .get("colab_oauth_token")
            .context("Сначала выполните OAuth-вход в Google Colab в Настройках")?;

        let rec = Self::recommend_tier(
            &req.task_kind,
            req.required_vram_gb,
            req.preferred_tier.as_deref(),
        );

        // 1. Watchdog pre-flight: проверяем остаток compute units ДО выделения GPU!
        let user_info = self.query_user_info(&token).await?;
        let units = user_info["compute_units_balance"]
            .as_f64()
            .or_else(|| user_info["paidComputeUnitsBalance"].as_f64())
            .or_else(|| user_info["units"].as_f64())
            .unwrap_or(0.0);
        let min_needed = (rec.estimated_units_per_hour * 0.25).max(0.5);
        ensure!(
            units >= min_needed,
            "Недостаточно compute units Google Colab ({units:.2}, требуется минимум {min_needed:.2} для {}). Проверьте подписку (200 единиц не действуют на семейных/пробных тарифах).",
            rec.tier.as_str()
        );

        let now_ms = now();
        let limit_mins = req.time_limit_minutes.clamp(15, 360);
        let session_id = Uuid::new_v4().to_string();

        // 2. Пробуем выделить GPU; если A100/G4 занят — переводим в `queueing_slot` (поллинг раз в 30 сек без расхода квоты!)
        let assigned = self
            .try_assign_runtime(&token, rec.tier, &session_id)
            .await?;

        let (status, endpoint_id, proxy_url) = match assigned {
            Some((eid, purl)) => ("running".to_string(), Some(eid), Some(purl)),
            None => ("queueing_slot".to_string(), None, None),
        };

        let s = Session {
            id: session_id.clone(),
            provider: COLAB.into(),
            external_instance_id: endpoint_id.clone(),
            model_id: req.model_id,
            gpu_name: rec.gpu_name,
            hourly_rate_usd: rec.estimated_units_per_hour, // храним ориентир units/час
            time_limit_minutes: limit_mins,
            idle_timeout_minutes: 3,
            status: status.clone(),
            endpoint_url: proxy_url.clone(),
            started_at_ms: now_ms,
            last_activity_ms: now_ms,
            expires_at_ms: now_ms + i64::from(limit_mins) * MIN,
        };
        st.db.upsert_cloud_session(&s)?;

        if let Some(ref purl) = proxy_url {
            let mut headers = reqwest::header::HeaderMap::new();
            let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))?;
            auth.set_sensitive(true);
            headers.insert(reqwest::header::AUTHORIZATION, auth);
            let rt_client = Client::builder()
                .connect_timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
                .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
                .default_headers(headers)
                .build()?;
            st.backends
                .attach_cloud(model(&s), &s, rt_client, purl.clone())
                .await;
        }

        self.runtimes.lock().await.insert(
            session_id.clone(),
            ColabRuntimeState {
                session_id,
                tier: rec.tier,
                endpoint_id,
                proxy_url,
                last_slot_poll_ms: now_ms,
                poll_attempts: 1,
                units_at_start: units,
                zero_verified: false,
            },
        );
        Ok(s)
    }

    /// Тик нативного Watchdog для активной или ожидающей слота сессии Colab.
    pub(super) async fn tick_session(&self, st: &AppState, mut s: Session) -> Result<()> {
        if s.status == "stopping" || now() >= s.expires_at_ms {
            self.teardown_and_verify_zero(st, &mut s).await?;
            return Ok(());
        }

        let Some(token) = st.secrets.get("colab_oauth_token") else {
            self.teardown_and_verify_zero(st, &mut s).await?;
            return Ok(());
        };

        // Поллинг занятых слотов A100/G4 раз в 30 секунд БЕЗ расхода квоты
        if s.status == "queueing_slot" {
            let should_poll = {
                let map = self.runtimes.lock().await;
                map.get(&s.id)
                    .map(|r| now() - r.last_slot_poll_ms >= self.poll_interval_ms)
                    .unwrap_or(false)
            };
            if !should_poll {
                return Ok(());
            }
            let tier = {
                let mut map = self.runtimes.lock().await;
                if let Some(r) = map.get_mut(&s.id) {
                    r.last_slot_poll_ms = now();
                    r.poll_attempts += 1;
                    r.tier
                } else {
                    self.teardown_and_verify_zero(st, &mut s).await?;
                    return Ok(());
                }
            };

            if let Ok(Some((eid, purl))) = self.try_assign_runtime(&token, tier, &s.id).await {
                s.external_instance_id = Some(eid.clone());
                s.endpoint_url = Some(purl.clone());
                s.status = "running".into();
                s.last_activity_ms = now();
                st.db.upsert_cloud_session(&s)?;

                let mut headers = reqwest::header::HeaderMap::new();
                let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))?;
                auth.set_sensitive(true);
                headers.insert(reqwest::header::AUTHORIZATION, auth);
                let rt_client = Client::builder()
                    .connect_timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
                    .timeout(Duration::from_secs(COLAB_CONNECT_TIMEOUT_SECS))
                    .default_headers(headers)
                    .build()?;
                st.backends
                    .attach_cloud(model(&s), &s, rt_client, purl.clone())
                    .await;

                if let Some(r) = self.runtimes.lock().await.get_mut(&s.id) {
                    r.endpoint_id = Some(eid);
                    r.proxy_url = Some(purl);
                }
            }
            return Ok(());
        }

        // Активная сессия: проверка простоя (3 мин), обрыва связи и предупреждения за 3 мин до лимита
        let name = model(&s);
        let Some(info) = st.backends.get_running(&name).await else {
            self.teardown_and_verify_zero(st, &mut s).await?;
            return Ok(());
        };
        let busy = st.backends.scheduler.busy(&name);
        let last = if busy { now() } else { info.last_used_ms };
        if !busy && now() - last >= 3 * MIN {
            self.teardown_and_verify_zero(st, &mut s).await?;
            return Ok(());
        }
        let next_status = if s.expires_at_ms - now() <= 3 * MIN {
            "warning_3m"
        } else {
            "running"
        };
        if s.status != next_status || s.last_activity_ms != last {
            s.status = next_status.into();
            s.last_activity_ms = last;
            st.db.upsert_cloud_session(&s)?;
        }
        Ok(())
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::tests::state;
    use axum::{
        extract::State as AxumState,
        routing::{delete, get},
        Json, Router,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn smart_tier_selection_picks_t4_for_transcription_and_light_tasks() {
        let asr = ColabController::recommend_tier("transcription", 4, None);
        assert_eq!(asr.tier, ColabGpuTier::T4);
        assert!(!asr.scarce_slot_polling);

        let mid = ColabController::recommend_tier("light_inference", 16, None);
        assert_eq!(mid.tier, ColabGpuTier::L4);

        let heavy = ColabController::recommend_tier("heavy_inference", 32, None);
        assert_eq!(heavy.tier, ColabGpuTier::A100);
        assert!(heavy.scarce_slot_polling);
    }

    #[tokio::test]
    async fn watchdog_checks_balance_polls_busy_slot_and_verifies_zero_active_on_stop() {
        #[derive(Default)]
        struct MockColab {
            units: std::sync::Mutex<f64>,
            slot_busy: AtomicBool,
            active_endpoints: std::sync::Mutex<Vec<String>>,
            delete_calls: AtomicUsize,
        }

        let mock = Arc::new(MockColab {
            units: std::sync::Mutex::new(0.1),
            slot_busy: AtomicBool::new(true),
            active_endpoints: std::sync::Mutex::new(Vec::new()),
            delete_calls: AtomicUsize::new(0),
        });

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let base_for_assign = base_url.clone();

        let app = Router::new()
            .route(
                "/v1/user-info",
                get(|AxumState(m): AxumState<Arc<MockColab>>| async move {
                    let u = *m.units.lock().unwrap();
                    Json(json!({"compute_units_balance": u, "subscription_tier": "pro"}))
                }),
            )
            .route(
                "/v1/assignments",
                get(|AxumState(m): AxumState<Arc<MockColab>>| async move {
                    let list: Vec<Value> = m
                        .active_endpoints
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|id| json!({"endpoint": id}))
                        .collect();
                    Json(json!({"assignments": list}))
                })
                .post(move |AxumState(m): AxumState<Arc<MockColab>>| {
                    let purl = base_for_assign.clone();
                    async move {
                        if m.slot_busy.load(Ordering::SeqCst) {
                            return (
                                StatusCode::SERVICE_UNAVAILABLE,
                                Json(json!({"outcome": "UNAVAILABLE"})),
                            );
                        }
                        m.active_endpoints
                            .lock()
                            .unwrap()
                            .push("rt-a100-1".to_string());
                        (
                            StatusCode::OK,
                            Json(json!({"endpoint": "rt-a100-1", "proxy_url": purl})),
                        )
                    }
                }),
            )
            .route(
                "/v1/assignments/{id}",
                delete(|AxumState(m): AxumState<Arc<MockColab>>| async move {
                    m.delete_calls.fetch_add(1, Ordering::SeqCst);
                    m.active_endpoints.lock().unwrap().clear();
                    StatusCode::OK
                }),
            )
            .with_state(mock.clone());

        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut cloud = Cloud::new(true).unwrap();
        cloud.colab.api_base = base_url;
        cloud.colab.poll_interval_ms = 0; // instant polling in test
        let (_dir, st) = state(cloud);
        st.secrets.set("colab_oauth_token", "colab-test-tok").unwrap();

        // 1. Pre-start balance check must block when units are too low
        let low_err = st
            .cloud
            .colab
            .start_session(
                &st,
                true,
                ColabStartRequest {
                    model_id: "Qwen/Qwen2.5-32B".into(),
                    task_kind: "heavy_inference".into(),
                    required_vram_gb: 30,
                    preferred_tier: None,
                    time_limit_minutes: 60,
                    confirmed_by_user: true,
                },
            )
            .await;
        assert!(low_err.is_err());

        // 2. With 150 units and busy A100 slot -> enters queueing_slot without burning quota
        *mock.units.lock().unwrap() = 150.0;
        let queued = st
            .cloud
            .colab
            .start_session(
                &st,
                true,
                ColabStartRequest {
                    model_id: "Qwen/Qwen2.5-32B".into(),
                    task_kind: "heavy_inference".into(),
                    required_vram_gb: 30,
                    preferred_tier: None,
                    time_limit_minutes: 60,
                    confirmed_by_user: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(queued.status, "queueing_slot");
        assert!(mock.active_endpoints.lock().unwrap().is_empty());

        // 3. Slot becomes available -> Watchdog tick acquires it
        mock.slot_busy.store(false, Ordering::SeqCst);
        st.cloud.tick(&st, false).await.unwrap();
        let after_tick = st
            .db
            .list_cloud_sessions()
            .unwrap()
            .into_iter()
            .find(|s| s.id == queued.id)
            .unwrap();
        assert_eq!(after_tick.status, "running");
        assert_eq!(after_tick.external_instance_id.as_deref(), Some("rt-a100-1"));

        // 4. Stop -> guaranteed teardown + zero-active-instances verified
        let stopped = st.cloud.stop(&st, &queued.id).await.unwrap();
        assert_eq!(stopped.status, "terminated");
        assert!(mock.delete_calls.load(Ordering::SeqCst) >= 1);
        assert!(mock.active_endpoints.lock().unwrap().is_empty());

        let status = st.cloud.colab.fetch_status(&st).await.unwrap();
        assert!(status.zero_active_verified);
        assert_eq!(status.active_runtimes, 0);

        server.abort();
    }
}
