//! Magnitude: a local inference server with its own kernels, for the model families no other specialised engine of
//! the catalog takes. The app keeps it whole in its own folder — program, settings and caches — so a Magnitude the
//! user installed themselves is neither read nor changed. Both release archives are pinned by SHA-256.
use super::install;
use super::polystrata::{named_view, Progress};
use crate::db::ModelRecord;
use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

pub const ID: &str = "magnitude";
pub const VERSION: &str = "0.3.50";
const RELEASE: &str = "https://github.com/magnitudedev/magnitude/releases/download/%40magnitudedev/cli%400.3.50";
const CLI_SHA256: &str = "cee8f7e252c63d52a6f3724cd813f949912f20f53ee502173bd995950b4d1b8c";
const CLI_BYTES: u64 = 170_587_813;
const ICN_SHA256: &str = "6e10e0da790e3a4f2a031639700fd6eff07b73800e6d8150fdb0582807579d89";
const ICN_BYTES: u64 = 189_077_879;
pub const DOWNLOAD_BYTES: u64 = CLI_BYTES + ICN_BYTES;
pub const CONTEXT: u32 = 32_768;
/// The server listens here and nowhere else.
pub const PORT: u16 = 10100;
/// The longest answer it takes a request for.
const MAX_TOKENS: u64 = 8192;

/// The same machines the app offers its other managed engine to: the only ones this was run on.
pub fn supported(driver: Option<&str>) -> bool {
    super::polystrata::supported(driver)
}

/// Where the server of one host lives: it is given this folder as the whole user profile.
pub struct Home(PathBuf);

impl Home {
    pub fn new(engines: &Path) -> Home {
        Home(engines.join("magnitude-data"))
    }

    fn state(&self) -> PathBuf {
        self.0.join(".magnitude")
    }

    fn cli_dir(&self) -> PathBuf {
        self.state().join("cli").join(VERSION)
    }

    fn icn_dir(&self) -> PathBuf {
        self.state()
            .join("releases/artifacts")
            .join(VERSION)
            .join("windows-x64-msvc/icn-base-windows-x64-msvc")
            .join(ICN_SHA256)
    }

    fn cli(&self) -> PathBuf {
        self.cli_dir().join("magnitude.exe")
    }

    pub fn present(&self) -> bool {
        self.cli().is_file() && self.icn_dir().join("bin/magnitude-inference.exe").is_file()
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(self.cli());
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("APPDATA", self.0.join("AppData/Roaming"))
            .env("LOCALAPPDATA", self.0.join("AppData/Local"))
            .env("TEMP", self.0.join("tmp"))
            .env("TMP", self.0.join("tmp"))
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        // Settings of the user's own tools would lead it into their folders.
        for name in ["HF_HOME", "HF_HUB_CACHE", "HUGGINGFACE_HUB_CACHE", "OLLAMA_MODELS", "MAGNITUDE_PORT"] {
            cmd.env_remove(name);
        }
        cmd
    }

    /// Writes the settings for serving one folder of models.
    fn configure(&self, folder: &Path) -> Result<()> {
        for dir in ["AppData/Roaming", "AppData/Local", "tmp", ".magnitude/cli"] {
            std::fs::create_dir_all(self.0.join(dir))?;
        }
        std::fs::write(self.state().join("cli/current"), VERSION)?;
        let config = json!({
            "autoDownloadUpdates": false,
            "pinnedVersion": VERSION,
            "modelIdleTimeoutMinutes": null,
            "models": { "paths": [folder.to_string_lossy()] },
        });
        std::fs::write(self.state().join("config.json"), serde_json::to_vec_pretty(&config)?)?;
        Ok(())
    }

    /// One command to the running server.
    async fn ask(&self, args: &[&str]) -> Result<Value> {
        let run = self.command().args(args).arg("--json").output();
        let out = tokio::time::timeout(Duration::from_secs(120), run).await.context("Magnitude не ответила на команду")??;
        if !out.status.success() {
            let text = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
            bail!("Magnitude: {}", text.chars().take(400).collect::<String>());
        }
        Ok(serde_json::from_slice(&out.stdout).unwrap_or(Value::Null))
    }
}

/// Unpacks one release archive and publishes it as `target`, whole or not at all.
pub(crate) async fn publish(archive: &Path, target: &Path) -> Result<()> {
    ensure!(!target.exists(), "Неполная установка движка в {}. Удалите эту папку и повторите.", target.display());
    let parent = target.parent().context("Нет папки движка")?;
    let staging = tempfile::Builder::new().prefix(".m-").tempdir_in(parent)?;
    let unpacked = staging.path().join("u");
    tokio::fs::create_dir(&unpacked).await?;
    install::unpack(archive, &unpacked).await?;
    tokio::fs::rename(&unpacked, target).await?;
    Ok(())
}

pub async fn install(client: &Client, engines: &Path, mut progress: impl FnMut(Progress) + Send) -> Result<()> {
    let home = Home::new(engines);
    let parts = [
        ("magnitude-cli-only", CLI_SHA256, CLI_BYTES, home.cli_dir(), "magnitude.exe"),
        ("magnitude-icn-base", ICN_SHA256, ICN_BYTES, home.icn_dir(), "bin/magnitude-inference.exe"),
    ];
    for (name, sha256, bytes, target, program) in parts {
        if target.join(program).is_file() {
            continue;
        }
        progress(Progress::Stage("Скачиваю Magnitude".into()));
        let parent = target.parent().context("Нет папки движка")?;
        tokio::fs::create_dir_all(parent).await?;
        let staging = tempfile::Builder::new().prefix(".d-").tempdir_in(parent)?;
        let archive = staging.path().join("archive");
        let url = format!("{RELEASE}/{name}-windows-x64-msvc.tar.gz");
        let response = client.get(url).timeout(Duration::from_secs(3600)).send().await.and_then(|r| r.error_for_status())
            .context("Не удалось скачать Magnitude с GitHub. Проверьте подключение и повторите.")?;
        install::save(response, &archive, Some(sha256), bytes, |n| progress(Progress::Bytes(n))).await?;
        publish(&archive, &target).await?;
    }
    Ok(())
}

pub fn spawn_server(engines: &Path, folder: &Path, log: &Path) -> Result<Child> {
    let home = Home::new(engines);
    ensure!(home.present(), "Magnitude не установлена");
    ensure!(
        std::net::TcpListener::bind(("127.0.0.1", PORT)).is_ok(),
        "Порт {PORT} занят: возможно, уже запущена другая Magnitude. Остановите её и повторите."
    );
    home.configure(folder)?;
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let out = std::fs::File::create(log)?;
    let err = out.try_clone()?;
    Ok(home.command().arg("serve").env("MAGNITUDE_CLI_LAUNCHER_PROTOCOL", "1").stdout(out).stderr(err).spawn()?)
}

/// The folder the server is pointed at. A file stored under its hash gets a folder of its own with a readable name.
pub fn model_folder(engines: &Path, model: &ModelRecord) -> Result<PathBuf> {
    let file = named_view(&Home::new(engines).0.join("links"), model, &[])?;
    Ok(file.parent().context("Нет папки модели")?.to_path_buf())
}

fn same_folder(a: &str, b: &Path) -> bool {
    let plain = |s: &str| s.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    plain(a) == plain(&b.to_string_lossy())
}

/// What Magnitude may report for our model: the file alone, or with a projector that lies beside it.
fn weights(folder: &Path, size: u64) -> Vec<u64> {
    let projectors = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        (name.contains("mmproj") && name.ends_with(".gguf")).then(|| entry.metadata().ok().map(|m| size + m.len())).flatten()
    });
    std::iter::once(size).chain(projectors).collect()
}

/// Magnitude names models itself and does not tell which file is which, so the model is the one found in its
/// folder that weighs exactly what ours does. A lone model of another size is somebody else's file.
fn select_model(list: &Value, folder: &Path, weights: &[u64]) -> Result<String> {
    let found: Vec<&Value> = list["models"].as_array().map(|m| {
        m.iter()
            .filter(|m| m["origin"]["source"]["path"].as_str().is_some_and(|p| same_folder(p, folder)))
            .filter(|m| m["storageBytes"].as_u64().is_some_and(|b| weights.contains(&b)))
            .collect()
    }).unwrap_or_default();
    match found.as_slice() {
        [] => bail!("Magnitude не увидела эту модель: такую архитектуру она не запускает."),
        [only] => only["modelId"].as_str().map(str::to_string).context("Magnitude не назвала модель"),
        _ => bail!("В папке модели несколько одинаковых GGUF, и Magnitude их не различить. Положите модель в отдельную папку."),
    }
}

fn alive(child: &mut Child) -> Result<()> {
    if let Some(status) = child.try_wait()? {
        bail!("Magnitude остановилась при запуске ({status}).");
    }
    Ok(())
}

/// Waits for the server, loads the model and returns the name requests must use.
pub async fn load(
    client: &Client, engines: &Path, child: &mut Child, folder: &Path, size: u64, context: u32,
) -> Result<String> {
    let home = Home::new(engines);
    // The first start also measures the computer, which takes about five minutes.
    let until = Instant::now() + Duration::from_secs(1200);
    let wait = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
    let late = "Magnitude не загрузила модель за 20 минут";
    loop {
        alive(child)?;
        let health = client.get(format!("http://127.0.0.1:{PORT}/health")).timeout(Duration::from_secs(3)).send().await;
        if let Ok(response) = health {
            if response.json::<Value>().await.is_ok_and(|v| v["service"] == "magnitude-acn" && v["state"]["_tag"] == "Ready") {
                break;
            }
        }
        ensure!(Instant::now() < until, late);
        wait(1).await;
    }
    let id = loop {
        alive(child)?;
        let list = home.ask(&["models", "list", "--all"]).await?;
        if list["initializing"] == false && list["preparation"]["discovery"]["complete"] == true {
            break select_model(&list, folder, &weights(folder, size))?;
        }
        ensure!(Instant::now() < until, late);
        wait(2).await;
    };
    // Its default drafter would download another model without asking.
    home.ask(&["models", "drafter", &id, "none"]).await?;
    home.ask(&["models", "context", &id, &context.to_string()]).await?;
    loop {
        alive(child)?;
        match home.ask(&["models", "load", &id]).await {
            Ok(_) => break,
            Err(e) if e.to_string().to_lowercase().contains("measur") && Instant::now() < until => wait(5).await,
            Err(e) => return Err(e),
        }
    }
    loop {
        alive(child)?;
        let shown = home.ask(&["models", "show", &id]).await?;
        let state = &shown["model"]["acquisitionState"]["residencyState"];
        match state["_tag"].as_str() {
            Some("Ready") => return Ok(id),
            Some("Failed") => bail!("Magnitude не смогла загрузить модель: {}", state.to_string().chars().take(300).collect::<String>()),
            _ => {}
        }
        ensure!(Instant::now() < until, late);
        wait(2).await;
    }
}

/// What Effort "Auto" means for this file. Magnitude thinks at "high" unless told otherwise: a model made to answer
/// without thinking is left so (a small one loops until its tokens run out), the others think briefly.
pub fn auto_effort(path: &Path) -> &'static str {
    if crate::gguf::read_traits(path).is_some_and(|t| t.thinking_opt_in) { "none" } else { "low" }
}

/// Makes a chat request one Magnitude accepts.
pub fn adapt(body: &mut Value, model: &str, auto_effort: &str) {
    // An unknown name is silently answered by another model, so the name is always ours.
    body["model"] = model.into();
    let Some(fields) = body.as_object_mut() else { return };
    for name in ["chat_id", "timings_per_token", "return_progress"] {
        fields.remove(name);
    }
    fields.retain(|_, value| !value.is_null());
    let effort = fields.remove("reasoning_effort").and_then(|v| match v.as_str()? {
        "none" | "minimal" => Some("none"),
        "low" => Some("low"),
        "medium" | "high" => Some("high"),
        "xhigh" | "max" => Some("xhigh"),
        _ => None,
    });
    // It refuses a request that carries both ways of setting the thinking, so only the effort is sent.
    let asked_quiet = fields.remove("chat_template_kwargs").is_some_and(|k| k["enable_thinking"] == false);
    let effort = effort.unwrap_or(if asked_quiet { "none" } else { auto_effort });
    fields.insert("reasoning_effort".into(), effort.into());
    if fields.get("max_tokens").and_then(Value::as_u64).is_some_and(|n| n > MAX_TOKENS) {
        fields.insert("max_tokens".into(), MAX_TOKENS.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_made_acceptable() {
        let mut body = json!({
            "model": "vetro-id", "messages": [], "chat_id": "c", "timings_per_token": true, "seed": null,
            "reasoning_effort": "medium", "chat_template_kwargs": { "enable_thinking": false }, "max_tokens": 30000,
        });
        adapt(&mut body, "local:x:1", "low");
        assert_eq!(body, json!({ "model": "local:x:1", "messages": [], "reasoning_effort": "high", "max_tokens": 8192 }));

        let mut auto = json!({ "messages": [] });
        adapt(&mut auto, "local:x:1", "none");
        assert_eq!(auto["reasoning_effort"], "none");

        let mut quiet = json!({ "messages": [], "chat_template_kwargs": { "enable_thinking": false } });
        adapt(&mut quiet, "local:x:1", "low");
        assert_eq!(quiet, json!({ "model": "local:x:1", "messages": [], "reasoning_effort": "none" }));
    }

    #[test]
    fn the_model_is_found_by_folder_and_then_by_size() {
        let entry = |id: &str, path: &str, bytes: u64| json!({ "modelId": id, "storageBytes": bytes, "origin": { "source": { "path": path } } });
        let folder = Path::new(r"D:\LLM\a");
        let one = json!({ "models": [entry("local:a:1", "d:/llm/a/", 10), entry("local:other:2", r"D:\LLM\b", 10)] });
        assert_eq!(select_model(&one, folder, &[10]).unwrap(), "local:a:1");
        // Alone in the folder, but not our file.
        assert!(select_model(&one, folder, &[999]).is_err());

        let two = json!({ "models": [entry("local:small:1", r"D:\LLM\a", 4_000), entry("local:big:2", r"D:\LLM\a", 9_900)] });
        assert_eq!(select_model(&two, folder, &[9_000, 9_900]).unwrap(), "local:big:2");
        assert!(select_model(&two, folder, &[6_000]).is_err());
        assert!(select_model(&two, folder, &[4_000, 9_900]).is_err());
        assert!(select_model(&json!({ "models": [] }), folder, &[1]).is_err());

        let dir = std::env::temp_dir().join(format!("vetro-weights-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mmproj-x.gguf"), [0u8; 7]).unwrap();
        std::fs::write(dir.join("mtp-x.gguf"), [0u8; 5]).unwrap();
        assert_eq!(weights(&dir, 100), [100, 107]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `VETRO_MAGNITUDE_TEST="<folder with the two release archives>|<model.gguf>"`, run with `--ignored`.
    #[tokio::test]
    #[ignore = "Unpacks the release archives and loads a real model on the GPU"]
    async fn magnitude_answers_for_a_local_model() {
        let given = std::env::var("VETRO_MAGNITUDE_TEST").expect("VETRO_MAGNITUDE_TEST");
        let (archives, file) = given.split_once('|').expect("archives|model");
        // A short name: the unpacked tree is deep, and Windows paths end at 260 characters.
        let engines = Path::new(archives).parent().unwrap().join("vmt");
        let home = Home::new(&engines);
        for (name, sha256, target) in [("cli-only", CLI_SHA256, home.cli_dir()), ("icn-base", ICN_SHA256, home.icn_dir())] {
            if target.exists() {
                continue;
            }
            let archive = Path::new(archives).join(format!("magnitude-{name}-windows-x64-msvc.tar.gz"));
            let bytes = std::fs::read(&archive).unwrap();
            assert_eq!(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes)), sha256);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            publish(&archive, &target).await.unwrap();
        }
        assert!(home.present());
        let size = std::fs::metadata(file).unwrap().len();
        let folder = Path::new(file).parent().unwrap();
        let client = Client::new();
        let mut child = spawn_server(&engines, folder, &engines.join("serve.log")).unwrap();
        super::super::guard::tie(&child);
        let started = Instant::now();
        let id = load(&client, &engines, &mut child, folder, size, CONTEXT).await.unwrap();
        println!("loaded {id} in {:?}", started.elapsed());
        let mut body = json!({
            "messages": [{ "role": "user", "content": "Ответь одним словом: столица Франции?" }],
            "reasoning_effort": "none", "max_tokens": 32, "stream": false,
        });
        adapt(&mut body, &id, auto_effort(Path::new(file)));
        let url = format!("http://127.0.0.1:{PORT}/inference/v1/chat/completions");
        let answer: Value = client.post(url).json(&body).send().await.unwrap().json().await.unwrap();
        println!("{answer}");
        assert!(answer["choices"][0]["message"]["content"].as_str().is_some_and(|t| t.contains("Париж")));
        child.kill().await.unwrap();
    }
}
