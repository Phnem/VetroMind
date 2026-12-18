//! Runpod REST v2. Only secure, single-GPU, on-demand pods without persistent mounts.
use super::*;

pub(super) struct Runpod {
    pub http: Client,
    pub base: String,
}

fn stop_at(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub(super) fn payload(q: &Quote, s: &Session, script: &str, pem: &str, token: &str) -> Value {
    json!({
        "name":label(&s.id),"image":IMAGE,"disk":q.disk,"cloud":"SECURE",
        "gpu":{"id":q.offer.gpu_name,"count":1,"minCudaVersion":"12.8"},
        "ports":["8443/tcp"],"entrypoint":["python3","-c"],
        "cmd":[format!("import base64,gzip;exec(gzip.decompress(base64.b64decode('{script}')))")],
        "env":{"VETRO_TOKEN":token,"VETRO_PEM":pem,"VETRO_URL":q.url,"VETRO_SHA":q.sha,
            "VETRO_END":(s.expires_at_ms/1000).to_string(),"VETRO_PROVIDER":"runpod"},
        "stopAt":stop_at(s.expires_at_ms),"restarts":{"policy":"NEVER","terminateOnExit":true}
    })
}

fn pod_id(v: &Value) -> Result<&str> {
    v["id"]
        .as_str()
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
        .context("Runpod не вернул корректный ID")
}

fn path(s: &Session) -> Result<String> {
    let id = json!({"id":s.external_instance_id});
    Ok(format!("pods/{}", pod_id(&id)?))
}

fn verify(v: &Value, s: &Session) -> Result<()> {
    ensure!(
        Some(pod_id(v)?) == s.external_instance_id.as_deref() && v["name"] == label(&s.id),
        "Не удалось подтвердить принадлежность Pod"
    );
    Ok(())
}

fn matches_terms(v: &Value, s: &Session, end: i64) -> bool {
    let expiry = v["stopAt"]
        .as_str()
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok());
    expiry.is_some_and(|d| d.timestamp() == end / 1000)
        && v["cost"]
            .as_f64()
            .is_some_and(|cost| cost >= 0. && cost <= s.hourly_rate_usd + 0.000001)
        && v["gpu"]["id"] == s.gpu_name
        && v["gpu"]["count"] == 1
        && v["cloud"] == "SECURE"
}

pub(super) fn address(v: &Value) -> Option<SocketAddr> {
    v["runtime"]["ports"].as_array()?.iter().find_map(|p| {
        if p["private"] != 8443 || p["type"] != "tcp" {
            return None;
        }
        super::public_address(&p["ip"], &p["public"])
    })
}

impl Runpod {
    fn req(&self, key: &str, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}/{path}", self.base))
            .bearer_auth(key)
            .timeout(Duration::from_secs(14))
    }
    async fn send(req: reqwest::RequestBuilder, allow_missing: bool) -> Result<Value> {
        let resp = req
            .send()
            .await
            .map_err(|_| anyhow!("Нет ответа от Runpod"))?;
        let status = resp.status();
        if allow_missing && status == StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        if status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT {
            return Err(Rejected("Runpod", status.as_u16()).into());
        }
        ensure!(
            status.is_success(),
            "Runpod вернул HTTP {}",
            status.as_u16()
        );
        if status == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        let data: Value = resp.json().await.context("Некорректный ответ Runpod")?;
        ensure!(data.is_object(), "Неизвестный формат ответа Runpod");
        Ok(data)
    }
    pub async fn offers(&self, key: &str, vram: u64) -> Result<Vec<Offer>> {
        let catalog = Self::send(
            self.req(key, Method::GET, "catalog/gpus").query(&[
                ("include", "AVAILABILITY"),
                ("product", "POD"),
                ("cloud", "SECURE"),
                ("count", "1"),
                ("minCudaVersion", "12.8"),
            ]),
            false,
        )
        .await?;
        let mut offers = vec![];
        for g in catalog["gpus"].as_array().context("Нет каталога Runpod")? {
            let (Some(name), Some(rate), Some(gb)) = (
                g["id"].as_str(),
                g["price"]["secure"].as_f64(),
                g["memory"].as_f64(),
            ) else {
                continue;
            };
            if g["manufacturer"] != "NVIDIA"
                || g["secure"] != true
                || !matches!(g["availability"].as_str(), Some("LOW" | "MEDIUM" | "HIGH"))
                || gb * 1024. < vram as f64
                || rate <= 0.
                || name.is_empty()
            {
                continue;
            }
            offers.push(Offer {
                id: 0,
                gpu_name: name.into(),
                gpu_ram: gb * 1024.,
                num_gpus: 1,
                dph_total: rate,
                inet_down_cost: 0.,
                inet_up_cost: 0.,
                dlperf: 0.,
                reliability: 0.,
                duration: 0.,
            });
        }
        ensure!(
            !offers.is_empty(),
            "В Runpod Secure Cloud сейчас нет доступных GPU для этой модели"
        );
        Ok(offers)
    }
    pub async fn balance(&self, key: &str) -> Option<f64> {
        let v = Self::send(
            self.req(key, Method::GET, "billing/balance")
                .timeout(Duration::from_secs(5)),
            false,
        )
        .await
        .ok()?;
        v["balanceAmount"].as_f64()
    }
    pub async fn create(&self, key: &str, s: &Session, data: Value) -> Result<(String, bool)> {
        let pod = Self::send(
            self.req(key, Method::POST, "pods")
                .header("Idempotency-Key", &s.id)
                .json(&data),
            false,
        )
        .await?;
        ensure!(pod["name"] == label(&s.id), "Runpod не подтвердил имя Pod");
        Ok((
            pod_id(&pod)?.into(),
            matches_terms(&pod, s, s.expires_at_ms),
        ))
    }
    pub async fn find(&self, key: &str, s: &Session) -> Result<Option<String>> {
        let mut cursor = None::<String>;
        for _ in 0..100 {
            let mut req = self.req(key, Method::GET, "pods");
            if let Some(c) = cursor {
                req = req.query(&[("cursor", c)])
            }
            let page = Self::send(req, false).await?;
            for pod in page["pods"].as_array().context("Нет списка Pod")? {
                if pod["name"] == label(&s.id) && pod["status"] != "TERMINATED" {
                    let id = pod_id(pod)?;
                    if s.external_instance_id
                        .as_deref()
                        .is_some_and(|expected| expected != id)
                    {
                        anyhow::bail!("Идентификатор Pod изменился")
                    }
                    return Ok(Some(id.into()));
                }
            }
            match page["pagination"]["hasNextPage"].as_bool() {
                Some(false) => return Ok(None),
                Some(true) => {
                    cursor = Some(
                        page["pagination"]["nextCursor"]
                            .as_str()
                            .context("Нет страницы Runpod")?
                            .into(),
                    )
                }
                None => anyhow::bail!("Неполный список Pod"),
            }
        }
        anyhow::bail!("Слишком много страниц Runpod")
    }
    async fn inspect(&self, key: &str, s: &Session) -> Result<Option<Value>> {
        let pod = Self::send(self.req(key, Method::GET, &path(s)?), true).await?;
        if pod.is_null() {
            ensure!(
                self.find(key, s).await?.is_none(),
                "Runpod ещё обновляет состояние Pod"
            );
            return Ok(None);
        }
        verify(&pod, s)?;
        Ok((pod["status"] != "TERMINATED").then_some(pod))
    }
    pub async fn provision(&self, key: &str, s: &Session) -> Result<Option<Value>> {
        let Some(pod) = self.inspect(key, s).await? else {
            return Ok(None);
        };
        ensure!(
            matches_terms(&pod, s, s.expires_at_ms),
            "Runpod не подтвердил параметры аренды"
        );
        match pod["status"].as_str() {
            Some("RUNNING") => Ok(Some(pod)),
            Some("STARTING" | "PROVISIONING") => Ok(None),
            _ => anyhow::bail!("Runpod изменил условия аренды или остановил Pod"),
        }
    }
    pub async fn extend(&self, key: &str, s: &Session, end: i64) -> Result<()> {
        let pod = self.inspect(key, s).await?.context("Pod недоступен")?;
        ensure!(
            pod["status"] == "RUNNING" && matches_terms(&pod, s, s.expires_at_ms),
            "Изменились условия аренды"
        );
        let updated = Self::send(
            self.req(key, Method::PATCH, &path(s)?)
                .json(&json!({"stopAt":stop_at(end)})),
            false,
        )
        .await?;
        verify(&updated, s)?;
        ensure!(
            matches_terms(&updated, s, end),
            "Runpod не подтвердил новый лимит"
        );
        Ok(())
    }
    pub async fn destroy(&self, key: &str, s: &Session) -> Result<bool> {
        if self.inspect(key, s).await?.is_none() {
            return Ok(true);
        }
        Self::send(self.req(key, Method::DELETE, &path(s)?), true).await?;
        Ok(self.inspect(key, s).await?.is_none())
    }
}
