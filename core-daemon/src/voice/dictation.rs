use super::pack::Pack;
use crate::api::AppState;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{
    multipart::{Form, Part},
    Client,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    net::TcpListener,
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    sync::{watch, Mutex as AsyncMutex},
    time::{sleep, timeout},
};

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Ru,
    En,
}

pub struct Progress {
    lang: Lang,
    started: Instant,
    total: u64,
    done: AtomicU64,
    warming: AtomicBool,
    cancel: watch::Sender<bool>,
}
impl Progress {
    pub fn add(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }
}
#[derive(Default)]
struct Jobs {
    active: Option<Arc<Progress>>,
    failed: Option<(Lang, String)>,
}

#[derive(Default)]
pub struct Runtime {
    pub(super) verified: super::pack::Verified,
    pair: AsyncMutex<Option<Pair>>,
    jobs: Mutex<Jobs>,
}
impl Runtime {
    pub fn idle(&self) -> bool {
        self.pair.try_lock().is_ok_and(|p| p.is_none()) && self.jobs.lock().unwrap().active.is_none()
    }
    pub fn sweep(&self, pressure: bool, enabled: bool) {
        if !enabled {
            if let Some(p) = &self.jobs.lock().unwrap().active {
                let _ = p.cancel.send(true);
            }
        }
        if let Ok(mut pair) = self.pair.try_lock() {
            if pressure
                || !enabled
                || pair
                    .as_ref()
                    .is_some_and(|p| p.used.elapsed() >= Duration::from_secs(900))
            {
                *pair = None;
            }
        }
    }
    pub fn status(&self, st: &AppState, lang: Lang) -> Value {
        let pack = Pack::new(st, lang);
        let mut total = pack.needed();
        let mut done = 0;
        let mut speed = 0;
        let mut error = None;
        let mut status = if !pack.installed() {
            "missing"
        } else {
            "installed_cold"
        };
        if let Ok(mut pair) = self.pair.try_lock() {
            if let Some(p) = pair.as_mut().filter(|p| p.lang == lang) {
                if p.asr.alive() && p.editor.as_mut().is_none_or(Server::alive) {
                    status = "ready";
                }
            }
        }
        let jobs = self.jobs.lock().unwrap();
        if let Some(p) = jobs.active.as_ref().filter(|p| p.lang == lang) {
            total = p.total;
            done = p.done.load(Ordering::Relaxed).min(total);
            speed = (done as f64 / p.started.elapsed().as_secs_f64().max(0.1)) as u64;
            status = if p.warming.load(Ordering::Relaxed) {
                "warming"
            } else {
                "downloading"
            };
        } else if let Some((_, msg)) = jobs.failed.as_ref().filter(|(l, _)| *l == lang) {
            error = Some(msg);
            status = "failed";
        }
        json!({"lang":lang,"status":status,"total_bytes":total,"downloaded_bytes":done,
            "speed_bps":speed,"error":error,"installed":pack.installed(),"weak":pack.weak})
    }
    pub fn cancel(&self, lang: Lang) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(p) = jobs.active.as_ref().filter(|p| p.lang == lang) {
            let _ = p.cancel.send(true);
        }
        if jobs.failed.as_ref().is_some_and(|(l, _)| *l == lang) {
            jobs.failed = None;
        }
    }
    pub fn start(st: Arc<AppState>, lang: Lang, download: bool) -> Result<()> {
        let pack = Pack::new(&st, lang);
        let (tx, mut rx) = watch::channel(false);
        let progress = Arc::new(Progress {
            lang,
            started: Instant::now(),
            total: pack.needed(),
            done: 0.into(),
            warming: (!download).into(),
            cancel: tx,
        });
        {
            let mut jobs = st.voice.jobs.lock().unwrap();
            if let Some(p) = &jobs.active {
                ensure!(
                    p.lang == lang && !*p.cancel.borrow(),
                    "Another voice operation is in progress"
                );
                return Ok(());
            }
            ensure!(download || pack.installed(), "Missing voice pack");
            jobs.active = Some(progress.clone());
            jobs.failed = None;
        }
        tokio::spawn(async move {
            let result = tokio::select! {
                biased;
                _=rx.changed()=>Ok(()),
                result=async{
                    if download{pack.install(&st.http,&progress).await?;}
                    progress.warming.store(true,Ordering::Relaxed);
                    let mut pair=st.voice.pair.lock().await;
                    prepare(&mut pair,&pack).await?;
                    Ok::<(),anyhow::Error>(())
                }=>result
            };
            let mut jobs = st.voice.jobs.lock().unwrap();
            jobs.active = None;
            if let Err(e) = result {
                jobs.failed = Some((lang, format!("{e:#}")));
            }
        });
        Ok(())
    }
    pub async fn transcribe(&self, st: &AppState, lang: Lang, b64: &str) -> Result<Value> {
        let data = STANDARD.decode(b64)?;
        if silent(&data)? {
            return Ok(transcript("", ""));
        }
        let pack = Pack::new(st, lang);
        ensure!(pack.installed(), "Missing voice pack");
        let mut pair = self.pair.lock().await;
        let pair = prepare(&mut pair, &pack).await?;
        let settings = super::dictionary::Settings::read(&st.db)?;
        let dictionary = super::dictionary::Dictionary::new(&settings);
        let raw = pair.recognize(data, &dictionary.prompt).await?;
        pair.used = Instant::now();
        if no_speech(&raw) || dictionary.is_echo(&raw) {
            return Ok(transcript("", ""));
        }
        let corrected = dictionary.apply(&raw, true);
        Ok(edited_or_raw(&raw, async {
            let edited = pair.edit(&corrected).await?;
            Ok(dictionary.apply(&edited, false))
        })
        .await)
    }
}

async fn edited_or_raw(
    raw: &str,
    edit: impl std::future::Future<Output = Result<String>>,
) -> Value {
    let clean = timeout(Duration::from_secs(3), edit)
        .await
        .ok()
        .and_then(Result::ok);
    transcript(raw, clean.as_deref().unwrap_or(raw))
}

fn transcript(raw: &str, clean: &str) -> Value {
    json!({"text":clean,"raw_text":raw,"clean_text":clean})
}
fn silent(w: &[u8]) -> Result<bool> {
    ensure!(
        w.len() >= 44
            && &w[..4] == b"RIFF"
            && &w[8..16] == b"WAVEfmt "
            && w[16..24] == [16, 0, 0, 0, 1, 0, 1, 0]
            && w[24..28] == 16000u32.to_le_bytes()
            && w[32..36] == [2, 0, 16, 0]
            && &w[36..40] == b"data"
            && w[40..44] == ((w.len() - 44) as u32).to_le_bytes()
            && w.len() % 2 == 0,
        "Expected 16 kHz mono PCM16 WAV"
    );
    Ok(w[44..]
        .chunks_exact(2)
        .all(|x| i16::from_le_bytes([x[0], x[1]]).unsigned_abs() < 16))
}
fn no_speech(text: &str) -> bool {
    let text = text.trim();
    !text.chars().any(char::is_alphanumeric)
        || (text.starts_with('[') && text.ends_with(']'))
        || matches!(
            text.to_lowercase().as_str(),
            "(music)"
                | "(noise)"
                | "(silence)"
                | "(тишина)"
                | "(шум)"
                | "(музыка)"
                | "[blank_audio]"
        )
}

struct Server {
    child: Child,
    url: String,
}
impl Server {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    async fn start(
        client: &Client,
        exe: &Path,
        model: &Path,
        vad: Option<&Path>,
        cpu: bool,
    ) -> Result<Self> {
        let mut cmd = Command::new(exe);
        cmd.arg("-m").arg(model);
        if let Some(vad) = vad {
            cmd.arg("--vad").arg("--vad-model").arg(vad);
            if cpu {
                cmd.arg("--no-gpu");
            }
        } else {
            cmd.args([
                "-c",
                "4096",
                "-np",
                "1",
                "-ngl",
                if cpu { "0" } else { "99" },
                "--jinja",
            ]);
        }
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let child = cmd
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("Voice server launch failed")?;
        crate::backends::guard::tie(&child);
        let mut server = Server {
            child,
            url: format!("http://127.0.0.1:{port}"),
        };
        let start = Instant::now();
        loop {
            ensure!(server.alive(), "Voice server exited during startup");
            ensure!(
                start.elapsed() < Duration::from_secs(90),
                "Voice server startup timed out"
            );
            if client
                .get(format!("{}/health", server.url))
                .timeout(Duration::from_secs(1))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                return Ok(server);
            }
            sleep(Duration::from_millis(120)).await;
        }
    }
}

struct Pair {
    lang: Lang,
    used: Instant,
    client: Client,
    asr: Server,
    editor: Option<Server>,
}

async fn prepare<'a>(slot: &'a mut Option<Pair>, pack: &Pack) -> Result<&'a mut Pair> {
    let valid = slot.as_mut().is_some_and(|p| {
        p.lang == pack.lang && p.asr.alive() && p.editor.as_mut().is_none_or(Server::alive)
    });
    if !valid {
        *slot = None;
        pack.verify().await?;
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(120))
            .build()?;
        let whisper = pack.whisper().context("Missing speech server")?;
        let llama = pack.llama().context("Missing editing server")?;
        let (asr_model, vad, editor_model) = (pack.asr(), pack.vad(), pack.editor());
        let cpu = pack.weak || pack.low_memory;
        let (mut asr, mut editor) = tokio::join!(
            Server::start(&client, &whisper, &asr_model, Some(&vad), cpu),
            Server::start(&client, &llama, &editor_model, None, cpu)
        );
        if asr.is_err() && crate::runtime_updates::reject(&whisper) {
            if let Some(prev) = pack.whisper().filter(|p| p != &whisper) {
                tracing::warn!(
                    failed = %whisper.display(),
                    fallback = %prev.display(),
                    "Managed whisper-server failed to start; rolling back to previous build"
                );
                asr = Server::start(&client, &prev, &asr_model, Some(&vad), cpu).await;
                if asr.is_err() {
                    crate::runtime_updates::reject(&prev);
                }
            }
        }
        if editor.is_err() && crate::runtime_updates::reject(&llama) {
            if let Some(prev) = pack.llama().filter(|p| p != &llama) {
                tracing::warn!(
                    failed = %llama.display(),
                    fallback = %prev.display(),
                    "Managed voice llama-server failed to start; rolling back to previous build"
                );
                editor = Server::start(&client, &prev, &editor_model, None, cpu).await;
                if editor.is_err() {
                    crate::runtime_updates::reject(&prev);
                }
            }
        }
        if let Err(e) = &editor {
            tracing::warn!("Voice editor unavailable, using raw transcripts: {e}");
        }
        let pair = Pair {
            lang: pack.lang,
            used: Instant::now(),
            client,
            asr: asr.context("Speech recognition unavailable")?,
            editor: editor.ok(),
        };
        // /health precedes shader compilation and prompt evaluation on the first inference.
        // Pre-fill the same prefix as real dictation without ever sending microphone data.
        if pair.editor.is_some() {
            let sample = if pair.lang == Lang::Ru {
                "Проверка звука."
            } else {
                "Sound check."
            };
            if !matches!(
                timeout(Duration::from_secs(45), pair.edit(sample)).await,
                Ok(Ok(_))
            ) {
                tracing::warn!("Voice editor warmup failed, raw transcript fallback enabled");
            }
        }
        *slot = Some(pair);
    }
    let pair = slot.as_mut().unwrap();
    pair.used = Instant::now();
    Ok(pair)
}
impl Pair {
    async fn recognize(&self, wav: Vec<u8>, prompt: &str) -> Result<String> {
        let language = if self.lang == Lang::Ru { "ru" } else { "en" };
        let form = Form::new()
            .part(
                "file",
                Part::bytes(wav)
                    .file_name("audio.wav")
                    .mime_str("audio/wav")?,
            )
            .text("language", language)
            .text("temperature", "0")
            .text("temperature_inc", "0")
            .text("response_format", "json")
            .text("prompt", prompt.to_owned());
        let reply: Value = self
            .client
            .post(format!("{}/inference", self.asr.url))
            .multipart(form)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(reply["text"]
            .as_str()
            .context("Invalid speech response")?
            .trim()
            .to_owned())
    }
    async fn edit(&self, raw: &str) -> Result<String> {
        let url = &self.editor.as_ref().context("Editor unavailable")?.url;
        let tokens: Value = self
            .client
            .post(format!("{url}/tokenize"))
            .json(&json!({"content":raw}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let n = tokens["tokens"]
            .as_array()
            .context("Token count unavailable")?
            .len();
        let system = match self.lang {
            Lang::Ru => include_str!("ru.txt"),
            Lang::En => include_str!("en.txt"),
        };
        let (example, correction) = match self.lang {
            Lang::Ru => (
                "Ну, давай проведём созвон во вторник, нет, в пятницу.",
                "Давай проведём созвон в пятницу.",
            ),
            Lang::En => (
                "Um, schedule our call for Friday, no, Thursday.",
                "Schedule our call for Thursday.",
            ),
        };
        let body = json!({"messages":[{"role":"system","content":system},
            {"role":"user","content":example},{"role":"assistant","content":correction},
            {"role":"user","content":raw}],
            "temperature":0.0,"top_p":0.9,"max_tokens":(3*n).div_ceil(2).max(64),
            "chat_template_kwargs":{"enable_thinking":false},"stream":false});
        let reply: Value = self
            .client
            .post(format!("{url}/v1/chat/completions"))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        extract_edit(&reply)
    }
}

fn extract_edit(reply: &Value) -> Result<String> {
    let choice = &reply["choices"][0];
    ensure!(choice["finish_reason"] == "stop", "Truncated text");
    let text = choice["message"]["content"]
        .as_str()
        .context("Empty editor response")?;
    let text = text.rsplit("</think>").next().unwrap_or("").trim();
    // Small models sometimes append a parenthesized change log despite the system prompt.
    let text = text
        .split_once("\n\n(")
        .filter(|(_, note)| {
            let lower = note.to_lowercase();
            ["removed ", "corrected ", "edited ", "удалены ", "исправлен"]
                .iter()
                .any(|prefix| lower.starts_with(prefix))
        })
        .map_or(text, |(main, _)| main.trim());
    ensure!(
        !text.is_empty() && !text.contains("<think>"),
        "Missing edited text"
    );
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn checking_or_preparing_missing_packages_never_downloads() {
        let (_tmp, st) = crate::remote::tests::test_state();
        for lang in [Lang::Ru, Lang::En] {
            let status = st.voice.status(&st, lang);
            assert_eq!(status["status"], "missing");
            assert!(status["total_bytes"].as_u64().unwrap() > 1_000_000_000);
            assert!(Runtime::start(st.clone(), lang, false).is_err());
        }
        assert!(!super::super::voice_dir(&st.paths.engines_dir).exists());
    }

    #[test]
    fn pcm_and_silence() {
        let mut wav=b"RIFF&\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80>\0\0\0}\0\0\x02\0\x10\0data\x02\0\0\0\0\0".to_vec();
        assert!(silent(&wav).unwrap());
        wav[45] = 128;
        assert!(!silent(&wav).unwrap());
        wav[22] = 2;
        assert!(silent(&wav).is_err());
        assert!(silent(b"RIFF").is_err());
        for t in ["", " ... ", "[BLANK_AUDIO]", "(Шум)", "♪"] {
            assert!(no_speech(t));
        }
        assert!(!no_speech("Vetro Mind"));
    }

    #[tokio::test]
    async fn edits_fall_back_on_error_or_timeout() {
        let raw = "This is the original";
        let expected = transcript(raw, raw);
        assert_eq!(
            edited_or_raw(raw, async { anyhow::bail!("offline") }).await,
            expected
        );
        assert_eq!(edited_or_raw(raw, std::future::pending()).await, expected);
        assert_eq!(
            edited_or_raw(raw, async { Ok("Clean".into()) }).await["clean_text"],
            "Clean"
        );
    }

    #[test]
    fn no_thinking_truncated_or_editor_notes() {
        let completion = |reason: &str, s: &str| json!({"choices":[{"finish_reason":reason,"message":{"content":s}}]});
        assert_eq!(
            extract_edit(&completion(
                "stop",
                "<think>draft</think>Tuesday.\n\n(Removed fillers)"
            ))
            .unwrap(),
            "Tuesday."
        );
        assert!(extract_edit(&completion("length", "half")).is_err());
        assert!(extract_edit(&completion("stop", "<think>draft")).is_err());
    }
}
