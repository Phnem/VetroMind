//! Нативный модуль Graft — индексация и поиск по графу кода (`graft/` + CLI если установлен).
//! Включается обычным переключателем в Настройках, без тяжёлых зависимостей из коробки.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraftStatus {
    pub cli_available: bool,
    pub cli_path: Option<String>,
    pub repo_root: Option<String>,
    pub graft_dir_present: bool,
    pub card_count: usize,
    pub has_wiring_graph: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraftMatch {
    pub card_path: String,
    pub line_number: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraftQueryResult {
    pub query: String,
    pub mode: String, // "native_graph" | "graft_cli"
    pub matches: Vec<GraftMatch>,
}

pub fn detect_graft(repo_hint: Option<&Path>) -> GraftStatus {
    let cli_path = find_graft_cli();
    let repo_root = resolve_repo_root(repo_hint);
    let graft_dir = repo_root.as_ref().map(|r| r.join("graft"));
    let graft_dir_present = graft_dir.as_ref().is_some_and(|d| d.is_dir());
    let has_wiring_graph = graft_dir
        .as_ref()
        .is_some_and(|d| d.join(".graph").join("wiring.json").is_file());
    let card_count = graft_dir
        .as_ref()
        .map(|d| count_md_cards(d, 0))
        .unwrap_or(0);

    GraftStatus {
        cli_available: cli_path.is_some(),
        cli_path: cli_path.map(|p| p.to_string_lossy().to_string()),
        repo_root: repo_root.map(|r| r.to_string_lossy().to_string()),
        graft_dir_present,
        card_count,
        has_wiring_graph,
    }
}

/// Нативный поиск символов/файлов по карточкам `graft/**/*.md` и графу `wiring.json`.
pub fn query_graft(
    repo_hint: Option<&Path>,
    query: &str,
    limit: usize,
) -> Result<GraftQueryResult> {
    let q = query.trim();
    if q.is_empty() {
        bail!("Введите имя символа, файла или фразы для поиска в Graft");
    }
    let root = resolve_repo_root(repo_hint)
        .ok_or_else(|| anyhow::anyhow!("Каталог graft/ не найден. Укажите путь к проекту или выполните индексацию."))?;
    let graft_dir = root.join("graft");
    if !graft_dir.is_dir() {
        bail!("Папка graft/ отсутствует в {}", root.display());
    }

    let terms: Vec<String> = q
        .to_lowercase()
        .split_whitespace()
        .filter(|t| t.len() >= 2)
        .map(|s| s.to_string())
        .collect();
    let mut matches = Vec::new();
    let cap = limit.clamp(1, 30);

    scan_cards(&graft_dir, &graft_dir, &terms, cap, &mut matches);

    Ok(GraftQueryResult {
        query: q.to_string(),
        mode: "native_graph".into(),
        matches,
    })
}

/// Запускает `graft` CLI для обновления карты репозитория (если CLI установлен).
pub fn refresh_graft_cli(repo_hint: Option<&Path>) -> Result<String> {
    let cli = find_graft_cli().ok_or_else(|| {
        anyhow::anyhow!("CLI `graft` не найден в PATH. Нативное чтение существующей папки graft/ работает без него.")
    })?;
    let root = resolve_repo_root(repo_hint)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    let out = cmd.arg("sync").current_dir(&root).output()?;
    if !out.status.success() {
        bail!(
            "graft sync завершился с ошибкой: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn find_graft_cli() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "graft.exe" } else { "graft" };
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn resolve_repo_root(hint: Option<&Path>) -> Option<PathBuf> {
    if let Some(h) = hint {
        if h.join("graft").is_dir() {
            return Some(h.to_path_buf());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("graft").is_dir() {
            return Some(cwd);
        }
        if let Some(parent) = cwd.parent() {
            if parent.join("graft").is_dir() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

fn count_md_cards(dir: &Path, depth: usize) -> usize {
    if depth > 8 {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            count += count_md_cards(&p, depth + 1);
        } else if p.extension().and_then(|s| s.to_str()) == Some("md") {
            count += 1;
        }
    }
    count
}

fn scan_cards(
    base: &Path,
    dir: &Path,
    terms: &[String],
    cap: usize,
    out: &mut Vec<GraftMatch>,
) {
    if out.len() >= cap {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if out.len() >= cap {
            break;
        }
        let p = e.path();
        if p.is_dir() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            scan_cards(base, &p, terms, cap, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("md") {
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .to_string_lossy()
                .to_string();
            let rel_lower = rel.to_lowercase();
            for (idx, line) in text.lines().enumerate() {
                let low = line.to_lowercase();
                if terms
                    .iter()
                    .all(|t| low.contains(t.as_str()) || rel_lower.contains(t.as_str()))
                {
                    out.push(GraftMatch {
                        card_path: rel.clone(),
                        line_number: idx + 1,
                        excerpt: line.chars().take(240).collect(),
                    });
                    if out.len() >= cap {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_symbols_natively_in_graft_cards() {
        let dir = tempfile::tempdir().unwrap();
        let g = dir.path().join("graft").join("src");
        std::fs::create_dir_all(&g).unwrap();
        std::fs::write(
            g.join("cloud.md"),
            "# cloud.rs\n- `ColabController::start_session` `core-daemon/src/cloud/colab.rs:320`\n",
        )
        .unwrap();

        let status = detect_graft(Some(dir.path()));
        assert!(status.graft_dir_present);
        assert_eq!(status.card_count, 1);

        let res = query_graft(Some(dir.path()), "ColabController start_session", 10).unwrap();
        assert_eq!(res.matches.len(), 1);
        assert!(res.matches[0].excerpt.contains("colab.rs:320"));
    }
}
