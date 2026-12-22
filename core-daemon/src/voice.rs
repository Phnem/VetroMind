//! Голосовой контур (ASR + TTS) с рациональной ленивой установкой.
//! - Тяжёлые движки (Whisper / Piper) НЕ скачиваются из коробки — устанавливаются только по запросу.
//! - Для TTS из коробки доступен лёгкий системный синтезатор ОС (Windows SAPI / macOS say / Linux espeak),
//!   а после ленивой установки подключается локальный нейронный Piper TTS.
//! Диктовка использует отдельные локальные процессы и языковые пакеты.

pub mod dictation;
pub mod dictionary;
pub(crate) mod pack;

use anyhow::{bail, ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub asr_ready: bool,
    pub asr_engine: String, // "whisper_cpp" | "not_installed"
    pub tts_ready: bool,
    pub tts_engine: String, // "piper" | "os_native_tts" | "not_installed"
    pub uv_available: bool,
    pub lazy_install_dir: String,
    pub colab_t4_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeakResponse {
    pub engine: String,
    pub audio_wav_b64: Option<String>,
    pub spoken_locally: bool,
    pub duration_ms: u64,
}

pub fn voice_dir(engines_dir: &Path) -> PathBuf {
    engines_dir.join("voice")
}

pub fn detect_voice_status(engines_dir: &Path) -> VoiceStatus {
    let vdir = voice_dir(engines_dir);
    let asr_ready = pack::has_weights(&vdir);
    let asr_engine = if asr_ready { "whisper_cpp" } else { "not_installed" }.to_owned();

    let piper_bin = pack::piper(&vdir);
    let has_os_tts = cfg!(target_os = "windows")
        || cfg!(target_os = "macos")
        || find_binary("espeak-ng").is_some()
        || find_binary("espeak").is_some();

    let (tts_ready, tts_engine) = if piper_bin.is_some() {
        (true, "piper".to_string())
    } else if has_os_tts {
        (true, "os_native_tts".to_string())
    } else {
        (false, "not_installed".to_string())
    };

    VoiceStatus {
        asr_ready,
        asr_engine,
        tts_ready,
        tts_engine,
        uv_available: find_binary("uv").is_some(),
        lazy_install_dir: vdir.to_string_lossy().to_string(),
        colab_t4_hint: "Для быстрой транскрибации длинного аудио без загрузки локальной GPU можно использовать Google Colab T4 (экономичный профиль).".into(),
    }
}

/// Ленивая установка изолированного Python/uv окружения для Piper TTS (только по нажатию пользователя).
pub fn lazy_install_component(engines_dir: &Path, component: &str) -> Result<String> {
    let uv = find_binary("uv").ok_or_else(|| {
        anyhow::anyhow!("Инструмент `uv` не найден в PATH. Установите uv или бинарный piper вручную.")
    })?;
    let vdir = voice_dir(engines_dir);
    std::fs::create_dir_all(&vdir)?;
    let venv_dir = vdir.join("venv");

    if !venv_python_path(&vdir).is_file() {
        let mut cmd = Command::new(&uv);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let status = cmd.args(["venv", venv_dir.to_str().unwrap_or("venv")]).status()?;
        ensure!(status.success(), "Не удалось создать изолированное окружение uv для голосового модуля");
    }

    let pkg = match component {
        "tts" | "piper" => "piper-tts",
        other => bail!("Неизвестный голосовой компонент: {other}"),
    };

    let py = venv_python_path(&vdir);
    let mut cmd = Command::new(&uv);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    let out = cmd
        .args([
            "pip",
            "install",
            "--python",
            py.to_str().unwrap_or("python"),
            pkg,
        ])
        .output()?;
    if !out.status.success() {
        bail!(
            "Ошибка установки {pkg}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    std::fs::write(vdir.join(".piper-ready"), "1")?;

    Ok(format!("Компонент {pkg} установлен в изолированное окружение {}", venv_dir.display()))
}

/// Синтез речи (текст -> WAV base64 или системное воспроизведение) через Piper или нативный TTS ОС.
pub fn synthesize_speech(
    engines_dir: &Path,
    text: &str,
    play_locally: bool,
    lang: dictation::Lang,
) -> Result<SpeakResponse> {
    let clean = text.trim();
    ensure!(!clean.is_empty(), "Пустой текст для озвучивания");
    let capped = single_line(clean);
    let t0 = std::time::Instant::now();

    let vdir = voice_dir(engines_dir);
    let model = pack::voice_model(&vdir,lang);
    if let Some(piper) = pack::piper(&vdir).filter(|_| model.is_file()) {
        let work = tempfile::tempdir()?;
        let out_wav = work.path().join("reply.wav");
        let mut cmd = Command::new(piper);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let mut child = cmd
            .arg("--model").arg(&model)
            .arg("--output_file").arg(&out_wav)
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            writeln!(stdin, "{capped}")?;
        }
        let status = loop {
            if let Some(status) = child.try_wait()? { break status; }
            if t0.elapsed().as_secs() > 60 {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("Piper timeout")
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        if status.success() {
            let wav_bytes = std::fs::read(&out_wav)?;
            return Ok(SpeakResponse {
                engine: "piper".into(),
                audio_wav_b64: Some(STANDARD.encode(wav_bytes)),
                spoken_locally: false,
                duration_ms: t0.elapsed().as_millis() as u64,
            });
        }
    }

    // Системный TTS ОС из коробки (без тяжёлых установок)
    #[cfg(target_os = "windows")]
    {
        let work = tempfile::tempdir()?;
        let out_wav = work.path().join("reply.wav");
        let ps = if play_locally {
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak($env:VETRO_TTS_TEXT)"
        } else {
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile($env:VETRO_TTS_OUT); $s.Speak($env:VETRO_TTS_TEXT); $s.Dispose()"
        };
        let mut cmd = Command::new("powershell");
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let res = cmd
            .args(["-NoProfile", "-Command", ps])
            .env("VETRO_TTS_TEXT", &capped)
            .env("VETRO_TTS_OUT", &out_wav)
            .output()?;
        ensure!(
            res.status.success(),
            "Системный TTS Windows завершился с ошибкой: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let b64 = if play_locally {
            None
        } else {
            let bytes = std::fs::read(&out_wav).unwrap_or_default();
            (!bytes.is_empty()).then(|| STANDARD.encode(bytes))
        };
        return Ok(SpeakResponse {
            engine: "os_native_tts".into(),
            audio_wav_b64: b64,
            spoken_locally: play_locally,
            duration_ms: t0.elapsed().as_millis() as u64,
        });
    }

    #[cfg(target_os = "macos")]
    {
        let tmp = tempfile::tempdir()?;
        let wave = tmp.path().join("voice.wav");
        let mut cmd = Command::new("say");
        if !play_locally {cmd.arg("-o").arg(&wave).arg("--data-format=LEI16@22050");}
        let status = cmd.arg("--").arg(&capped).status()?;
        ensure!(status.success(), "macOS say завершился с ошибкой");
        return Ok(SpeakResponse {
            engine: "os_native_tts".into(),
            audio_wav_b64: if play_locally { None } else { Some(STANDARD.encode(std::fs::read(wave)?)) },
            spoken_locally: play_locally,
            duration_ms: t0.elapsed().as_millis() as u64,
        });
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = play_locally;
        if let Some(bin) = find_binary("espeak-ng").or_else(|| find_binary("espeak")) {
            let tmp = tempfile::tempdir()?;
            let wave = tmp.path().join("voice.wav");
            let mut cmd = Command::new(bin);
            if !play_locally { cmd.arg("-w").arg(&wave); }
            let status = cmd.arg("-v").arg(if lang==dictation::Lang::Ru {"ru"}else{"en"}).arg("--").arg(&capped).status()?;
            ensure!(status.success(), "espeak завершился с ошибкой");
            return Ok(SpeakResponse {
                engine: "os_native_tts".into(),
                audio_wav_b64: if play_locally { None } else { Some(STANDARD.encode(std::fs::read(wave)?)) },
                spoken_locally: play_locally,
                duration_ms: t0.elapsed().as_millis() as u64,
            });
        }
        bail!("Локальный TTS не найден. Установите Piper TTS через настройки голосового модуля.")
    }
}

/// Piper reads one utterance per line and appends a WAV header for each of them to the output file,
/// so a line break inside a reply would corrupt the audio. Two thousand characters is the cap.
fn single_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(2000)
        .collect()
}

fn venv_python_path(vdir: &Path) -> PathBuf {
    if cfg!(windows) {
        vdir.join("venv").join("Scripts").join("python.exe")
    } else {
        vdir.join("venv").join("bin").join("python")
    }
}

fn find_binary(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(&exe);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_text_is_one_bounded_line() {
        assert_eq!(single_line("Первая строка.\n\nВторая\r\n  строка. "), "Первая строка. Вторая строка.");
        assert_eq!(single_line(&"я ".repeat(3000)).chars().count(), 2000);
        assert!(!single_line("a\nb\tc").contains(['\n', '\t']));
    }

    #[test]
    fn voice_status_reports_lazy_install_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let status = detect_voice_status(dir.path());
        assert!(status.lazy_install_dir.contains("voice"));
        assert!(!status.colab_t4_hint.is_empty());
    }
}
