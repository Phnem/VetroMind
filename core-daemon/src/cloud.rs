//! Cloud GPU control plane. Only a recent, single-use quote can open a paid lease.
use crate::{api::AppState, db::CloudSessionRecord as Session, hf::fetch_model_detail};
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::sync::Mutex;
use uuid::Uuid;

pub mod colab;
pub mod metrics;
mod runpod;
pub mod tpu;
const COLAB: &str = colab::COLAB;
const TPU: &str = "tpu";
const RP: &str = "runpod";
const VAST: &str = "vast_ai";
const IMAGE: &str = "ghcr.io/ggml-org/llama.cpp@sha256:040755cace726545e748fdab1cf704c3d041921fe27c6dd15b9e6f673c2690ff";
const API: &str = "https://console.vast.ai/api/v0";
const MIN: i64 = 60_000;
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn label(id: &str) -> String {
    format!("vetro-{id}")
}
fn model(s: &Session) -> String {
    format!(
        "{}:{}",
        match s.provider.as_str() {
            RP => RP,
            TPU => TPU,
            COLAB => COLAB,
            _ => "vast",
        },
        s.id
    )
}
pub fn cloud_model(id: &str) -> bool {
    id.starts_with("vast:")
        || id.starts_with("runpod:")
        || id.starts_with("tpu:")
        || id.starts_with("colab:")
}
fn default_provider() -> String {
    VAST.into()
}

#[derive(Deserialize)]
pub struct Search {
    #[serde(default = "default_provider")]
    provider: String,
    repo: String,
    filename: String,
    limit_minutes: u32,
}
#[derive(Deserialize)]
pub struct Confirm {
    quote_id: String,
    confirmed_by_user: bool,
}
#[derive(Deserialize)]
pub struct Extension {
    confirmed_by_user: bool,
    current_expiry: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Offer {
    id: u64,
    gpu_name: String,
    gpu_ram: f64,
    num_gpus: u32,
    dph_total: f64,
    inet_down_cost: f64,
    inet_up_cost: f64,
    #[serde(default)]
    dlperf: f64,
    #[serde(default)]
    reliability: f64,
    duration: f64,
}

fn compatible(raw: &Value, vram: u64, minutes: u32) -> Result<Vec<Offer>> {
    let mut offers: Vec<Offer> = raw["offers"]
        .as_array()
        .context("Некорректный ответ Vast.ai")?
        .iter()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .filter(|o: &Offer| {
            o.id > 0
                && o.num_gpus == 1
                && o.gpu_ram >= vram as f64
                && o.dph_total > 0.
                && o.inet_down_cost >= 0.
                && o.inet_up_cost >= 0.
                && o.duration >= f64::from(minutes * 60)
        })
        .collect();
    offers.sort_by_key(|o| o.id);
    offers.dedup_by_key(|o| o.id);
    ensure!(
        !offers.is_empty(),
        "Сейчас нет подходящих предложений Vast.ai"
    );
    Ok(offers)
}

#[derive(Clone)]
struct Quote {
    provider: String,
    offer: Offer,
    expires: i64,
    minutes: u32,
    vram: u64,
    disk: u64,
    bytes: u64,
    file: String,
    url: String,
    sha: String,
}

struct Worker {
    bench: String,
    disk_hour: f64,
    initial_download: f64,
    cert: reqwest::Certificate,
    token: String,
    endpoint: Option<(Client, String)>,
}

impl Worker {
    fn prepare(q: &Quote, session: &Session) -> Result<(Self, Value)> {
        let token = hex::encode(rand::random::<[u8; 32]>());
        let identity = rcgen::generate_simple_self_signed(vec!["vetro.internal".into()])?;
        let cert = reqwest::Certificate::from_der(identity.cert.der())?;
        let pem = STANDARD.encode(identity.cert.pem() + &identity.key_pair.serialize_pem());
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(include_bytes!("cloud/worker.py"))?;
        let script = STANDARD.encode(gz.finish()?);
        let onstart = format!("nohup python3 -c 'import base64,gzip;exec(gzip.decompress(base64.b64decode(\"{script}\")))' >/tmp/vetro-worker.log 2>&1 &");
        ensure!(onstart.len() <= 4048, "Превышен размер загрузчика");
        let env = format!("-p 8443:8443 -e VETRO_TOKEN={token} -e VETRO_PEM={pem} -e VETRO_URL={} -e VETRO_SHA={} -e VETRO_END={}", q.url,q.sha,session.expires_at_ms/1000);
        let payload = if session.provider == RP {
            runpod::payload(q, session, &script, &pem, &token)
        } else {
            json!({"image":IMAGE,"label":label(&session.id),"disk":q.disk,"runtype":"ssh_direct",
            "env":env,"onstart":onstart,"cancel_unavail":true,"client_id":"me"})
        };
        Ok((
            Self {
                disk_hour: metrics::disk_rate(&q.provider, q.disk),
                initial_download: q.bytes as f64 / 1e9 * q.offer.inet_down_cost,
                bench: metrics::key(&q.provider, &q.offer.gpu_name, &q.sha),
                cert,
                token,
                endpoint: None,
            },
            payload,
        ))
    }

    async fn ready(&mut self, instance: &Value, rp: bool) -> Result<bool> {
        let Some(addr) = (if rp {
            runpod::address(instance)
        } else {
            address(instance)
        }) else {
            return Ok(false);
        };
        self.connect(addr).await
    }

    async fn connect(&mut self, addr: SocketAddr) -> Result<bool> {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", self.token))?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
        let client = Client::builder()
            .tls_built_in_root_certs(false)
            .add_root_certificate(self.cert.clone())
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .default_headers(headers)
            .resolve("vetro.internal", addr)
            .connect_timeout(Duration::from_secs(4))
            .build()?;
        let url = format!("https://vetro.internal:{}", addr.port());
        if client
            .post(format!("{url}/ready"))
            .timeout(Duration::from_secs(5))
            .send()
            .await
            .is_ok_and(|r| r.status() == StatusCode::OK)
        {
            self.endpoint = Some((client, url));
            return Ok(true);
        }
        Ok(false)
    }
}

fn address(instance: &Value) -> Option<SocketAddr> {
    public_address(
        &instance["public_ipaddr"],
        &instance["ports"]["8443/tcp"][0]["HostPort"],
    )
}
fn public_address(ip: &Value, p: &Value) -> Option<SocketAddr> {
    let ip: Ipv4Addr = ip.as_str()?.parse().ok()?;
    if ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
    {
        return None;
    }

    let port = p
        .as_str()
        .and_then(|v| v.parse::<u16>().ok())
        .or_else(|| u16::try_from(p.as_u64()?).ok())?;
    (port > 0).then(|| SocketAddr::new(ip.into(), port))
}

struct Provider {
    http: Client,
    base: String,
}

impl Provider {
    async fn call(
        &self,
        key: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        let mut req = self
            .http
            .request(method, format!("{}/{path}/", self.base))
            .bearer_auth(key)
            .timeout(Duration::from_secs(14));
        if let Some(data) = body {
            req = req.json(&data);
        }
        let response = req
            .send()
            .await
            .map_err(|_| anyhow!("Vast.ai не отвечает. Проверьте подключение."))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND && path.starts_with("instances/") {
            return Ok(Value::Null);
        }
        if status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT {
            return Err(Rejected("Vast.ai", status.as_u16()).into());
        }
        ensure!(
            status.is_success(),
            "Vast.ai вернул HTTP {}. Проверьте ключ, баланс и доступность предложения.",
            status.as_u16()
        );
        let result: Value = response
            .json()
            .await
            .context("Vast.ai вернул неожиданный ответ")?;
        ensure!(result["success"] != false, "Vast.ai отклонил запрос");
        Ok(result)
    }

    async fn offers(
        &self,
        key: &str,
        vram: u64,
        minutes: u32,
        disk: u64,
        id: Option<u64>,
    ) -> Result<Vec<Offer>> {
        let mut query = json!({"type":"on-demand","verified":{"eq":true},"rentable":{"eq":true},"rented":{"eq":false},
            "num_gpus":{"eq":1},"gpu_ram":{"gte":vram},"duration":{"gte":minutes*60},"disk_space":{"gte":disk},
            "cuda_max_good":{"gte":12.8},"direct_port_count":{"gte":2},"reliability":{"gte":0.95},
            "allocated_storage":disk,"order":[["dph_total","asc"]],"limit":80});
        if let Some(id) = id {
            query["id"] = json!({"eq":id});
        }
        let data = self.call(key, Method::POST, "bundles", Some(query)).await?;
        compatible(&data, vram, minutes)
    }

    async fn balance(&self, key: &str) -> Option<f64> {
        let data = tokio::time::timeout(
            Duration::from_secs(5),
            self.call(key, Method::GET, "users/current", None),
        )
        .await
        .ok()?
        .ok()?;
        data["balance"].as_f64()
    }

    async fn inspect(&self, key: &str, id: u64, session: &str) -> Result<Option<Value>> {
        let body = self
            .call(key, Method::GET, &format!("instances/{id}"), None)
            .await?;
        // A single missing detail response can also mean delayed propagation.
        let instance = if body.is_null() || body.get("instances") == Some(&Value::Null) {
            let list = self.call(key, Method::GET, "instances", None).await?;
            let all = list["instances"]
                .as_array()
                .context("Нет списка инстансов")?;
            let Some(entry) = all
                .iter()
                .find(|v| v["id"] == id || v["label"] == label(session))
            else {
                return Ok(None);
            };
            entry.clone()
        } else {
            body["instances"].clone()
        };
        ensure!(
            instance["id"] == id && instance["label"] == label(session),
            "Не удалось подтвердить принадлежность инстанса"
        );
        Ok(Some(instance))
    }

    async fn destroy(&self, key: &str, id: u64, session: &str) -> Result<bool> {
        if self.inspect(key, id, session).await?.is_none() {
            return Ok(true);
        }
        self.call(key, Method::DELETE, &format!("instances/{id}"), None)
            .await?;
        Ok(self.inspect(key, id, session).await?.is_none())
    }
}

pub struct Cloud {
    provider: Provider,
    pub colab: colab::ColabController,
    tpu_quote: Mutex<Option<tpu::Pending>>,
    tpu_base: String,
    tpu_port: u16,
    runpod: runpod::Runpod,
    pub(crate) local: bool,
    quotes: Mutex<HashMap<String, Quote>>,
    workers: Mutex<HashMap<String, Worker>>,
    pub gate: Mutex<()>,
}

fn valid_path(path: &str) -> bool {
    path.split('/').all(|p| {
        !p.is_empty()
            && !matches!(p, "." | "..")
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    })
}

fn api_key(st: &AppState, provider: &str) -> Result<String> {
    let key = match provider {
        RP => "runpod_api_key",
        VAST => "vast_api_key",
        _ => anyhow::bail!("Неизвестный провайдер"),
    };
    st.secrets
        .get(key)
        .context("Добавьте ключ выбранного провайдера в расширенных настройках")
}

fn lookup(st: &AppState, id: &str) -> Result<Session> {
    st.db
        .list_cloud_sessions()?
        .into_iter()
        .find(|s| s.id == id && matches!(s.provider.as_str(), RP | VAST | TPU | COLAB))
        .context("Сессия не найдена")
}

pub fn occupied(st: &AppState) -> Result<bool> {
    Ok(st.db.list_cloud_sessions()?.iter().any(|s| {
        matches!(s.provider.as_str(), RP | VAST | TPU | COLAB)
            && !matches!(s.status.as_str(), "terminated" | "failed" | "legacy")
    }))
}

impl Cloud {
    pub fn new(local: bool) -> Result<Self> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            runpod: runpod::Runpod {
                http: http.clone(),
                base: "https://api.runpod.io/v2".into(),
            },
            colab: colab::ColabController::new()?,
            tpu_port: 18443,
            tpu_base: "https://tpu.googleapis.com/v2".into(),
            tpu_quote: Mutex::default(),
            provider: Provider {
                http,
                base: API.into(),
            },
            local,
            quotes: Mutex::default(),
            workers: Mutex::default(),
            gate: Mutex::default(),
        })
    }

    pub async fn quotes_invalidate(&self) {
        self.quotes.lock().await.clear();
        self.tpu_quote.lock().await.take();
    }
    pub fn current_stats(&self, st: &AppState, sessions: &[Session]) -> HashMap<String, Value> {
        let mut stats = HashMap::new();
        // Polls must not wait for a TLS probe or extension to finish.
        let Ok(workers) = self.workers.try_lock() else {
            return stats;
        };
        for session in sessions
            .iter()
            .filter(|s| matches!(s.status.as_str(), "running" | "warning_3m"))
        {
            let Some(worker) = workers.get(&session.id) else {
                continue;
            };
            let Ok(speeds) = st.db.speeds(&worker.bench) else {
                continue;
            };
            let elapsed = (now() - session.started_at_ms).max(0) as f64 / 3_600_000.;
            let cost =
                worker.initial_download + (session.hourly_rate_usd + worker.disk_hour) * elapsed;
            stats.insert(
                session.id.clone(),
                json!({"samples":speeds.len(),"median_tps":metrics::median(&speeds),
                "estimated_spend_usd":cost}),
            );
        }
        stats
    }

    pub async fn search(&self, st: &AppState, q: Search) -> Result<Value> {
        ensure!(self.local, "Для аренды отключите LAN и перезапустите хост");
        let key = api_key(st, &q.provider)?;
        ensure!(
            (15..=1440).contains(&q.limit_minutes),
            "Лимит должен быть от 15 минут до 24 часов"
        );
        ensure!(
            q.repo.split('/').count() == 2
                && valid_path(&q.repo)
                && valid_path(&q.filename)
                && q.filename.to_lowercase().ends_with(".gguf")
                && !q.filename.contains("-of-")
                && !q.filename.to_lowercase().contains("mmproj"),
            "Выберите одиночный файл модели GGUF"
        );
        let hw = st.hardware.read().unwrap().clone();
        let mut settings = st.db.load_settings()?;
        settings.manual_context_length = Some(8192);
        settings.kv_cache_quant = "f16".into();
        let detail = tokio::time::timeout(
            Duration::from_secs(14),
            fetch_model_detail(&st.http, &q.repo, None, &hw, &settings),
        )
        .await?
        .context("Не удалось получить публичную карточку Hugging Face")?;
        ensure!(!detail.gated, "В облаке доступны только публичные модели");
        let file = detail
            .files
            .iter()
            .find(|f| f.filename == q.filename)
            .context("Файл не найден на Hugging Face")?;
        let sha = file
            .sha256
            .clone()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("Нет проверяемой SHA-256 модели")?;
        ensure!(
            file.size_bytes > 0 && file.size_bytes < 500_000_000_000,
            "Неизвестен размер файла"
        );
        let disk = file.size_bytes.div_ceil(1_000_000_000) + 20;
        let vram = file.advice.total_required_mb + 1024;
        let (offers, balance) = if q.provider == RP {
            tokio::join!(self.runpod.offers(&key, vram), self.runpod.balance(&key))
        } else {
            tokio::join!(
                self.provider
                    .offers(&key, vram, q.limit_minutes, disk, None),
                self.provider.balance(&key)
            )
        };
        let offers = metrics::rank(
            &st.db,
            offers?,
            &q.provider,
            &sha,
            file.size_bytes,
            disk,
            q.limit_minutes,
        )?;
        let _guard = self.gate.lock().await;
        ensure!(
            api_key(st, &q.provider)? == key,
            "Ключ изменился. Обновите список"
        );
        let mut cache = self.quotes.lock().await;
        cache.retain(|_, q| q.expires > now());
        ensure!(
            cache.len() < 120,
            "Слишком много запросов. Подождите две минуты"
        );
        let mut results = vec![];
        for e in offers {
            let quote_id = Uuid::new_v4().to_string();
            let expires = now() + 120000;
            let per_million = e.per_million(q.limit_minutes);
            let o = e.offer;
            results.push(json!({"tier":e.tier,"title":e.title,
                "quote_id":quote_id,"offer_id":(q.provider==VAST).then_some(o.id),"gpu_name":o.gpu_name,
                "vram_total_gb":(o.gpu_ram/1024.).floor() as u32,"hourly_rate_usd":o.dph_total,
                "estimated_session_usd":e.cost,"disk_gb":disk,"disk_hour_usd":e.disk_hour,
                "download_rate":o.inet_down_cost,"upload_rate":o.inet_up_cost,"dlperf":o.dlperf,"expires":expires,
                "samples":e.samples,"median_tps":e.tps,"estimated_tps_range":e.range,
                "confidence":e.confidence,"usd_per_million":per_million}));
            cache.insert(
                quote_id,
                Quote {
                    provider: q.provider.clone(),
                    offer: o,
                    expires,
                    minutes: q.limit_minutes,
                    vram,
                    disk,
                    bytes: file.size_bytes,
                    file: format!("{}/{}", q.repo, q.filename),
                    url: format!(
                        "https://huggingface.co/{}/resolve/main/{}",
                        q.repo, q.filename
                    ),
                    sha: sha.clone(),
                },
            );
        }
        Ok(
            json!({"provider":q.provider,"live_api_connected":true,"balance_usd":balance,"offers":results,"minutes":q.limit_minutes,"model":format!("{}/{}",q.repo,q.filename)}),
        )
    }

    pub async fn start(&self, st: &AppState, confirm: Confirm) -> Result<Session> {
        ensure!(
            self.local && confirm.confirmed_by_user,
            "Аренда требует подтверждения на локальном хосте"
        );
        let _guard = self.gate.lock().await;
        ensure!(!occupied(st)?, "Сначала завершите текущую аренду");
        let q = self
            .quotes
            .lock()
            .await
            .remove(&confirm.quote_id)
            .context("Предложение устарело. Обновите список")?;
        let key = api_key(st, &q.provider)?;
        ensure!(q.expires > now(), "Предложение устарело. Обновите список");
        let offers = if q.provider == RP {
            self.runpod.offers(&key, q.vram).await?
        } else {
            self.provider
                .offers(&key, q.vram, q.minutes, q.disk, Some(q.offer.id))
                .await?
        };
        ensure!(
            q.expires > now() && offers.iter().any(|o| same_price(o, &q.offer)),
            "Предложение или цена изменились. Обновите список"
        );
        let start = now();
        let mut s = Session {
            id: Uuid::new_v4().to_string(),
            provider: q.provider.clone(),
            external_instance_id: None,
            model_id: q.file.clone(),
            gpu_name: q.offer.gpu_name.clone(),
            hourly_rate_usd: q.offer.dph_total,
            time_limit_minutes: q.minutes,
            idle_timeout_minutes: 3,
            status: "unconfirmed".into(),
            endpoint_url: None,
            started_at_ms: start,
            last_activity_ms: start,
            expires_at_ms: start + i64::from(q.minutes) * MIN,
        };
        let (worker, payload) = Worker::prepare(&q, &s)?;
        // Commit the unique label before sending a non-idempotent request.
        st.db.upsert_cloud_session(&s)?;
        let result = if s.provider == RP {
            self.runpod.create(&key, &s, payload).await
        } else {
            self.provider
                .call(
                    &key,
                    Method::PUT,
                    &format!("asks/{}", q.offer.id),
                    Some(payload),
                )
                .await
                .and_then(|v| {
                    v["new_contract"]
                        .as_u64()
                        .filter(|id| *id > 0)
                        .map(|id| (id.to_string(), true))
                        .context("Нет ID заказа")
                })
        };
        let (id,terms_ok)=match result {
            Ok(reply) => reply,
            Err(e) if e.is::<Rejected>() => {
                s.status="failed".into();
                st.db.upsert_cloud_session(&s)?;
                return Err(e)
            },
            Err(_)=>anyhow::bail!("Нет подтверждения от провайдера. Проверяем наличие инстанса по метке, повторный заказ заблокирован"),
        };
        s.external_instance_id = Some(id);
        if !terms_ok {
            self.cleanup(st, &mut s).await?;
            anyhow::bail!(
                "Runpod не подтвердил цену, GPU или время остановки. Запрошено удаление Pod."
            )
        }
        s.status = "provisioning".into();
        st.db.upsert_cloud_session(&s)?;
        self.workers.lock().await.insert(s.id.clone(), worker);
        Ok(s)
    }

    pub async fn extend(&self, st: &AppState, id: &str, req: Extension) -> Result<Session> {
        ensure!(
            self.local && req.confirmed_by_user,
            "Продление требует подтверждения"
        );
        let _guard = self.gate.lock().await;
        let mut s = lookup(st, id)?;
        ensure!(
            matches!(s.status.as_str(), "running" | "warning_3m")
                && s.expires_at_ms == req.current_expiry
                && now() < s.expires_at_ms
                && s.time_limit_minutes <= 1380,
            "Сначала обновите состояние сессии"
        );
        ensure!(s.provider != TPU, "Для TPU повторите замер");
        let key = api_key(st, &s.provider)?;
        let new = s.expires_at_ms + 60 * MIN;
        if s.provider == RP {
            self.runpod.extend(&key, &s, new).await?;
        } else {
            let inst = self
                .provider
                .inspect(&key, external(&s)?, id)
                .await?
                .context("Инстанс недоступен")?;
            let remaining = inst["end_date"]
                .as_f64()
                .map(|end| end - now() as f64 / 1000.)
                .or_else(|| inst["duration"].as_f64())
                .unwrap_or_default();
            ensure!(
                inst["actual_status"] == "running"
                    && remaining >= (new - now()) as f64 / 1000.
                    && now() < s.expires_at_ms,
                "Vast.ai не подтвердил доступность на дополнительный час"
            );
        }
        let workers = self.workers.lock().await;
        let (http, endpoint) = workers
            .get(id)
            .and_then(|w| w.endpoint.as_ref())
            .context("Нет связи с агентом")?;
        let resp = http
            .post(format!("{endpoint}/extend"))
            .json(&json!({"end":new/1000}))
            .timeout(Duration::from_secs(6))
            .send()
            .await?;
        ensure!(resp.status().is_success(), "Агент не подтвердил продление");
        s.expires_at_ms = new;
        s.time_limit_minutes += 60;
        s.status = "running".into();
        st.db.upsert_cloud_session(&s)?;
        st.backends.extend_cloud(&model(&s), new).await;
        Ok(s)
    }

    async fn cleanup(&self, st: &AppState, s: &mut Session) -> Result<()> {
        if s.provider == COLAB {
            self.colab.teardown_and_verify_zero(st, s).await?;
            return Ok(());
        }
        st.backends.detach_cloud(&model(s)).await;
        self.workers.lock().await.remove(&s.id);
        if s.provider == TPU {
            // The VM belongs to the user, never send a provider delete.
            s.status = "terminated".into();
            return st.db.upsert_cloud_session(s);
        }
        if s.external_instance_id.is_none() {
            self.recover(st, s).await?;
            return Ok(());
        }
        s.status = "stopping".into();
        st.db.upsert_cloud_session(s)?;
        let key = api_key(st, &s.provider)?;
        let destroyed = if s.provider == RP {
            self.runpod.destroy(&key, s).await?
        } else {
            self.provider.destroy(&key, external(s)?, &s.id).await?
        };
        if destroyed {
            s.status = "terminated".into();
            st.db.upsert_cloud_session(s)?;
        }
        Ok(())
    }

    pub async fn stop(&self, st: &AppState, id: &str) -> Result<Session> {
        let _guard = self.gate.lock().await;
        let mut s = lookup(st, id)?;
        ensure!(active(&s), "Аренда уже завершена");
        self.cleanup(st, &mut s).await?;
        Ok(s)
    }

    async fn recover(&self, st: &AppState, s: &mut Session) -> Result<()> {
        let key = api_key(st, &s.provider)?;
        if s.provider == RP {
            if let Some(id) = self.runpod.find(&key, s).await? {
                s.external_instance_id = Some(id);
                s.status = "stopping".into();
            } else if now() - s.started_at_ms > 15 * MIN {
                s.status = "failed".into()
            }
            return st.db.upsert_cloud_session(s);
        }
        let list = self
            .provider
            .call(&key, Method::GET, "instances", None)
            .await?;
        let matches: Vec<_> = list["instances"]
            .as_array()
            .context("Нет списка инстансов")?
            .iter()
            .filter(|v| v["label"] == label(&s.id))
            .collect();
        if matches.len() == 1 {
            s.external_instance_id = Some(
                matches[0]["id"]
                    .as_u64()
                    .context("Неизвестный ID")?
                    .to_string(),
            );
            s.status = "stopping".into();
        } else if matches.is_empty() && now() - s.started_at_ms > 15 * MIN {
            s.status = "failed".into();
        }
        st.db.upsert_cloud_session(s)
    }

    async fn tick_one(&self, st: &AppState, mut s: Session) -> Result<()> {
        if s.provider == COLAB {
            return self.colab.tick_session(st, s).await;
        }
        if s.provider != TPU && s.status == "unconfirmed" {
            return self.recover(st, &mut s).await;
        }
        let name = model(&s);
        if s.status == "stopping"
            || now() >= s.expires_at_ms
            || (s.provider != TPU && !self.workers.lock().await.contains_key(&s.id))
            || (s.provider == TPU && !matches!(s.status.as_str(), "running" | "warning_3m"))
        {
            return self.cleanup(st, &mut s).await;
        }
        if s.status == "provisioning" {
            if now() - s.started_at_ms >= 15 * MIN {
                return self.cleanup(st, &mut s).await;
            }
            let key = api_key(st, &s.provider)?;
            let inst = if s.provider == RP {
                match self.runpod.provision(&key, &s).await {
                    Ok(Some(pod)) => pod,
                    Ok(None) => return Ok(()),
                    Err(e) => {
                        self.cleanup(st, &mut s).await?;
                        return Err(e);
                    }
                }
            } else {
                let Some(inst) = self.provider.inspect(&key, external(&s)?, &s.id).await? else {
                    if now() - s.started_at_ms > MIN {
                        self.cleanup(st, &mut s).await?;
                    }
                    return Ok(());
                };
                match inst["actual_status"].as_str() {
                    Some("exited" | "offline" | "unknown" | "error" | "stopped") => {
                        return self.cleanup(st, &mut s).await
                    }
                    Some("running") => {}
                    _ => return Ok(()),
                }
                inst
            };
            let mut workers = self.workers.lock().await;
            let worker = workers.get_mut(&s.id).context("Сессия недоступна")?;
            if !worker.ready(&inst, s.provider == RP).await? {
                return Ok(());
            }
            let (client, url) = worker.endpoint.clone().unwrap();
            s.status = "running".into();
            s.last_activity_ms = now();
            st.db.upsert_cloud_session(&s)?;
            st.backends.attach_cloud(name, &s, client, url).await;
            return Ok(());
        }
        let Some(info) = st.backends.get_running(&name).await else {
            return self.cleanup(st, &mut s).await;
        };
        let busy = st.backends.scheduler.busy(&name);
        let last = if busy { now() } else { info.last_used_ms };
        if !busy && now() - last >= 3 * MIN {
            return self.cleanup(st, &mut s).await;
        }
        let status = if s.expires_at_ms - now() <= 3 * MIN {
            "warning_3m"
        } else {
            "running"
        };
        if s.status != status || s.last_activity_ms != last {
            s.last_activity_ms = last;
            s.status = status.into();
            st.db.upsert_cloud_session(&s)?;
        }
        Ok(())
    }

    pub async fn tick(&self, st: &AppState, shutdown: bool) -> Result<()> {
        let _guard = self.gate.lock().await;
        for mut s in st.db.list_cloud_sessions()?.into_iter().filter(active) {
            if shutdown {
                self.cleanup(st, &mut s).await?;
            } else {
                self.tick_one(st, s).await?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0} отклонил запрос (HTTP {1}). Проверьте ключ, баланс и доступность предложения.")]
struct Rejected(&'static str, u16);

fn external(s: &Session) -> Result<u64> {
    Ok(s.external_instance_id
        .as_deref()
        .context("Не известен ID")?
        .parse()?)
}

fn same_price(a: &Offer, b: &Offer) -> bool {
    a.id == b.id
        && a.gpu_name == b.gpu_name
        && a.gpu_ram == b.gpu_ram
        && a.dph_total == b.dph_total
        && a.inet_down_cost == b.inet_down_cost
        && a.inet_up_cost == b.inet_up_cost
}

fn active(s: &Session) -> bool {
    matches!(s.provider.as_str(), RP | VAST | TPU | COLAB)
        && !matches!(s.status.as_str(), "terminated" | "failed" | "legacy")
}

#[derive(Serialize)]
pub struct Alert {
    pub session_id: String,
    pub minutes_remaining: i64,
    pub warning_3m_active: bool,
    pub idle_shutdown_in_seconds: i64,
}

pub fn alerts(sessions: &[Session]) -> Vec<Alert> {
    let t = now();
    sessions
        .iter()
        .filter(|s| active(s))
        .map(|s| {
            let left = (s.expires_at_ms - t).max(0);
            Alert {
                session_id: s.id.clone(),
                minutes_remaining: (left + MIN - 1) / MIN,
                warning_3m_active: left <= 3 * MIN
                    && matches!(s.status.as_str(), "running" | "warning_3m" | "provisioning"),
                idle_shutdown_in_seconds: ((s.last_activity_ms + 3 * MIN - t) / 1000).clamp(0, 180),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
