//! Голосовой контур (ASR + TTS) с рациональной ленивой установкой.
//! - Тяжёлые движки (Whisper / Piper) НЕ скачиваются из коробки — устанавливаются только по запросу.
//! - Для TTS из коробки доступен лёгкий системный синтезатор ОС (Windows SAPI / macOS say / Linux espeak),
//!   а после ленивой установки подключается локальный нейронный Piper TTS.
//! - Для ASR поддерживается локальный `whisper-cli` / изолированный `uv` (`faster-whisper`) либо
//!   умная рекомендация Google Colab T4 для быстрой транскрибации.

use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub asr_ready: bool,
    pub asr_engine: String, // "whisper_cpp" | "faster_whisper_uv" | "not_installed"
    pub tts_ready: bool,
    pub tts_engine: String, // "piper" | "os_native_tts" | "not_installed"
    pub uv_available: bool,
    pub lazy_install_dir: String,
    pub colab_t4_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscribeResponse {
    pub text: String,
    pub engine: String,
    pub language: String,
    pub duration_ms: u64,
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
    let whisper_bin = find_binary("whisper-cli").or_else(|| find_binary("whisper"));
    let uv_venv_python = venv_python_path(&vdir);
    let has_uv_whisper = uv_venv_python.is_file() && vdir.join(".whisper-ready").is_file();

    let (asr_ready, asr_engine) = if whisper_bin.is_some() {
        (true, "whisper_cpp".to_string())
    } else if has_uv_whisper {
        (true, "faster_whisper_uv".to_string())
    } else {
        (false, "not_installed".to_string())
    };

    let piper_bin = find_binary("piper").or_else(|| {
        let p = vdir.join(if cfg!(windows) { "piper.exe" } else { "piper" });
        p.is_file().then_some(p)
    });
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

/// Ленивая установка изолированного Python/uv окружения для Whisper ASR / Piper TTS (только по нажатию пользователя).
pub fn lazy_install_component(engines_dir: &Path, component: &str) -> Result<String> {
    let uv = find_binary("uv").ok_or_else(|| {
        anyhow::anyhow!("Инструмент `uv` не найден в PATH. Установите uv или бинарный whisper-cli/piper вручную.")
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
        "asr" | "whisper" => "faster-whisper",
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

    if pkg == "faster-whisper" {
        let mut fetch = Command::new(&py);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut fetch, 0x08000000);
        let result = fetch.args(["-c", "from faster_whisper.utils import download_model; download_model('small')"]).output()?;
        ensure!(result.status.success(), "Не удалось скачать веса Whisper small: {}", String::from_utf8_lossy(&result.stderr));
        std::fs::write(vdir.join(".whisper-ready"), "1")?;
    } else {
        std::fs::write(vdir.join(".piper-ready"), "1")?;
    }

    Ok(format!("Компонент {pkg} установлен в изолированное окружение {}", venv_dir.display()))
}

/// Распознавание речи (WAV base64 -> текст) через установленный локальный ASR.
pub fn transcribe_wav_b64(
    engines_dir: &Path,
    audio_b64: &str,
    language: Option<&str>,
) -> Result<TranscribeResponse> {
    let t0 = std::time::Instant::now();
    let wav_bytes = STANDARD
        .decode(audio_b64.trim())
        .context("Некорректные base64 аудиоданные")?;
    ensure!(
        !wav_bytes.is_empty() && wav_bytes.len() <= 25 * 1024 * 1024,
        "Размер аудио должен быть от 1 байта до 25 МБ"
    );

    let tmp = tempfile::Builder::new().suffix(".wav").tempfile()?;
    std::fs::write(tmp.path(), &wav_bytes)?;
    let lang = language.filter(|s| !s.trim().is_empty()).unwrap_or("auto");

    if let Some(whisper_bin) = find_binary("whisper-cli").or_else(|| find_binary("whisper")) {
        let mut cmd = Command::new(whisper_bin);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        cmd.args(["-f", tmp.path().to_str().unwrap_or(""), "-nt"]);
        if lang != "auto" {
            cmd.args(["-l", lang]);
        }
        let out = cmd.output()?;
        ensure!(
            out.status.success(),
            "whisper-cli завершился с ошибкой: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        return Ok(TranscribeResponse {
            text: String::from_utf8_lossy(&out.stdout).trim().to_string(),
            engine: "whisper_cpp".into(),
            language: lang.into(),
            duration_ms: t0.elapsed().as_millis() as u64,
        });
    }

    let vdir = voice_dir(engines_dir);
    let py = venv_python_path(&vdir);
    if py.is_file() && vdir.join(".whisper-ready").is_file() {
        let script = r#"
import sys
from faster_whisper import WhisperModel
wav_path, lang = sys.argv[1], sys.argv[2]
model = WhisperModel("small", device="cpu", compute_type="int8")
segs, info = model.transcribe(wav_path, language=None if lang == "auto" else lang)
print(" ".join(s.text.strip() for s in segs))
"#;
        let mut cmd = Command::new(py);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let out = cmd
            .args(["-c", script, tmp.path().to_str().unwrap_or(""), lang])
            .output()?;
        ensure!(
            out.status.success(),
            "faster-whisper завершился с ошибкой: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        return Ok(TranscribeResponse {
            text: String::from_utf8_lossy(&out.stdout).trim().to_string(),
            engine: "faster_whisper_uv".into(),
            language: lang.into(),
            duration_ms: t0.elapsed().as_millis() as u64,
        });
    }

    bail!("ASR-движок (Whisper) ещё не установлен. Включите «Голосовой контур» и нажмите «Установить ASR» в Настройках.")
}

/// Синтез речи (текст -> WAV base64 или системное воспроизведение) через Piper или нативный TTS ОС.
pub fn synthesize_speech(
    engines_dir: &Path,
    text: &str,
    play_locally: bool,
) -> Result<SpeakResponse> {
    let clean = text.trim();
    ensure!(!clean.is_empty(), "Пустой текст для озвучивания");
    let capped: String = clean.chars().take(2000).collect();
    let t0 = std::time::Instant::now();

    let vdir = voice_dir(engines_dir);
    if let Some(piper) = find_binary("piper").or_else(|| {
        let p = vdir.join(if cfg!(windows) { "piper.exe" } else { "piper" });
        p.is_file().then_some(p)
    }) {
        let out_wav = tempfile::Builder::new().suffix(".wav").tempfile()?;
        let mut cmd = Command::new(piper);
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
        let mut child = cmd
            .args(["--output_file", out_wav.path().to_str().unwrap_or("")])
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(capped.as_bytes());
        }
        let status = child.wait()?;
        if status.success() {
            let wav_bytes = std::fs::read(out_wav.path())?;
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
        let out_wav = tempfile::Builder::new().suffix(".wav").tempfile()?;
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
            .env("VETRO_TTS_OUT", out_wav.path())
            .output()?;
        ensure!(
            res.status.success(),
            "Системный TTS Windows завершился с ошибкой: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let b64 = if play_locally {
            None
        } else {
            let bytes = std::fs::read(out_wav.path()).unwrap_or_default();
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
        let status = Command::new("say").arg(&capped).status()?;
        ensure!(status.success(), "macOS say завершился с ошибкой");
        return Ok(SpeakResponse {
            engine: "os_native_tts".into(),
            audio_wav_b64: None,
            spoken_locally: true,
            duration_ms: t0.elapsed().as_millis() as u64,
        });
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = play_locally;
        if let Some(bin) = find_binary("espeak-ng").or_else(|| find_binary("espeak")) {
            let status = Command::new(bin).arg(&capped).status()?;
            ensure!(status.success(), "espeak завершился с ошибкой");
            return Ok(SpeakResponse {
                engine: "os_native_tts".into(),
                audio_wav_b64: None,
                spoken_locally: true,
                duration_ms: t0.elapsed().as_millis() as u64,
            });
        }
        bail!("Локальный TTS не найден. Установите Piper TTS через настройки голосового модуля.")
    }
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
    fn voice_status_reports_lazy_install_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let status = detect_voice_status(dir.path());
        assert!(status.lazy_install_dir.contains("voice"));
        assert!(!status.colab_t4_hint.is_empty());
    }
}
