//! Aggregate timings from successful llama.cpp responses. Never persist message contents.
use super::*;
use crate::db::Database;
use std::sync::Arc;

pub(super) fn key(provider: &str, gpu: &str, sha: &str) -> String {
    // The file digest includes quantization. Changes to engine or context start a new series.
    format!("{provider}|{gpu}|{sha}|{IMAGE}|8192")
}

pub struct Meter {
    st: Arc<AppState>,
    fingerprint: String,
    buffer: Vec<u8>,
    sample: Option<(u64, f64)>,
    disabled: bool,
}

impl Meter {
    pub async fn new(st: Arc<AppState>, id: &str) -> Option<Self> {
        let (_, session) = id.split_once(':')?;
        let fingerprint = st.cloud.workers.lock().await.get(session)?.bench.clone();
        Some(Self {
            st,
            fingerprint,
            buffer: vec![],
            sample: None,
            disabled: false,
        })
    }

    pub fn push(&mut self, data: &[u8], sse: bool) {
        for part in data.split_inclusive(|&b| b == b'\n') {
            if self.disabled {
                return;
            }
            if self.buffer.len() + part.len() > 1024 * 1024 {
                self.disabled = true;
                return;
            }
            self.buffer.extend_from_slice(part);
            if sse && part.ends_with(b"\n") {
                if let Some(payload) = self.buffer.strip_prefix(b"data:") {
                    let payload = payload.trim_ascii();
                    if payload == b"[DONE]" {
                        self.commit();
                        return;
                    }
                    if let Ok(v) = serde_json::from_slice::<Value>(payload) {
                        if !v["error"].is_null() {
                            self.disabled = true;
                            return;
                        }
                        if let Some(sample) = timing(&v) {
                            self.sample = Some(sample)
                        }
                    }
                }
                self.buffer.clear()
            }
        }
    }
    pub fn finish(&mut self) {
        if !self.disabled {
            self.sample = serde_json::from_slice(&self.buffer)
                .ok()
                .and_then(|v| timing(&v));
            self.commit()
        }
    }
    fn commit(&mut self) {
        self.disabled = true;
        if let Some((tokens, ms)) = self.sample.take() {
            if let Err(e) = self.st.db.record_benchmark(&self.fingerprint, tokens, ms) {
                tracing::warn!("Не удалось сохранить замер GPU: {e}")
            }
        }
    }
}

fn timing(v: &Value) -> Option<(u64, f64)> {
    if !v["error"].is_null() {
        return None;
    }
    let t = &v["timings"];
    let tokens = t["predicted_n"].as_u64()?;
    let ms = t["predicted_ms"].as_f64()?;
    // Short generations are dominated by startup noise.
    ((16..=8192).contains(&tokens)
        && ms > 0.
        && ms <= 86_400_000.
        && tokens as f64 * 1000. / ms <= 10000.)
        .then_some((tokens, ms))
}

pub(super) struct Estimate {
    pub offer: Offer,
    pub cost: f64,
    pub disk_hour: f64,
    pub samples: usize,
    pub tps: Option<f64>,
    pub range: String,
    pub confidence: &'static str,
    pub tier: &'static str,
    pub title: &'static str,
}

impl Estimate {
    pub fn per_million(&self, minutes: u32) -> Option<f64> {
        self.tps
            .map(|t| self.cost * 1_000_000. / (minutes as f64 * 60. * t))
    }
}

pub(super) fn disk_rate(provider: &str, disk: u64) -> f64 {
    // Runpod container disk at $0.10/GB-month, using an average 730-hour month.
    // Vast already includes allocated storage in dph_total.
    if provider == RP {
        disk as f64 * 0.10 / 730.
    } else {
        0.
    }
}
pub(super) fn median(sorted: &[f64]) -> Option<f64> {
    let n = sorted.len();
    (n > 0).then(|| (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.)
}

pub(super) fn rank(
    db: &Database,
    offers: Vec<Offer>,
    provider: &str,
    sha: &str,
    bytes: u64,
    disk: u64,
    minutes: u32,
) -> Result<Vec<Estimate>> {
    let mut options = vec![];
    for o in offers {
        let speeds = db.speeds(&key(provider, &o.gpu_name, sha))?;
        let n = speeds.len();
        let disk_hour = disk_rate(provider, disk);
        let cost = (o.dph_total + disk_hour) * minutes as f64 / 60.
            + bytes as f64 / 1e9 * o.inet_down_cost;
        let mut e = Estimate {
            offer: o,
            cost,
            disk_hour,
            samples: n,
            tps: None,
            range: String::new(),
            confidence: "unknown",
            tier: "alternative",
            title: "Другой доступный GPU",
        };
        if let Some(median) = median(&speeds) {
            let lo = speeds[n / 10];
            let hi = speeds[n - 1 - n / 10];
            e.tps = Some(median);
            e.range = if n == 1 {
                format!("{median:.1}")
            } else {
                format!("{lo:.1}–{hi:.1}")
            };
            e.confidence = if n < 5 || hi > lo * 1.5 {
                "low"
            } else if n >= 20 && hi <= lo * 1.2 {
                "high"
            } else {
                "medium"
            };
        }
        options.push(e);
    }
    options.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    let mut chosen = vec![];
    for tier in 0..3 {
        if options.is_empty() {
            break;
        }
        let measured = options.iter().any(|e| e.tps.is_some());
        let proxy = !measured && options.iter().any(|e| e.offer.dlperf > 0.);
        let index = if tier == 0 || !(proxy || measured) {
            0
        } else {
            let score = |e: &Estimate| {
                let speed = if measured {
                    e.tps.unwrap_or(0.)
                } else {
                    e.offer.dlperf
                };
                if tier == 1 {
                    speed / e.cost
                } else {
                    speed
                }
            };
            options
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| score(a).total_cmp(&score(b)))
                .unwrap()
                .0
        };
        let mut item = options.remove(index);
        (item.tier, item.title) = match tier {
            0 => ("cheapest", "Минимальная оценка за сеанс"),
            1 if measured => ("optimal", "Цена за токен · из оставшихся"),
            2 if measured => ("fastest", "Скорость · из оставшихся"),
            1 if proxy => ("optimal", "DLPerf за доллар · из оставшихся"),
            2 if proxy => ("fastest", "DLPerf · из оставшихся"),
            _ => ("alternative", "Следующий по цене"),
        };
        chosen.push(item)
    }
    Ok(chosen)
}
