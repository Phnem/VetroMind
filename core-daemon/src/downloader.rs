use crate::gguf::compute_sha256;
use anyhow::{anyhow, bail, Result};
use futures_util::StreamExt;
use reqwest::Client;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

/// Размер чанка по умолчанию (4 МБ для крупных моделей; аналогично UpdateDownloader.kt в Vetro Collection)
pub const DEFAULT_CHUNK_BYTES: u64 = 4 * 1024 * 1024;
/// Минимальный размер файла для параллельного скачивания
pub const PARALLEL_MIN_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DownloadSpec {
    pub id: String,
    pub url: String,
    pub auth_bearer: Option<String>,
    pub expected_size: Option<u64>,
    pub expected_sha256: Option<String>,
    pub staging_dir: PathBuf,
    pub blobs_dir: PathBuf,
    pub connections: usize,
    pub chunk_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct CompletedDownload {
    pub sha256: String,
    pub blob_path: PathBuf,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub speed_bps: u64,
}

/// Безопасный параллельный загрузчик моделей (перенос принципов UpdateDownloader.kt из Vetro Collection):
/// - единый `.part` + карта завершённых чанков `.part.map` (`v1 <total> <chunkBytes>`)
/// - пробный запрос `Range: bytes=0-0` для раскрытия CDN-редиректов и проверки поддержки Range
/// - автоматический fallback в однопоточную загрузку при HTTP 200 на Range
/// - проверка свободного места на диске, размера и SHA-256 до атомарной публикации в `blobs/sha256/`
pub async fn download_verified_blob<F>(
    client: &Client,
    spec: &DownloadSpec,
    cancel_flag: Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<CompletedDownload>
where
    F: FnMut(DownloadProgress) + Send + 'static,
{
    fs::create_dir_all(&spec.staging_dir)?;
    fs::create_dir_all(&spec.blobs_dir)?;

    // Если ожидаемый SHA-256 известен и проверенный блоб уже в едином хранилище — не качаем повторно! (док. 04, раздел 7)
    if let Some(ref expected) = spec.expected_sha256 {
        let existing = spec.blobs_dir.join(expected.to_lowercase());
        if existing.is_file() {
            let actual = compute_sha256(&existing)?;
            if actual.eq_ignore_ascii_case(expected) {
                let sz = fs::metadata(&existing)?.len();
                on_progress(DownloadProgress {
                    done_bytes: sz,
                    total_bytes: sz,
                    speed_bps: 0,
                });
                return Ok(CompletedDownload {
                    sha256: actual,
                    blob_path: existing,
                    size_bytes: sz,
                });
            }
        }
    }

    let safe_id: String = spec
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let part_path = spec.staging_dir.join(format!("{safe_id}.part"));
    let map_path = spec.staging_dir.join(format!("{safe_id}.part.map"));

    // Пробный запрос для определения итогового URL, размера и поддержки HTTP Range
    let probe = probe_url(client, &spec.url, spec.auth_bearer.as_deref()).await?;
    let total_bytes = spec.expected_size.or(probe.total_bytes).unwrap_or(0);

    // Проверка доступного места до начала скачивания (док. 04, раздел 1)
    if total_bytes > 0 {
        let disks = sysinfo::Disks::new_with_refreshed_list();
        let canonical = spec
            .staging_dir
            .canonicalize()
            .unwrap_or_else(|_| spec.staging_dir.clone());
        let canon_str = canonical.to_string_lossy().to_lowercase();
        if let Some(disk) = disks.list().iter().find(|d| {
            let m = d.mount_point().to_string_lossy().to_lowercase();
            canon_str.trim_start_matches(r"\\?\").starts_with(&m)
        }) {
            let needed = total_bytes + (total_bytes / 20);
            if disk.available_space() < needed {
                bail!(
                    "Недостаточно места на диске: требуется {:.2} ГБ, доступно {:.2} ГБ",
                    needed as f64 / 1e9,
                    disk.available_space() as f64 / 1e9
                );
            }
        }
    }

    let use_parallel = probe.supports_range
        && spec.connections > 1
        && total_bytes >= PARALLEL_MIN_BYTES;

    let progress_cb = Arc::new(Mutex::new(on_progress));

    if use_parallel {
        let chunk_bytes = spec.chunk_bytes.max(1024 * 1024);
        download_parallel(
            client,
            &probe.resolved_url,
            &spec.url,
            spec.auth_bearer.as_deref(),
            total_bytes,
            chunk_bytes,
            spec.connections.clamp(2, 12),
            &part_path,
            &map_path,
            cancel_flag.clone(),
            progress_cb.clone(),
        )
        .await?;
    } else {
        download_sequential(
            client,
            &probe.resolved_url,
            spec.auth_bearer.as_deref(),
            total_bytes,
            &part_path,
            &map_path,
            cancel_flag.clone(),
            progress_cb.clone(),
        )
        .await?;
    }

    if cancel_flag.load(Ordering::Relaxed) {
        bail!("Загрузка отменена пользователем");
    }

    // Проверка итогового размера
    let actual_size = fs::metadata(&part_path)?.len();
    if let Some(exp) = spec.expected_size.filter(|&s| s > 0) {
        if actual_size != exp {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_file(&map_path);
            bail!("Ошибка целостности размера: получено {actual_size} байт вместо {exp}");
        }
    }

    // Проверка контрольной суммы SHA-256
    let part_for_hash = part_path.clone();
    let actual_sha256 = tokio::task::spawn_blocking(move || compute_sha256(&part_for_hash)).await??;
    if let Some(ref expected) = spec.expected_sha256 {
        if !actual_sha256.eq_ignore_ascii_case(expected) {
            let _ = fs::remove_file(&part_path);
            let _ = fs::remove_file(&map_path);
            bail!(
                "Ошибка целостности SHA-256: ожидалось {expected}, получено {actual_sha256}"
            );
        }
    }

    // Атомарная публикация в единое дедуплицированное хранилище blobs/sha256/<hash>
    let target_blob = spec.blobs_dir.join(&actual_sha256);
    // A file already there is kept only if it really has this hash: on a disk that other users can write to,
    // anyone could have put one under this name.
    let kept = target_blob.is_file() && {
        let existing = target_blob.clone();
        tokio::task::spawn_blocking(move || compute_sha256(&existing)).await??.eq_ignore_ascii_case(&actual_sha256)
    };
    if kept {
        let _ = fs::remove_file(&part_path);
    } else {
        if target_blob.symlink_metadata().is_ok() {
            fs::remove_file(&target_blob)?;
        }
        fs::rename(&part_path, &target_blob).or_else(|_| {
            fs::copy(&part_path, &target_blob)?;
            fs::remove_file(&part_path)?;
            Ok::<(), std::io::Error>(())
        })?;
    }
    let _ = fs::remove_file(&map_path);

    Ok(CompletedDownload {
        sha256: actual_sha256,
        blob_path: target_blob,
        size_bytes: actual_size,
    })
}

struct ProbeResult {
    resolved_url: String,
    total_bytes: Option<u64>,
    supports_range: bool,
}

/// The Hugging Face token goes to Hugging Face and nowhere else: not to another address a download names,
/// and not to one Hugging Face redirects to.
fn authorize(req: reqwest::RequestBuilder, url: &str, bearer: Option<&str>) -> reqwest::RequestBuilder {
    let trusted = reqwest::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some("huggingface.co"));
    match bearer.filter(|_| trusted) {
        Some(token) => req.bearer_auth(token),
        None => req,
    }
}

async fn probe_url(client: &Client, url: &str, bearer: Option<&str>) -> Result<ProbeResult> {
    let req = authorize(client.get(url).header("Range", "bytes=0-0"), url, bearer);
    let resp = req.send().await?;
    let status = resp.status();
    if !status.is_success() && status.as_u16() != 206 {
        bail!("HTTP ошибка при проверке источника: {status}");
    }
    let resolved_url = resp.url().to_string();
    let supports_range = status.as_u16() == 206;
    let total_bytes = if supports_range {
        resp.headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split('/').nth(1))
            .and_then(|n| n.parse::<u64>().ok())
    } else {
        resp.content_length()
    };
    Ok(ProbeResult {
        resolved_url,
        total_bytes,
        supports_range,
    })
}

#[allow(clippy::too_many_arguments)]
async fn download_parallel<F>(
    client: &Client,
    initial_url: &str,
    original_url: &str,
    bearer: Option<&str>,
    total_bytes: u64,
    chunk_bytes: u64,
    connections: usize,
    part_path: &Path,
    map_path: &Path,
    cancel_flag: Arc<AtomicBool>,
    progress_cb: Arc<Mutex<F>>,
) -> Result<()>
where
    F: FnMut(DownloadProgress) + Send + 'static,
{
    let chunk_count = total_bytes.div_ceil(chunk_bytes) as usize;
    let header = format!("v1 {total_bytes} {chunk_bytes}");

    let mut finished: HashSet<usize> = HashSet::new();
    let resumable = part_path.is_file()
        && fs::metadata(part_path).map(|m| m.len()).unwrap_or(0) == total_bytes
        && map_path.is_file()
        && fs::read_to_string(map_path)
            .ok()
            .and_then(|s| s.lines().next().map(|l| l == header))
            .unwrap_or(false);

    if resumable {
        if let Ok(content) = fs::read_to_string(map_path) {
            for line in content.lines().skip(1) {
                if let Ok(idx) = line.trim().parse::<usize>() {
                    if idx < chunk_count {
                        finished.insert(idx);
                    }
                }
            }
        }
    } else {
        let f = File::create(part_path)?;
        f.set_len(total_bytes)?;
        fs::write(map_path, format!("{header}\n"))?;
    }

    let chunk_len = move |idx: usize| -> u64 {
        let start = idx as u64 * chunk_bytes;
        chunk_bytes.min(total_bytes.saturating_sub(start))
    };

    let initial_done: u64 = finished.iter().map(|&i| chunk_len(i)).sum();
    let done_counter = Arc::new(AtomicU64::new(initial_done));

    let pending: Vec<usize> = (0..chunk_count)
        .filter(|i| !finished.contains(i))
        .collect();
    let queue = Arc::new(Mutex::new(std::collections::VecDeque::from(pending)));
    let map_lock = Arc::new(Mutex::new(()));
    let resolved_url = Arc::new(AsyncMutex::new(initial_url.to_string()));

    // Тикер прогресса (как в UpdateDownloader.kt)
    let ticker_done = done_counter.clone();
    let ticker_cancel = cancel_flag.clone();
    let ticker_cb = progress_cb.clone();
    let ticker_stop = Arc::new(AtomicBool::new(false));
    let ticker_stop_flag = ticker_stop.clone();
    let ticker = tokio::spawn(async move {
        let mut last_bytes = ticker_done.load(Ordering::Relaxed);
        let mut last_at = std::time::Instant::now();
        let mut smoothed_speed = 0u64;
        while !ticker_stop_flag.load(Ordering::Relaxed) && !ticker_cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let now_bytes = ticker_done.load(Ordering::Relaxed);
            let elapsed_ms = last_at.elapsed().as_millis().max(1) as u64;
            if elapsed_ms >= 500 {
                let instant = now_bytes.saturating_sub(last_bytes) * 1000 / elapsed_ms;
                smoothed_speed = if smoothed_speed == 0 {
                    instant
                } else {
                    (smoothed_speed * 7 + instant * 3) / 10
                };
                last_bytes = now_bytes;
                last_at = std::time::Instant::now();
            }
            if let Ok(mut cb) = ticker_cb.lock() {
                cb(DownloadProgress {
                    done_bytes: now_bytes,
                    total_bytes,
                    speed_bps: smoothed_speed,
                });
            }
        }
    });

    let mut handles = Vec::new();
    for _ in 0..connections {
        let client = client.clone();
        let queue = queue.clone();
        let done = done_counter.clone();
        let part_p = part_path.to_path_buf();
        let map_p = map_path.to_path_buf();
        let map_lock = map_lock.clone();
        let cancel = cancel_flag.clone();
        let url_arc = resolved_url.clone();
        let orig_url = original_url.to_string();
        let auth = bearer.map(|s| s.to_string());

        handles.push(tokio::spawn(async move {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Ok::<(), anyhow::Error>(());
                }
                let next_idx = { queue.lock().unwrap().pop_front() };
                let Some(idx) = next_idx else {
                    return Ok(());
                };
                let start = idx as u64 * chunk_bytes;
                let end = (start + chunk_len(idx)).saturating_sub(1);

                fetch_chunk_with_retries(
                    &client,
                    &url_arc,
                    &orig_url,
                    auth.as_deref(),
                    start,
                    end,
                    &part_p,
                    &done,
                    &cancel,
                )
                .await?;

                let _g = map_lock.lock().unwrap();
                let mut mf = OpenOptions::new().create(true).append(true).open(&map_p)?;
                writeln!(mf, "{idx}")?;
            }
        }));
    }

    let mut first_err: Option<anyhow::Error> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(anyhow!("download worker join error: {e}"));
                }
            }
        }
    }

    ticker_stop.store(true, Ordering::Relaxed);
    let _ = ticker.await;

    if let Some(err) = first_err {
        return Err(err);
    }

    if let Ok(mut cb) = progress_cb.lock() {
        cb(DownloadProgress {
            done_bytes: done_counter.load(Ordering::Relaxed),
            total_bytes,
            speed_bps: 0,
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn fetch_chunk_with_retries(
    client: &Client,
    url_arc: &Arc<AsyncMutex<String>>,
    original_url: &str,
    bearer: Option<&str>,
    start: u64,
    end: u64,
    part_path: &Path,
    done_counter: &Arc<AtomicU64>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<()> {
    let wanted = end - start + 1;
    let mut have = 0u64;
    let mut attempts = 0u32;

    while have < wanted {
        if cancel_flag.load(Ordering::Relaxed) {
            bail!("Загрузка отменена");
        }
        let target_url = url_arc.lock().await.clone();
        let range_hdr = format!("bytes={}-{end}", start + have);
        let req = authorize(client.get(&target_url).header("Range", range_hdr), &target_url, bearer);
        match req.send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if matches!(code, 400 | 401 | 403 | 410) {
                    // Подпись CDN истекла — переполучаем итоговый URL
                    if let Ok(new_probe) = probe_url(client, original_url, bearer).await {
                        *url_arc.lock().await = new_probe.resolved_url;
                    }
                    attempts += 1;
                    if attempts >= 4 {
                        bail!("HTTP {code} при загрузке чанка {start}-{end}");
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(attempts as u64)).await;
                    continue;
                }
                if code != 206 {
                    bail!("Ожидался HTTP 206, получен {code}");
                }
                let mut stream = resp.bytes_stream();
                while let Some(chunk_res) = stream.next().await {
                    if cancel_flag.load(Ordering::Relaxed) {
                        bail!("Загрузка отменена");
                    }
                    let bytes = chunk_res?;
                    let to_write = (bytes.len() as u64).min(wanted - have) as usize;
                    let offset = start + have;
                    write_at(part_path, offset, &bytes[..to_write])?;
                    have += to_write as u64;
                    done_counter.fetch_add(to_write as u64, Ordering::Relaxed);
                }
            }
            Err(err) => {
                attempts += 1;
                if attempts >= 4 {
                    return Err(anyhow!("Сетевой сбой чанка {start}-{end}: {err}"));
                }
                tokio::time::sleep(std::time::Duration::from_secs(attempts as u64)).await;
            }
        }
    }
    Ok(())
}

fn write_at(path: &Path, offset: u64, data: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().write(true).open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(data)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_sequential<F>(
    client: &Client,
    url: &str,
    bearer: Option<&str>,
    expected_total: u64,
    part_path: &Path,
    map_path: &Path,
    cancel_flag: Arc<AtomicBool>,
    progress_cb: Arc<Mutex<F>>,
) -> Result<()>
where
    F: FnMut(DownloadProgress) + Send + 'static,
{
    if map_path.exists() {
        let _ = fs::remove_file(part_path);
        let _ = fs::remove_file(map_path);
    }
    let mut have = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
    if expected_total > 0 && have > expected_total {
        let _ = fs::remove_file(part_path);
        have = 0;
    }

    let mut req = client.get(url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let req = authorize(req, url, bearer);
    let resp = req.send().await?;
    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        bail!("HTTP ошибка загрузки: {}", resp.status());
    }
    let resumed = resp.status().as_u16() == 206;
    if !resumed {
        have = 0;
    }
    let total = if expected_total > 0 {
        expected_total
    } else {
        resp.content_length().map(|c| c + have).unwrap_or(0)
    };

    let mut file = OpenOptions::new().create(true).write(true).open(part_path)?;
    if resumed {
        file.seek(SeekFrom::Start(have))?;
    } else {
        file.set_len(0)?;
    }

    let mut done = have;
    let mut last_at = std::time::Instant::now();
    let mut last_bytes = done;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        if cancel_flag.load(Ordering::Relaxed) {
            bail!("Загрузка отменена");
        }
        let bytes = chunk?;
        file.write_all(&bytes)?;
        done += bytes.len() as u64;
        let elapsed_ms = last_at.elapsed().as_millis() as u64;
        if elapsed_ms >= 350 {
            let speed = done.saturating_sub(last_bytes) * 1000 / elapsed_ms.max(1);
            last_bytes = done;
            last_at = std::time::Instant::now();
            if let Ok(mut cb) = progress_cb.lock() {
                cb(DownloadProgress {
                    done_bytes: done,
                    total_bytes: total,
                    speed_bps: speed,
                });
            }
        }
    }
    file.flush()?;
    if let Ok(mut cb) = progress_cb.lock() {
        cb(DownloadProgress {
            done_bytes: done,
            total_bytes: total.max(done),
            speed_bps: 0,
        });
    }
    Ok(())
}

/// Утилита проверки наличия и чтения заголовка файла для тестов
#[allow(dead_code)]
pub fn read_prefix(path: &Path, len: usize) -> Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; len];
    let n = f.read(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}


#[cfg(test)]
mod token_tests {
    use super::authorize;

    #[test]
    fn the_token_goes_to_hugging_face_only() {
        let client = reqwest::Client::new();
        let sent = |url: &str| {
            authorize(client.get(url), url, Some("hf_x")).build().unwrap().headers().get("authorization")
                .is_some_and(|v| v.to_str().unwrap_or_default().contains("hf_x"))
        };
        assert!(sent("https://huggingface.co/org/model/resolve/main/a.gguf"));
        for url in [
            "http://huggingface.co/a",
            "https://huggingface.co.example.org/a",
            "https://example.org/huggingface.co",
            "https://huggingface.co@example.org/a",
            "http://127.0.0.1:8000/a",
        ] {
            assert!(!sent(url), "{url}");
        }
    }
}
