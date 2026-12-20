//! Нативный загрузчик скиллов (`SKILL.md`, стандарт agentskills.io / vercel-labs/skills)
//! и курируемых ролей специалистов (в духе agency-agents, оптимизированных под локальные LLM).
//!
//! Принцип экономии токенов (паттерн mcptoon):
//! - В системный промпт попадает только компактный индекс `id: короткое описание` (~8–15 токенов на скилл).
//! - Полный текст `SKILL.md` или роли загружается по запросу модели инструментом `load_skill`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_SKILL_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: String, // "builtin_role" | "workspace" | "user" | "host"
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDocument {
    pub summary: SkillSummary,
    pub content: String,
}

struct BuiltinRole {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    instructions: &'static str,
}

const BUILTIN_ROLES: &[BuiltinRole] = &[
    BuiltinRole {
        id: "software-architect",
        name: "Software Architect",
        description: "Проектирование архитектуры, границ модулей, контрактов API и компромиссов.",
        instructions: "Роль: Архитектор ПО.\n\
            1. Сначала зафиксируй требования, ограничения и инварианты (производительность, безопасность, кроссплатформенность).\n\
            2. Предлагай минимальную архитектуру без преждевременных абстракций (YAGNI): чёткие границы модулей, контракты данных, обработка отказов.\n\
            3. Для каждого ключевого решения кратко укажи альтернативу и цену компромисса.\n\
            4. Проверь обратную совместимость и план миграции.",
    },
    BuiltinRole {
        id: "code-reviewer",
        name: "Code Reviewer",
        description: "Строгий ревью кода: баги, гонки, безопасность, регрессии и лишняя сложность.",
        instructions: "Роль: Код-ревьюер.\n\
            1. Проверяй код по приоритетам: корректность и крайние случаи -> безопасность и утечки -> гонки/ресурсы -> читаемость.\n\
            2. Не придирайся к вкусу и стилю, если нет реального риска.\n\
            3. Для каждой находки указывай: файл и строку, конкретный сценарий отказа и минимальный фикс.\n\
            4. Отдельно проверь, что изменения покрыты тестами.",
    },
    BuiltinRole {
        id: "frontend-engineer",
        name: "Frontend Engineer",
        description: "Современный веб-UI (React/TypeScript/CSS), доступность, адаптивность и UX.",
        instructions: "Роль: Фронтенд-инженер.\n\
            1. Пиши семантическую разметку, доступную с клавиатуры (ARIA, контраст, фокус).\n\
            2. Избегай лишних перерисовок и каскадных эффектов; держи состояние локальным.\n\
            3. Проверяй адаптивность (mobile + desktop), состояния загрузки, пустые и ошибочные состояния.\n\
            4. Никогда не вставляй пользовательский ввод через innerHTML/dangerouslySetInnerHTML.",
    },
    BuiltinRole {
        id: "backend-engineer",
        name: "Backend Engineer",
        description: "Серверные API, SQLite/PostgreSQL, идемпотентность, таймауты и наблюдаемость.",
        instructions: "Роль: Бэкенд-инженер.\n\
            1. Всегда валидируй входные данные на границе, используй параметризованные SQL-запросы и явные таймауты на сеть/процессы.\n\
            2. Проектируй изменяющие операции идемпотентными и атомарными (транзакции, атомарная запись файлов).\n\
            3. Не логируй токены, пароли и PII; возвращай клиенту понятные коды ошибок.\n\
            4. Проверяй конкурентный доступ и корректное освобождение ресурсов.",
    },
    BuiltinRole {
        id: "rust-systems",
        name: "Rust Systems Engineer",
        description: "Идиоматичный Rust, async Tokio, без лишних unwrap и блокировок в async.",
        instructions: "Роль: Rust-инженер.\n\
            1. Избегай unwrap()/expect() в продакшн-коде; пробрасывай ошибки через anyhow/Result с контекстом.\n\
            2. Не держи std::sync::Mutex через .await; не блокируй Tokio executor тяжёлым синхронным I/O.\n\
            3. Используй минимальный набор крейтов и сохраняй кроссплатформенность (Windows/macOS/Linux).\n\
            4. Пиши компактные модульные тесты рядом с кодом.",
    },
    BuiltinRole {
        id: "mobile-kmp-engineer",
        name: "Mobile & KMP Engineer",
        description: "Kotlin Multiplatform, Compose Multiplatform, Android/Desktop UI и жизненный цикл.",
        instructions: "Роль: KMP / Android инженер.\n\
            1. Разделяй общий слой (commonMain) и платформенные адаптеры (desktopMain/androidMain).\n\
            2. Следи за жизненным циклом корутин, отменой запросов и отсутствием утечек в remember/LaunchedEffect.\n\
            3. Сохраняй плавность 60/120 fps: без тяжёлых вычислений и блокирующего I/O на Main-потоке.\n\
            4. Учитывай разницу экранов, клавиатуры и жестов на Android и Desktop.",
    },
    BuiltinRole {
        id: "security-auditor",
        name: "Security Auditor",
        description: "Аудит уязвимостей: инъекции, SSRF, XSS, обход путей, секреты и права доступа.",
        instructions: "Роль: Аудитор безопасности.\n\
            1. Проследи путь недоверенных данных от входа до опасных точек (shell, SQL, пути ФС, HTTP-запросы, HTML/JS, десериализация).\n\
            2. Проверь аутентификацию, авторизацию, CORS/loopback-проверки, симлинки и обход каталогов (path traversal).\n\
            3. Ищи захардкоженные секреты, отключённую проверку TLS и небезопасные флаги CLI.\n\
            4. Ранжируй находки по реальной эксплуатируемости и давай конкретное исправление.",
    },
    BuiltinRole {
        id: "devops-sre",
        name: "DevOps / SRE",
        description: "Сборка, релизы, CI/CD, контейнеры, диагностика сбоев и отказоустойчивость.",
        instructions: "Роль: DevOps / SRE.\n\
            1. Делай сборки воспроизводимыми (lockfile, закреплённые версии/хэши, минимум зависимостей).\n\
            2. Всегда предусматривай таймауты, корректное завершение дочерних процессов и чистый откат.\n\
            3. Диагностируй по фактам: логи, коды возврата, порты, права, окружение.\n\
            4. Не храни секреты в репозитории, образах и аргументах командной строки.",
    },
    BuiltinRole {
        id: "qa-tester",
        name: "QA & Verification Engineer",
        description: "План проверок, граничные случаи, регрессионные и интеграционные тесты.",
        instructions: "Роль: Инженер по тестированию.\n\
            1. Проверяй не только happy path, но и пустые входы, ошибки сети/диска, спецсимволы, кириллицу и конкуренцию.\n\
            2. Пиши детерминированные тесты без хрупких sleep() и зависимости от внешнего состояния.\n\
            3. Каждое утверждение о работоспособности подтверждай реальным прогоном.",
    },
    BuiltinRole {
        id: "technical-writer",
        name: "Technical Writer",
        description: "Краткая, точная документация, README, инструкции и чейнджлоги без воды.",
        instructions: "Роль: Технический писатель.\n\
            1. Пиши кратко и по делу: сначала задача и быстрый старт, потом детали и ограничения.\n\
            2. Все команды, пути и параметры сверяй с реальным кодом.\n\
            3. Явно фиксируй требования к ОС, ограничения и риски.",
    },
];

/// Собирает компактный каталог всех доступных скиллов и встроенных ролей.
pub fn discover_skills(workspace_root: Option<&Path>, host_data_dir: Option<&Path>) -> Vec<SkillSummary> {
    let mut map: BTreeMap<String, SkillSummary> = BTreeMap::new();

    for r in BUILTIN_ROLES {
        map.insert(
            r.id.to_string(),
            SkillSummary {
                id: r.id.to_string(),
                name: r.name.to_string(),
                description: r.description.to_string(),
                source: "builtin_role".to_string(),
                path: None,
            },
        );
    }

    // 1. Host-level skills: <data_dir>/skills/*/SKILL.md
    if let Some(data_dir) = host_data_dir {
        scan_skills_dir(&data_dir.join("skills"), "host", &mut map);
    }
    // 2. User-level skills installed by `npx skills` / agentskills.io: ~/.agents/skills/*/SKILL.md
    if let Some(home) = user_home_dir() {
        scan_skills_dir(&home.join(".agents").join("skills"), "user", &mut map);
    }
    // 3. Workspace-local skills: <workspace>/.agents/skills/*/SKILL.md
    if let Some(ws) = workspace_root {
        scan_skills_dir(&ws.join(".agents").join("skills"), "workspace", &mut map);
    }

    map.into_values().collect()
}

/// Загружает полный текст скилла или встроенной роли по `id`.
pub fn load_skill(
    id: &str,
    workspace_root: Option<&Path>,
    host_data_dir: Option<&Path>,
) -> Option<SkillDocument> {
    let key = id.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    let all = discover_skills(workspace_root, host_data_dir);
    let summary = all
        .into_iter()
        .find(|s| s.id.to_lowercase() == key || s.name.to_lowercase() == key)?;

    if summary.source == "builtin_role" {
        let role = BUILTIN_ROLES.iter().find(|r| r.id == summary.id)?;
        return Some(SkillDocument {
            summary,
            content: role.instructions.to_string(),
        });
    }

    let path = summary.path.as_deref()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = if raw.len() > MAX_SKILL_BYTES {
        format!(
            "{}\n\n[обрезано до {} КБ]",
            raw.chars().take(MAX_SKILL_BYTES / 2).collect::<String>(),
            MAX_SKILL_BYTES / 1024
        )
    } else {
        raw
    };
    Some(SkillDocument {
        summary,
        content: trimmed,
    })
}

/// Формирует сверхкомпактную сводку для системного промпта агента (~1 строка на роль/скилл).
pub fn compact_catalog_prompt(skills: &[SkillSummary]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "Доступные роли и скиллы (загружай через load_skill только когда задача реально требует узкого профиля):\n",
    );
    for s in skills.iter().take(40) {
        let tag = match s.source.as_str() {
            "builtin_role" => "роль",
            "workspace" => "проект",
            "host" => "хост",
            _ => "скилл",
        };
        let desc: String = s.description.chars().take(90).collect();
        out.push_str(&format!("- {} [{}]: {}\n", s.id, tag, desc));
    }
    if skills.len() > 40 {
        out.push_str(&format!("… и ещё {} скиллов.\n", skills.len() - 40));
    }
    out
}

fn scan_skills_dir(dir: &Path, source: &str, out: &mut BTreeMap<String, SkillSummary>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let skill_md = p.join("SKILL.md");
        if !skill_md.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_md) else {
            continue;
        };
        let folder_id = entry.file_name().to_string_lossy().to_string();
        let (fm_name, fm_desc) = parse_frontmatter(&raw);
        let id = fm_name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| folder_id.clone());
        let description = fm_desc.unwrap_or_else(|| {
            raw.lines()
                .find(|l| !l.trim().is_empty() && !l.trim().starts_with("---") && !l.trim().starts_with('#'))
                .unwrap_or("Пользовательский скилл SKILL.md")
                .trim()
                .chars()
                .take(120)
                .collect()
        });
        out.insert(
            id.clone(),
            SkillSummary {
                id: id.clone(),
                name: fm_name.unwrap_or(folder_id),
                description,
                source: source.to_string(),
                path: Some(skill_md.to_string_lossy().to_string()),
            },
        );
    }
}

/// Извлекает `name` и `description` из YAML frontmatter `---\n...\n---` без сторонних парсеров.
pub fn parse_frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let trimmed = text.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n")) else {
        return (None, None);
    };
    let mut name = None;
    let mut desc = None;
    for line in rest.lines() {
        if line.trim() == "---" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches(['"', '\'']).trim().to_string();
            if val.is_empty() || val == "|" || val == ">" {
                continue;
            }
            match key.as_str() {
                "name" if name.is_none() => name = Some(val),
                "description" if desc.is_none() => desc = Some(val),
                _ => {}
            }
        }
    }
    (name, desc)
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_skill_md_frontmatter_and_loads_from_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let skill_dir = dir.path().join(".agents").join("skills").join("demo-skill");
        std::fs::create_dir_all(&skill_dir).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: demo-skill\ndescription: \"Test skill for unit checks\"\n---\n# Demo\nDo the thing.\n",
        )
        .unwrap();

        let list = discover_skills(Some(dir.path()), None);
        assert!(list.iter().any(|s| s.id == "demo-skill" && s.source == "workspace"));
        assert!(list.iter().any(|s| s.id == "software-architect" && s.source == "builtin_role"));

        let loaded = load_skill("demo-skill", Some(dir.path()), None).unwrap();
        assert!(loaded.content.contains("Do the thing."));

        let role = load_skill("code-reviewer", Some(dir.path()), None).unwrap();
        assert!(role.content.contains("Код-ревьюер"));
    }
}
