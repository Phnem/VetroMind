//! Attach an existing, single-host Cloud TPU. No provider write permissions required.
use super::*;

#[derive(Deserialize)]
pub struct Probe {
    profile: String,
    hourly: f64,
    gpu_per_million: f64,
    confirmed_by_user: bool,
}

#[derive(Deserialize)]
struct Profile {
    project: String,
    zone: String,
    node: String,
    ip: Ipv4Addr,
    model: String,
    cert: String,
}

impl Profile {
    fn path(&self) -> Result<String> {
        for part in [&self.project, &self.zone, &self.node] {
            ensure!(
                (1..=63).contains(&part.len())
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "Проверьте проект, зону и имя TPU"
            );
        }
        ensure!(
            valid_path(&self.model)
                && self.model.len() <= 200
                && !self.model.to_ascii_lowercase().ends_with(".gguf"),
            "Для TPU нужна модель vLLM с шаблоном чата"
        );
        Ok(format!(
            "projects/{}/locations/{}/nodes/{}",
            self.project, self.zone, self.node
        ))
    }

    fn client(&self, port: u16) -> Result<Client> {
        let cert = reqwest::Certificate::from_der(&STANDARD.decode(&self.cert)?)?;
        Ok(Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .add_root_certificate(cert)
            .resolve(
                "tpu.vetro.internal",
                SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            )
            .connect_timeout(Duration::from_secs(5))
            .build()?)
    }
}

pub(super) struct Pending {
    id: String,
    expires: i64,
    client: Client,
    profile: Profile,
    hardware: String,
    hourly: f64,
}

fn hardware(node: &Value, p: &Profile) -> Result<String> {
    ensure!(
        node["state"] == "READY" && node["health"] == "HEALTHY" && node["apiVersion"] == "V2",
        "Требуется готовая исправная TPU VM API v2"
    );
    let endpoints = node["networkEndpoints"]
        .as_array()
        .context("Нет адреса TPU")?;
    ensure!(
        endpoints.len() == 1 && endpoints[0]["ipAddress"] == p.ip.to_string(),
        "Адрес профиля не совпадает с одиночной TPU VM"
    );
    let name = node["acceleratorType"]
        .as_str()
        .filter(|v| !v.is_empty())
        .context("Неизвестная конфигурация TPU")?;
    Ok(name.to_owned())
}

async fn check_model(client: &Client, url: &str, model: &str) -> Result<()> {
    let models: Value = client
        .get(format!("{url}/v1/models"))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .context("Проверьте SSH-туннель на порту 18443 и сертификат TPU")?
        .error_for_status()?
        .json()
        .await?;
    ensure!(
        models["data"].as_array().is_some_and(|items| items
            .iter()
            .any(|v| v["id"] == model && v["max_model_len"].as_u64().unwrap_or(0) >= 8192)),
        "vLLM не подтвердил модель с контекстом 8192"
    );
    Ok(())
}

async fn benchmark(client: &Client, url: &str, model: &str) -> Result<f64> {
    let mut speeds = vec![];
    // Warm up JIT separately, use varying inputs to avoid prefix caching bias.
    for i in 0..4 {
        let request = json!({"model":model,"messages":[{"role":"user","content":format!("Starting at {}, count to 200 in English words.",10+i)}],
            "temperature":0,"max_tokens":64,"stream":false});
        let start = std::time::Instant::now();
        let out: Value = client
            .post(format!("{url}/v1/chat/completions"))
            .timeout(Duration::from_secs(75))
            .json(&request)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let seconds = start.elapsed().as_secs_f64().max(0.001);
        let tokens = out["usage"]["completion_tokens"].as_u64().unwrap_or(0);
        ensure!(
            out["model"] == model
                && (16..=64).contains(&tokens)
                && out["choices"][0]["message"]["content"]
                    .as_str()
                    .is_some_and(|v| !v.trim().is_empty()),
            "vLLM не подтвердил генерацию и число токенов"
        );
        if i > 0 {
            speeds.push(tokens as f64 / seconds);
        }
    }
    speeds.sort_by(f64::total_cmp);
    Ok(speeds[1])
}

impl Cloud {
    fn tpu_url(&self) -> String {
        format!("https://tpu.vetro.internal:{}", self.tpu_port)
    }
    async fn tpu_hardware(&self, st: &AppState, p: &Profile) -> Result<String> {
        let token = st
            .secrets
            .get("gcp_tpu_token")
            .context("Добавьте Google OAuth access token в расширенных настройках")?;
        let node: Value = self
            .provider
            .http
            .get(format!("{}/{}", self.tpu_base, p.path()?))
            .bearer_auth(token)
            .timeout(Duration::from_secs(10))
            .send()
            .await?
            .error_for_status()
            .context("Проверьте срок токена и доступ к TPU VM")?
            .json()
            .await?;
        hardware(&node, p)
    }

    /// Обнаружение готовых TPU VM (v2) в проекте и зоне Google Cloud (Этап 5).
    pub async fn list_tpu_nodes(&self, st: &AppState, project: &str, zone: &str) -> Result<Value> {
        ensure!(self.local, "Список TPU доступен только на локальном хосте");
        for part in [project, zone] {
            ensure!(
                (1..=63).contains(&part.len())
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "Проверьте проект и зону Google Cloud"
            );
        }
        let token = st
            .secrets
            .get("gcp_tpu_token")
            .context("Добавьте Google OAuth access token в расширенных настройках")?;
        let url = format!("{}/projects/{project}/locations/{zone}/nodes", self.tpu_base);
        let resp: Value = self
            .provider
            .http
            .get(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(12))
            .send()
            .await?
            .error_for_status()
            .context("Не удалось получить список TPU VM. Проверьте токен и права чтения.")?
            .json()
            .await?;
        let nodes: Vec<Value> = resp["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|n| {
                let full_name = n["name"].as_str().unwrap_or("");
                let short = full_name.rsplit('/').next().unwrap_or(full_name);
                let ip = n["networkEndpoints"][0]["ipAddress"].as_str().unwrap_or("");
                json!({
                    "node": short,
                    "accelerator_type": n["acceleratorType"].as_str().unwrap_or("unknown"),
                    "state": n["state"].as_str().unwrap_or("UNKNOWN"),
                    "health": n["health"].as_str().unwrap_or("UNKNOWN"),
                    "api_version": n["apiVersion"].as_str().unwrap_or(""),
                    "ip": ip,
                    "ready": n["state"] == "READY" && n["health"] == "HEALTHY" && n["apiVersion"] == "V2",
                })
            })
            .collect();
        Ok(json!({ "project": project, "zone": zone, "nodes": nodes }))
    }

    pub async fn probe_tpu(&self, st: &AppState, q: Probe) -> Result<Value> {
        ensure!(
            self.local && q.confirmed_by_user && !occupied(st)?,
            "Нужно подтверждение на свободном локальном хосте"
        );
        ensure!(
            (0.000001..=1e6).contains(&q.hourly) && (0.000001..=1e9).contains(&q.gpu_per_million),
            "Укажите реальные тарифы для сравнения"
        );
        ensure!(q.profile.len() <= 8192, "Слишком большой профиль TPU");
        let profile: Profile = serde_json::from_slice(
            &STANDARD
                .decode(q.profile.trim())
                .context("Вставьте код из serve_tpu.py")?,
        )
        .context("Некорректный профиль TPU")?;
        profile.path()?;
        let client = profile.client(self.tpu_port)?;
        let hw = self.tpu_hardware(st, &profile).await?;
        check_model(&client, &self.tpu_url(), &profile.model).await?;
        let speed = benchmark(&client, &self.tpu_url(), &profile.model).await?;
        self.tpu_result(profile, client, hw, speed, q.hourly, q.gpu_per_million)
            .await
    }

    async fn tpu_result(
        &self,
        profile: Profile,
        client: Client,
        hw: String,
        speed: f64,
        hourly: f64,
        gpu: f64,
    ) -> Result<Value> {
        let cost = hourly * 1e6 / (3600. * speed);
        let expires = now() + 2 * MIN;
        let id = (cost < gpu).then(|| Uuid::new_v4().to_string());
        let result = json!({"id":id,"expires":expires,"hardware":hw,"model":profile.model,"node":profile.node,
            "tps":speed,"cost":cost,"gpu":gpu,"hourly":hourly});
        *self.tpu_quote.lock().await = id.map(|id| Pending {
            id,
            expires,
            client,
            profile,
            hardware: hw,
            hourly,
        });
        Ok(result)
    }

    pub async fn connect_tpu(&self, st: &AppState, req: Confirm) -> Result<Session> {
        ensure!(
            self.local && req.confirmed_by_user,
            "Подтвердите подключение на локальном хосте"
        );
        let _guard = self.gate.lock().await;
        ensure!(!occupied(st)?, "Сначала завершите облачный сеанс");
        let q = self
            .tpu_quote
            .lock()
            .await
            .take()
            .filter(|q| q.id == req.quote_id && q.expires > now())
            .context("Повторите замер TPU")?;
        ensure!(
            self.tpu_hardware(st, &q.profile).await? == q.hardware,
            "Конфигурация TPU изменилась"
        );
        check_model(&q.client, &self.tpu_url(), &q.profile.model).await?;
        ensure!(q.expires > now(), "Срок замера истёк");
        let start = now();
        let s = Session {
            id: Uuid::new_v4().to_string(),
            provider: TPU.into(),
            external_instance_id: Some(q.profile.path()?),
            model_id: q.profile.model,
            gpu_name: q.hardware,
            hourly_rate_usd: q.hourly,
            time_limit_minutes: 60,
            idle_timeout_minutes: 3,
            status: "running".into(),
            endpoint_url: None,
            started_at_ms: start,
            last_activity_ms: start,
            expires_at_ms: start + 60 * MIN,
        };
        st.db.upsert_cloud_session(&s)?;
        st.backends
            .attach_cloud(model(&s), &s, q.client, self.tpu_url())
            .await;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::tests::state;
    use axum::{routing::get, Json, Router};
    #[tokio::test]
    async fn tpu_requires_healthy_single_host_and_strict_savings() {
        let cloud = Cloud::new(true).unwrap();
        let profile = || Profile {
            project: "test-project".into(),
            zone: "us-central1-a".into(),
            node: "test".into(),
            ip: "10.0.0.2".parse().unwrap(),
            model: "test/model".into(),
            cert: String::new(),
        };
        let mut p = profile();
        let mut node = json!({"state":"READY","health":"HEALTHY","apiVersion":"V2","acceleratorType":"v6e-1","networkEndpoints":[{"ipAddress":"10.0.0.2"}]});
        assert!(hardware(&node, &p).is_ok());
        node["state"] = "STOPPED".into();
        assert!(hardware(&node, &p).is_err());
        node["state"] = "READY".into();
        node["networkEndpoints"][0]["ipAddress"] = "10.0.0.7".into();
        assert!(hardware(&node, &p).is_err());
        p.node = "x/../../escape".into();
        assert!(p.path().is_err());
        p = profile();
        p.model = "m.GGUF".into();
        assert!(p.path().is_err());
        for (gpu, allow) in [(9., false), (10., false), (11., true)] {
            let report = cloud
                .tpu_result(profile(), Client::new(), "v6e".into(), 100., 3.6, gpu)
                .await
                .unwrap();
            assert_eq!(report["cost"], 10.);
            assert_eq!(report["id"].is_string(), allow);
        }
        assert!(cloud_model("tpu:abc"));
    }

    #[tokio::test]
    #[ignore = "Local Python TLS vLLM fixture, no Google credentials or TPU required"]
    async fn tpu_tls_probe_confirm_chat_and_detach() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let key = rcgen::generate_simple_self_signed(vec!["tpu.vetro.internal".into()]).unwrap();
        let test = r#"
import ssl,os,base64,tempfile,json,http.server
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self,*a): pass
    def output(self,v):
        assert 'Authorization' not in self.headers
        self.send_response(200)
        self.send_header('Content-Length',str(len(json.dumps(v).encode())))
        self.send_header('Content-Type','application/json')
        self.end_headers()
        self.wfile.write(json.dumps(v).encode())
    def do_GET(self):
        assert self.path=='/v1/models'
        self.output({'data':[{'id':'org/test','max_model_len':8192}]})
    def do_POST(self):
        req=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert self.path=='/v1/chat/completions'
        assert req['model']=='org/test' and 'chat_id' not in req
        self.output({'model':'org/test','usage':{'completion_tokens':32},'choices':[{'message':{'role':'assistant','content':'hello'}}]})
ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
with tempfile.TemporaryDirectory() as d:
    path=os.path.join(d,'server.pem')
    with open(path,'wb') as f: f.write(base64.b64decode(os.environ['KEY']))
    ctx.load_cert_chain(path)
server=http.server.HTTPServer(('127.0.0.1',0),Handler)
server.socket=ctx.wrap_socket(server.socket,server_side=True)
print(server.server_port,flush=True)
server.serve_forever()
"#;
        let mut child = tokio::process::Command::new("python")
            .args(["-B", "-c", test])
            .env(
                "KEY",
                STANDARD.encode(key.cert.pem() + &key.key_pair.serialize_pem()),
            )
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut cloud = Cloud::new(true).unwrap();
        cloud.tpu_port = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap()
            .parse()
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        cloud.tpu_base = format!("http://{}", listener.local_addr().unwrap());
        let server=Router::new().route("/projects/demo/locations/zone/nodes/node",get(|headers:axum::http::HeaderMap|async move {
        assert_eq!(headers["authorization"],"Bearer google-fixture");
        Json(json!({"state":"READY","apiVersion":"V2","health":"HEALTHY","acceleratorType":"v6e-1","networkEndpoints":[{"ipAddress":"10.1.2.3"}]}))
    }));
        let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
        let (_dir, st) = state(cloud);
        st.secrets.set("gcp_tpu_token", "google-fixture").unwrap();
        let profile=STANDARD.encode(json!({"project":"demo","zone":"zone","node":"node","ip":"10.1.2.3","model":"org/test","cert":STANDARD.encode(key.cert.der())}).to_string());
        let probe = || {
            serde_json::from_value(json!({"profile":profile,"hourly":1.0,"gpu_per_million":500.0,"confirmed_by_user":true})).unwrap()
        };
        let confirm = |result: &Value, yes| Confirm {
            quote_id: result["id"].as_str().unwrap().into(),
            confirmed_by_user: yes,
        };
        let report = st.cloud.probe_tpu(&st, probe()).await.unwrap();
        assert!(st
            .cloud
            .connect_tpu(&st, confirm(&report, false))
            .await
            .is_err());
        st.cloud.tpu_quote.lock().await.as_mut().unwrap().expires = now() - 1;
        assert!(st
            .cloud
            .connect_tpu(&st, confirm(&report, true))
            .await
            .is_err());
        let report = st.cloud.probe_tpu(&st, probe()).await.unwrap();
        let session = st
            .cloud
            .connect_tpu(&st, confirm(&report, true))
            .await
            .unwrap();
        st.cloud.tick(&st, false).await.unwrap();
        let id = model(&session);
        let req = serde_json::from_value(
            json!({"model":id,"messages":[{"role":"user","content":"test"}],"chat_id":"private"}),
        )
        .unwrap();
        assert_eq!(st.backends.complete_once(&id, &req).await.unwrap(), "hello");
        assert!(occupied(&st).unwrap());
        assert_eq!(
            st.cloud.stop(&st, &session.id).await.unwrap().status,
            "terminated"
        );
        assert!(!occupied(&st).unwrap());
        assert!(st.backends.get_running(&id).await.is_none());
        assert!(st
            .cloud
            .connect_tpu(&st, confirm(&report, true))
            .await
            .is_err());
        task.abort();
    }
}
