//! Tools of the agent and the folder they work in. Every chat owns one folder; file tools cannot leave it.
//! A command could, so commands and deletions always wait for the user's decision on a card, and so does a
//! change to a file that was there before this run.

use super::Worker;
use crate::api::AppState;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_FILE: usize = 2 * 1024 * 1024;
const MAX_LISTED: usize = 400;
const SKIP: [&str; 8] = ["node_modules", ".git", "target", "dist", "build", "__pycache__", ".venv", ".gradle"];

#[derive(Debug, Clone, Serialize)]
pub struct FileInfo {
    pub path: String,
    pub size: u64,
    pub mime: String,
    #[serde(skip)]
    pub modified: u128,
}

pub struct Workspace {
    pub root: PathBuf,
    pub(super) project: bool,
    /// Files whose further edits the user accepted for the rest of this run.
    trusted: Mutex<HashSet<String>>,
}

pub fn valid_space(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Workspace {
    pub fn open(data_dir: &Path, chat_id: &str) -> Self {
        let id = if valid_space(chat_id) { chat_id } else { "invalid" };
        Self { root: data_dir.join("workspaces").join(id), project: false, trusted: Mutex::default() }
    }

    pub fn for_chat(st: &AppState, id: &str) -> anyhow::Result<Self> {
        let project = st.db.with_conn(|conn| {
            conn.query_row("SELECT (SELECT project_id FROM chats WHERE id=?1)", [id], |r| r.get::<_,Option<String>>(0))
                .map_err(Into::into)
        })?;
        Self::for_project(st, id, project.as_deref())
    }

    pub fn for_project(st: &AppState, id: &str, project: Option<&str>) -> anyhow::Result<Self> {
        match project {
            Some(key) => Ok(Self { root: crate::projects::root(&st.db, key)?, project: true, trusted: Mutex::default() }),
            None => Ok(Self::open(&st.paths.data_dir, id)),
        }
    }

    fn available(&self) -> bool {
        !self.project || self.root.canonicalize().is_ok_and(|p| p == self.root && p.is_dir())
    }

    /// Maps a path written by the model to a place inside the folder, or refuses it.
    pub fn resolve(&self, raw: &str) -> Result<(PathBuf, String), String> {
        let refuse = || format!("Путь «{raw}» вне рабочей папки. Пиши путь относительно неё.");
        let mut text = raw.trim().trim_matches(['"', '`']).replace('\\', "/");
        let root = self.root.to_string_lossy().replace('\\', "/");
        if let Some(inner) = text.strip_prefix(&root) {
            text = inner.trim_start_matches('/').to_string();
        }
        if text.contains(':') || text.contains('\0') {
            return Err(refuse());
        }
        let mut clean = PathBuf::new();
        for part in Path::new(&text).components() {
            match part {
                Component::CurDir => {}
                // Writing hooks or config there would run code the next time anyone uses git.
                Component::Normal(p) if crate::workspaces::store::is_unsafe_component(&p.to_string_lossy()) => {
                    return Err("Доступ к .git запрещён".into())
                }
                Component::Normal(p) => clean.push(p),
                _ => return Err(refuse()),
            }
        }
        if !self.available() { return Err("Папка проекта недоступна".into()); }
        let full = self.root.join(&clean);
        // A link inside the folder must not lead out of it.
        let existing = full.ancestors().find(|p| p.symlink_metadata().is_ok());
        if let (Some(existing), Ok(root)) = (existing, self.root.canonicalize()) {
            let inside = |p: PathBuf| {
                p.strip_prefix(&root).is_ok_and(|rel| {
                    !rel.components().any(|c| crate::workspaces::store::is_unsafe_component(&c.as_os_str().to_string_lossy()))
                })
            };
            if existing.starts_with(&self.root) && !existing.canonicalize().is_ok_and(inside) {
                return Err(refuse());
            }
        }
        Ok((full, clean.to_string_lossy().replace('\\', "/")))
    }

    fn file(&self, raw: &str) -> Result<(PathBuf, String), String> {
        let (full, rel) = self.resolve(raw)?;
        if rel.is_empty() {
            return Err("Укажи путь к файлу в поле path".into());
        }
        Ok((full, rel))
    }

    pub fn listing(&self) -> Vec<FileInfo> {
        self.listing_from(&self.root)
    }

    fn listing_from(&self, start: &Path) -> Vec<FileInfo> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<FileInfo>) {
            let Ok(read) = std::fs::read_dir(dir) else { return };
            let mut entries: Vec<_> = read.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                if out.len() >= MAX_LISTED { return }
                let Ok(kind) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if kind.is_dir() {
                    if !SKIP.contains(&name.as_str()) { walk(&e.path(), root, out) }
                } else if kind.is_file() {
                    let Ok(meta) = e.metadata() else { continue };
                    let Ok(rel) = e.path().strip_prefix(root).map(|p| p.to_string_lossy().replace('\\', "/")) else { continue };
                    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                    out.push(FileInfo { mime: mime_of(&rel).into(), path: rel, size: meta.len(), modified });
                }
            }
        }
        let mut out = Vec::new();
        if self.available() { walk(start, &self.root, &mut out); }
        out
    }

    /// Files that really appeared or changed on disk since `before`, whatever the model claims it did.
    pub fn changed(&self, before: &std::collections::HashMap<String, (u64, u128)>) -> Vec<FileInfo> {
        self.listing().into_iter().filter(|f| before.get(&f.path) != Some(&(f.size, f.modified))).take(60).collect()
    }

    pub fn drop_if_empty(&self) {
        // Removes only an empty directory.
        if !self.project { let _ = std::fs::remove_dir(&self.root); }
    }
}

pub fn mime_of(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "csv" => "text/csv; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "txt" | "log" | "py" | "rs" | "kt" | "java" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "cs" | "go" | "rb" | "php"
        | "sh" | "ps1" | "bat" | "sql" | "toml" | "yaml" | "yml" | "xml" | "ini" | "gradle" | "kts" | "swift" | "lua" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Attachments above this are read by the agent only, never copied into a message.
const MAX_INLINE_ATTACHMENT: u64 = 8 * 1024 * 1024;

/// A message too big for the model would stay in the history and break every later turn of the chat. With a
/// workspace the whole text goes into a file and the model gets its ends; without one it gets only the ends.
pub fn fit_message(space: Option<&Workspace>, text: String, ctx: u32) -> String {
    let tokens = super::context::tokens_of(&Value::String(text.clone()));
    let room = (ctx as usize * 2 / 5).max(1500);
    if tokens <= room {
        return text;
    }
    let chars = text.chars().count();
    let parked = space.and_then(|space| {
        let rel = format!("uploads/long-message-{}.txt", &trust_sha256(text.as_bytes())[..12]);
        let (target, _) = space.resolve(&rel).ok()?;
        let saved = target.is_file()
            || std::fs::create_dir_all(target.parent()?).is_ok() && std::fs::write(&target, &text).is_ok();
        saved.then_some(rel)
    });
    let note = match parked {
        Some(rel) => format!("[Сообщение слишком большое ({chars} символов) и целиком сохранено в {rel}. Ниже только его начало и конец. Нужное ищи через search_files, читай через context_map и peek.]"),
        None => format!("[Сообщение слишком большое ({chars} символов), ниже только его начало и конец. Середину ты не видишь: скажи об этом пользователю. В режиме агента такой файл читается целиком.]"),
    };
    format!("{note}\n{}", super::context::clip(&text, chars * room / tokens))
}

/// Without tools the model cannot open files, so the text of an attachment travels inside the message.
pub fn inline_files(text: &str, ctx: u32) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("⟦media:") {
        let Some(end) = rest[start..].find('⟧').map(|i| start + i + '⟧'.len_utf8()) else { break };
        let marker = &rest[start..end];
        out.push_str(&rest[..start]);
        let id = marker.trim_start_matches("⟦media:").split('|').next().unwrap_or_default();
        let body = crate::media::read_meta(id)
            .filter(|meta| !meta.mime.starts_with("image/") && meta.size <= MAX_INLINE_ATTACHMENT)
            .and_then(|meta| {
                let bytes = std::fs::read(crate::media::data_path(id).ok()?).ok()?;
                let body = String::from_utf8(bytes).ok().filter(|body| !body.contains('\0'))?;
                // A marker written inside the file is its text, not another attachment.
                let body = hide_secrets(&body).replace("⟦media:", "[media:");
                Some(format!("\n[{}]\n{}\n", crate::media::sanitize_name(&meta.name), fit_message(None, body, ctx * 3 / 4)))
            });
        out.push_str(body.as_deref().unwrap_or(marker));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Attachments that are not pictures become files the agent can open; pictures stay markers and are inlined later.
pub fn materialize(space: &Workspace, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("⟦media:") {
        let Some(end) = rest[start..].find('⟧').map(|i| start + i + '⟧'.len_utf8()) else { break };
        let marker = &rest[start..end];
        out.push_str(&rest[..start]);
        let id = marker.trim_start_matches("⟦media:").split('|').next().unwrap_or_default();
        match crate::media::read_meta(id) {
            Some(meta) if !meta.mime.starts_with("image/") => {
                let name = crate::media::sanitize_name(&meta.name);
                let rel = if space.project { format!("uploads/{id}/{name}") } else { format!("uploads/{name}") };
                let copied = space.resolve(&rel).is_ok_and(|(target,_)| {
                    target.is_file() || std::fs::create_dir_all(target.parent().unwrap()).is_ok()
                        && crate::media::data_path(id).is_ok_and(|from| std::fs::copy(from, &target).is_ok())
                });
                let large = if meta.size > 64 * 1024 { ". Файл большой: ищи в нём через search_files и читай частями через context_map и peek" } else { "" };
                out.push_str(&if copied { format!("[приложен файл {rel}, {} КБ{large}]", meta.size.div_ceil(1024)) } else { format!("[вложение {name} недоступно]") });
            }
            _ => out.push_str(marker),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Default)]
pub struct ToolOut {
    pub text: String,
    pub status: &'static str,
    pub title: Option<String>,
    pub path: Option<String>,
    pub diff: Option<String>,
    pub detail: String,
}

impl ToolOut {
    pub fn fail(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { detail: super::context::clip(&text, 400), text: format!("Ошибка: {text}"), status: "fail", ..Default::default() }
    }

    pub(super) fn ok(title: String, text: String) -> Self {
        Self { text, status: "ok", title: Some(title), ..Default::default() }
    }

    pub(super) fn refused(title: String, answer: &Value) -> Self {
        let comment = answer["comment"].as_str().map(str::trim).filter(|c| !c.is_empty());
        Self {
            text: format!("Пользователь отклонил это действие.{} Не повторяй его: выбери другой путь или заверши работу.", comment.map(|c| format!(" Комментарий: {c}.")).unwrap_or_default()),
            status: "skip",
            title: Some(title),
            detail: comment.map(|c| format!("Комментарий: {c}")).unwrap_or_default(),
            ..Default::default()
        }
    }
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({ "type": "function", "function": { "name": name, "description": description,
        "parameters": { "type": "object", "properties": properties, "required": required } } })
}

pub fn definitions(st: &AppState, agent: bool, external: bool) -> Vec<Value> {
    if !agent {
        return vec![];
    }
    let path = json!({ "type": "string", "description": "Путь относительно рабочей папки" });
    let mut out = vec![
        tool("list_files", "Показать файлы рабочей папки.", json!({ "path": path }), &[]),
        tool("read_file", "Прочитать текстовый файл целиком или по строкам.", json!({ "path": path, "start_line": { "type": "integer" }, "end_line": { "type": "integer" } }), &["path"]),
        tool("write_file", "Создать файл или полностью заменить его содержимое.", json!({ "path": path, "content": { "type": "string", "description": "Полное содержимое файла" } }), &["path", "content"]),
        tool("edit_file", "Заменить фрагмент файла. old_text должен встречаться ровно один раз.", json!({ "path": path, "old_text": { "type": "string" }, "new_text": { "type": "string" } }), &["path", "old_text", "new_text"]),
        tool("file_map", "Получить карту файлов проекта с короткими ID (f1..fN), ревизиями (r-...) и числом строк для splice_edit.", json!({}), &[]),
        tool("context_map", "Построить компактную локальную карту крупного файла (код: символы/сигнатуры, лог: группы ошибок, PDF: страницы/таблицы/сканы) с ID и ревизией для точечного чтения через peek.", json!({
            "path": path
        }), &["path"]),
        tool("peek", "Точечно прочитать фрагмент файла по ID и ревизии из context_map (например id='log1@r-...', range={lines:[215,245]} или {symbol:'sym:2'} или {group:'err:1',occurrence:0} или {page:2}).", json!({
            "id": { "type": "string", "description": "source_id или source_id@revision из context_map" },
            "range": { "type": "object", "description": "{lines:[a,b]}, {bytes:[a,b]}, {symbol:'sym:1'}, {group:'err:1',occurrence:0}, {page:1}" }
        }), &["id"]),
        tool("run_mini_app", "Запустить опубликованное локальное мини-приложение проекта без расхода LLM-токенов.", json!({
            "app_id": { "type": "string", "description": "Идентификатор мини-приложения из каталога проекта" },
            "input_text": { "type": "string", "description": "Входной текст для разбора" }
        }), &["app_id", "input_text"]),
        tool("splice_edit", "Собрать или отредактировать длинный файл из ссылок на исходные строки/байты без перепечатки: parts=[{\"ref\":\"f1\",\"lines\":[1,88]},{\"text\":\"новая строка\\n\"},{\"ref\":\"f1\",\"lines\":[90,120]}]. Принимает ID и ревизии из file_map (f1) и context_map (code1, code1@r-...). Сохраняет CRLF, BOM и UTF-8.", json!({
            "target": { "type": "string", "description": "ID файла из file_map/context_map (f1, code1@r-...) или относительный путь" },
            "revision": { "type": "string", "description": "Ожидаемая ревизия цели (r-...) для защиты от конфликтов" },
            "source_revisions": { "type": "object", "description": "Необязательные ревизии источников {\"f2\":\"r-...\"}" },
            "allow_duplicate_ranges": { "type": "boolean", "description": "Разрешить повторную вставку одного диапазона (например при сборке отчёта)" },
            "parts": { "type": "array", "description": "Массив частей: {\"ref\":\"f1\",\"lines\":[1,10]}, {\"ref\":\"f1\",\"bytes\":[0,128]}, {\"text\":\"...\"} или строка <<REF path:1-10>>" }
        }), &["target", "parts"]),
        tool("search_files", "Найти строку во всех файлах рабочей папки.", json!({ "query": { "type": "string" } }), &["query"]),
        tool("delete_file", "Удалить файл. Пользователь подтвердит в карточке.", json!({ "path": path, "reason": { "type": "string" } }), &["path"]),
        tool("run_command", "Выполнить команду в рабочей папке. Пользователь подтвердит в карточке. Не запускай серверы и программы, которые не завершаются сами.", json!({ "command": { "type": "string" }, "reason": { "type": "string", "description": "Зачем нужна команда, одной фразой" }, "timeout_seconds": { "type": "integer" } }), &["command", "reason"]),
        tool("ask_user", "Показать карточку с вопросами и дождаться ответа. Все вопросы задавай одним вызовом.", json!({
            "title": { "type": "string" },
            "questions": { "type": "array", "items": { "type": "object", "properties": {
                "question": { "type": "string" },
                "type": { "type": "string", "enum": ["single", "multiple", "slider", "text"] },
                "options": { "type": "array", "items": { "type": "string" }, "description": "Варианты для single и multiple" },
                "min": { "type": "number" }, "max": { "type": "number" }, "step": { "type": "number" }, "unit": { "type": "string" }
            }, "required": ["question", "type"] } }
        }), &["title", "questions"]),
        tool("load_skill", "Загрузить полные инструкции роли специалиста или скилла SKILL.md по его id.", json!({
            "id": { "type": "string", "description": "Идентификатор роли или скилла из списка в системном промпте" }
        }), &["id"]),
        tool("timer_set", "Поставить отложенную задачу (таймер) в этом чате. Хост сохранит срок, чат, ветку, задачу и разрешения, и при срабатывании запустит задачу один раз через очередь с проверкой бюджета.", json!({
            "task": { "type": "string", "description": "Что нужно сделать при срабатывании таймера" },
            "delay_seconds": { "type": "integer", "description": "Через сколько секунд выполнить (либо укажите due_at)" },
            "due_at": { "type": "string", "description": "Точное время в RFC 3339, например 2026-12-21T18:00:00+03:00" },
            "timezone": { "type": "string", "description": "Часовой пояс, например UTC, +03:00, Europe/Moscow" },
            "agent": { "type": "boolean", "description": "Разрешить инструменты агента при запуске" },
            "allow_network": { "type": "boolean", "description": "Разрешить при запуске веб, MCP и команды. Без этого доступны только файлы проекта" }
        }), &["task"]),
        tool("timer_list", "Показать запланированные и просроченные таймеры.", json!({
            "chat_only": { "type": "boolean", "description": "Только таймеры текущего чата (по умолчанию true)" },
            "status": { "type": "string", "description": "Фильтр статуса: pending, overdue, queued, cancelled, blocked_budget" }
        }), &[]),
        tool("timer_cancel", "Отменить запланированный или просроченный таймер по его id.", json!({
            "timer_id": { "type": "string", "description": "Идентификатор таймера" }
        }), &["timer_id"]),
    ];
    let settings = st.db.load_settings().unwrap_or_default();
    if external || settings.module_web_search_enabled {
        out.push(tool("find_skills", "Поиск на skills.sh по публичным ключевым словам. Не передавай в запросе личные данные, файлы и ключи.", json!({"query":{"type":"string"}}), &["query"]));
        out.push(tool("install_skill", "Скачать SKILL.md из результата find_skills в проект после подтверждения пользователем.",json!({"id":{"type":"string"}}), &["id"]));
    }
    if settings.module_web_search_enabled {
        out.push(tool("web_search", "Найти страницы в интернете.", json!({ "query": { "type": "string" } }), &["query"]));
        out.push(tool("web_fetch", "Прочитать страницу по адресу.", json!({ "url": { "type": "string" } }), &["url"]));
    }
    let makes = crate::generation::available(st);
    if !makes.is_empty() {
        out.push(tool(
            "generate_media",
            "Создать фото или видео локальной моделью. В чате сразу появится карточка с прогрессом, а готовый файл покажется на её месте: не вставляй ссылку и не описывай результат подробно. Описание пиши по-английски: объект, действие, свет, стиль, камера. Генерация идёт минуты, вызывай её один раз на каждую картинку.",
            json!({
                "kind": { "type": "string", "enum": makes, "description": "image — фото, video — видео" },
                "prompt": { "type": "string", "description": "Подробное описание результата" },
                "negative": { "type": "string", "description": "Чего не должно быть. Необязательно" },
                "aspect": { "type": "string", "description": "Соотношение сторон: 1:1, 16:9, 9:16, 3:4. По умолчанию 1:1 для фото и 16:9 для видео" },
                "seconds": { "type": "number", "description": "Длина видео в секундах" },
                "seed": { "type": "integer", "description": "Число для повторяемости: тот же seed и описание дают ту же картинку" },
                "model": { "type": "string", "description": "Название или id модели. Не указывай, если пользователь не просил конкретную" }
            }),
            &["kind", "prompt"],
        ));
    }
    let tools_dir = st.paths.data_dir.join("tools");
    if crate::tool_binaries::resolve_managed_or_path("agent-browser", Some(&tools_dir)).is_some() {
        out.push(tool(
            "browser",
            "Быстрый браузер (agent-browser) с Accessibility-ссылками @e1. Используй: open -> snapshot -> click/fill/read -> close.",
            json!({
                "action": { "type": "string", "enum": ["open", "snapshot", "read", "click", "fill", "type", "press", "get_title", "get_url", "screenshot", "close"] },
                "url": { "type": "string", "description": "URL (http/https) для open" },
                "target": { "type": "string", "description": "Ссылка @e1 или селектор для click/fill/type" },
                "text": { "type": "string", "description": "Текст для fill/type или клавиша для press (например Enter)" },
                "path": { "type": "string", "description": "Относительный путь PNG в рабочей папке для screenshot" }
            }),
            &["action"],
        ));
    }
    if settings.module_mcp_enabled {
        let has_enabled = st
            .db
            .with_conn(crate::mcp::list_servers)
            .unwrap_or_default()
            .iter()
            .any(|s| s.enabled);
        if has_enabled {
            out.push(tool("load_tool", "Найти инструмент или получить схему по имени server_id/tool_name без выполнения.",
                json!({"name":{"type":"string"}}), &["name"]));
            out.push(tool(
                "mcp_list",
                "Кэш MCP. Укажи server_id для загрузки каталога конкретного сервера.",
                json!({ "server_id": { "type": "string", "description": "Необязательно: фильтр по id сервера" } }),
                &[],
            ));
            out.push(tool(
                "mcp_inspect",
                "Получить полную JSON-схему и описание одного конкретного MCP-инструмента перед вызовом.",
                json!({
                    "server_id": { "type": "string" },
                    "tool_name": { "type": "string" }
                }),
                &["server_id", "tool_name"],
            ));
            out.push(tool(
                "mcp_call",
                "Вызвать инструмент MCP-сервера. Опасные операции автоматически запросят подтверждение в карточке.",
                json!({
                    "server_id": { "type": "string" },
                    "tool_name": { "type": "string" },
                    "arguments": { "type": "object", "description": "Аргументы по схеме из load_tool" }
                }),
                &["server_id", "tool_name"],
            ));
        }
    }
    out
}

pub fn kind_of(name: &str) -> &'static str {
    match name {
        "read_file" | "file_map" | "context_map" | "peek" => "read",
        "list_files" => "list",
        "search_files" => "search",
        "write_file" => "write",
        "edit_file" | "splice_edit" => "edit",
        "delete_file" => "delete",
        "run_command" => "command",
        "ask_user" => "ask",
        "forget" => "forget",
        "web_search" | "web_fetch" | "browser" => "web",
        "find_skills" => "web",
        "install_skill" | "run_mini_app" => "tool",
        "load_skill" => "read",
        "load_tool" | "mcp_list" | "mcp_inspect" | "mcp_call" => "tool",
        _ => "tool",
    }
}

/// Reads one string field out of JSON that may still be arriving.
fn partial_str(args: &str, key: &str) -> Option<String> {
    let at = args.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = args[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push(' '),
                Some(c) => out.push(c),
                None => break,
            },
            c => out.push(c),
        }
        if out.len() > 160 { break }
    }
    Some(out)
}

fn size_text(bytes: usize) -> String {
    // Decimal units, as on the file card.
    if bytes < 1000 { format!("{bytes} Б") } else { format!("{:.1} КБ", bytes as f64 / 1000.0).replace('.', ",") }
}

pub fn live_title(name: &str, args: &str) -> String {
    let path = partial_str(args, "path").unwrap_or_default();
    match name {
        "write_file" if args.len() > 200 => format!("Пишу {path} · {}", size_text(args.len())),
        "write_file" => format!("Пишу {path}"),
        "edit_file" => format!("Правлю {path}"),
        "splice_edit" => format!("Собираю {}", partial_str(args, "target").unwrap_or(path)),
        "read_file" => format!("Читаю {path}"),
        "file_map" => "Карта файлов проекта".into(),
        "context_map" => format!("Индекс контекста {path}"),
        "peek" => format!("Читаю фрагмент {}", partial_str(args, "id").unwrap_or_default()),
        "run_mini_app" => format!("Мини-приложение {}", partial_str(args, "app_id").unwrap_or_default()),
        "delete_file" => format!("Удаление {path}"),
        "list_files" => "Смотрю файлы".into(),
        "search_files" => format!("Ищу «{}»", partial_str(args, "query").unwrap_or_default()),
        "run_command" => format!("Команда: {}", partial_str(args, "command").unwrap_or_default()),
        "ask_user" => "Готовлю вопросы".into(),
        "forget" => "Освобождаю контекст".into(),
        "web_search" => format!("Ищу в сети «{}»", partial_str(args, "query").unwrap_or_default()),
        "web_fetch" => format!("Открываю {}", partial_str(args, "url").unwrap_or_default()),
        "find_skills" => "Ищу навыки на skills.sh".into(),
        "install_skill" => "Установка навыка".into(),
        "load_skill" => format!("Загружаю скилл {}", partial_str(args, "id").unwrap_or_default()),
        "timer_set" => "Ставлю таймер".into(),
        "timer_list" => "Проверяю таймеры".into(),
        "timer_cancel" => "Отменяю таймер".into(),
        "generate_media" if partial_str(args, "kind").as_deref() == Some("video") => "Создаю видео".into(),
        "generate_media" => "Создаю изображение".into(),
        "browser" => format!("Браузер: {}", partial_str(args, "action").unwrap_or_default()),
        "load_tool" => format!("Ищу MCP-инструмент {}", partial_str(args,"name").unwrap_or_default()),
        n if n.starts_with("mcp__") => "Вызов MCP".into(),
        "mcp_list" => "Индекс инструментов MCP".into(),
        "mcp_inspect" => format!("Схема MCP {}", partial_str(args, "tool_name").unwrap_or_default()),
        "mcp_call" => format!("MCP: {}", partial_str(args, "tool_name").unwrap_or_default()),
        other => other.to_string(),
    }
}

pub async fn execute(w: &Worker, step: u32, name: &str, raw_args: &str) -> ToolOut {
    let args: Value = match serde_json::from_str(if raw_args.trim().is_empty() { "{}" } else { raw_args }) {
        Ok(v @ Value::Object(_)) => v,
        _ => return ToolOut::fail("Аргументы инструмента не являются корректным JSON-объектом. Повтори вызов."),
    };
    let text = |key: &str| args[key].as_str().unwrap_or_default().to_string();
    if !w.permits(name) { return ToolOut::fail("Этот инструмент не разрешён для отложенной задачи"); }
    if !w.space.available() { return ToolOut::fail("Папка проекта недоступна"); }
    if let Err(e) = std::fs::create_dir_all(&w.space.root) {
        return ToolOut::fail(format!("Не удалось создать рабочую папку: {e}"));
    }
    match name {
        "list_files" => {
            let (start, prefix) = match w.space.resolve(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            let files = if start.is_file() {
                w.space.listing_from(start.parent().unwrap()).into_iter().filter(|f|f.path==prefix).collect()
            } else { w.space.listing_from(&start) };
            let body = files.iter().map(|f| format!("{} ({} байт)", f.path, f.size)).collect::<Vec<_>>().join("\n");
            ToolOut::ok(format!("Просмотрены файлы: {}", files.len()), if body.is_empty() { "Папка пуста".into() } else { body })
        }
        "read_file" => read_file(w, &args),
        "search_files" => search_files(w, text("query").trim()),
        "write_file" => {
            let (full, rel) = match w.space.file(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            let Some(content) = args["content"].as_str() else { return ToolOut::fail("Нет поля content с содержимым файла") };
            apply(w, step, full, rel, content.to_string(), true).await
        }
        "edit_file" => {
            let (full, rel) = match w.space.file(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            let Ok(current) = std::fs::read_to_string(&full) else { return ToolOut::fail(format!("Файл {rel} не найден или не текстовый")) };
            let crlf = current.contains("\r\n");
            let norm = current.replace("\r\n", "\n");
            let (old, new) = (text("old_text").replace("\r\n", "\n"), text("new_text").replace("\r\n", "\n"));
            if old.is_empty() {
                return ToolOut::fail("old_text пуст. Для полной замены используй write_file");
            }
            match norm.matches(&old).count() {
                0 => return ToolOut::fail(format!("old_text не найден в {rel}. Прочитай файл и скопируй фрагмент точно")),
                1 => {}
                n => return ToolOut::fail(format!("old_text встречается {n} раз. Возьми фрагмент длиннее, чтобы он был единственным")),
            }
            let mut next = norm.replacen(&old, &new, 1);
            if crlf { next = next.replace('\n', "\r\n") }
            apply(w, step, full, rel, next, false).await
        }
        "file_map" => {
            let scope = trust_project_scope(w);
            let rels: Vec<String> = w.space.listing().into_iter().map(|f| f.path).collect();
            match crate::workspaces::splice::FileMap::build(&w.space.root, &rels) {
                Ok(mut map) => {
                    map.extend_virtual_entries(w.st.inference.virtualizer.splice_entries_for_scope(&scope));
                    let lines: Vec<String> = map
                        .entries
                        .iter()
                        .map(|e| format!("{} · {} ({} · {} строк · {} байт)", e.id, e.path, e.revision, e.lines, e.size_bytes))
                        .collect();
                    ToolOut::ok(
                        format!("Карта файлов: {}", map.entries.len()),
                        if lines.is_empty() { "Текстовых файлов нет".into() } else { lines.join("\n") },
                    )
                }
                Err(e) => ToolOut::fail(e.to_string()),
            }
        }
        "context_map" => {
            let scope = trust_project_scope(w);
            match w.st.inference.virtualizer.build_or_get_map(&scope, &w.space.root, &text("path")) {
                Ok(map) => {
                    let body = serde_json::to_string_pretty(&map).unwrap_or_default();
                    ToolOut::ok(
                        format!("Карта {} ({}@{})", map.path, map.source_id, map.revision),
                        body,
                    )
                }
                Err(e) => ToolOut::fail(e.to_string()),
            }
        }
        "peek" => {
            let scope = trust_project_scope(w);
            let range: crate::inference::context_map::PeekRange = args
                .get("range")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            match w.st.inference.virtualizer.peek(&scope, &text("id"), &range) {
                Ok(resp) => ToolOut::ok(
                    format!("Фрагмент {} ({})", resp.source_id, resp.result_id),
                    serde_json::to_string_pretty(&resp).unwrap_or(resp.text),
                ),
                Err(stale) => ToolOut::fail(
                    serde_json::to_string_pretty(&stale).unwrap_or(stale.error),
                ),
            }
        }
        "run_mini_app" => {
            match crate::apps::runtime::execute_mini_app(&w.st.db, &text("app_id"), &text("input_text")) {
                Ok(out) => ToolOut::ok(
                    format!("Мини-приложение {} ({}, LLM={})", out.app_id, out.status, out.llm_calls),
                    serde_json::to_string_pretty(&out).unwrap_or_default(),
                ),
                Err(e) => ToolOut::fail(e.to_string()),
            }
        }
        "splice_edit" => {
            let req: crate::workspaces::splice::SpliceRequest = match serde_json::from_value(args.clone()) {
                Ok(r) => r,
                Err(e) => return ToolOut::fail(format!("Некорректные параметры splice_edit: {e}")),
            };
            let scope = trust_project_scope(w);
            let rels: Vec<String> = w.space.listing().into_iter().map(|f| f.path).collect();
            let mut map = crate::workspaces::splice::FileMap::build(&w.space.root, &rels).ok();
            if let Some(ref mut m) = map {
                m.extend_virtual_entries(w.st.inference.virtualizer.splice_entries_for_scope(&scope));
            }
            let plan = match crate::workspaces::splice::plan_splice(&w.space.root, map.as_ref(), &req) {
                Ok(p) => p,
                Err(e) => return ToolOut::fail(e.to_string()),
            };
            let next = match String::from_utf8(plan.assembled_bytes.clone()) {
                Ok(s) => s,
                Err(_) => return ToolOut::fail("Результат splice_edit не является корректным UTF-8"),
            };
            apply_with_splice(w, step, plan.target_full.clone(), plan.target_rel.clone(), next, false, Some(&plan)).await
        }
        "delete_file" => {
            let (full, rel) = match w.space.file(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            let Ok(before_bytes) = std::fs::read(&full) else {
                return ToolOut::fail(format!("Файла {rel} нет"));
            };
            let snap_hash = trust_sha256(&before_bytes);
            let scope = trust_project_scope(w);
            let risk = crate::trust::classify_operation("delete_file", "delete", None, false, false);
            let mut op = crate::trust::protocol::HitlOperationPayload {
                policy_version: 1,
                tool_id: "delete_file".into(),
                action: "delete".into(),
                argv: vec![],
                cwd: w.space.root.to_string_lossy().into_owned(),
                target_path: rel.clone(),
                destination: "".into(),
                params_canonical: format!("path={rel}"),
                content_sha256: "".into(),
                file_snapshot_sha256: snap_hash,
                amount_display: "".into(),
                secret_names: vec![],
            };
            let challenge = match risk {
                crate::trust::OperationRisk::Critical(ref r) => {
                    match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, r) {
                        Ok(c) => c,
                        Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
                    }
                }
                crate::trust::OperationRisk::Safe => None,
            };
            w.run.update(step, |s| s.title = format!("Удаление {rel} ждёт подтверждения"));
            let mut card = json!({ "type": "approval", "kind": "delete", "title": format!("Удалить {rel}?"), "detail": text("reason"), "path": rel, "warning": "Файл будет удалён без возможности восстановления." });
            if let Some(ch) = challenge {
                card["trust_challenge"] = ch;
            }
            let answer = w.run.ask(card).await;
            if answer["decision"] != "approve" {
                return ToolOut::refused(format!("Удаление {rel} отклонено"), &answer);
            }
            let _turn = folder_turn(w, step, format!("Удаление {rel} ждёт, пока другой запуск закончит работу в папке")).await;
            let Ok(now_bytes) = std::fs::read(&full) else {
                return ToolOut::fail(format!("Файл {rel} уже удалён или недоступен"));
            };
            op.file_snapshot_sha256 = trust_sha256(&now_bytes);
            if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer) {
                return ToolOut::fail(format!("Удаление {rel} заблокировано: {e}"));
            }
            match std::fs::remove_file(&full) {
                Ok(()) => ToolOut { path: Some(rel.clone()), ..ToolOut::ok(format!("Удалён {rel}"), "Файл удалён".into()) },
                Err(e) => ToolOut::fail(format!("Не удалось удалить {rel}: {e}")),
            }
        }
        "run_command" => run_command(w, step, &args).await,
        "ask_user" => ask_user(w, step, &args).await,
        "web_search" | "web_fetch" => web(w, name, &args).await,
        "find_skills" | "install_skill" => super::catalog::execute(w, name, &args).await,
        "load_skill" => load_skill_tool(w, &args),
        "generate_media" => generate_media(w, step, &args).await,
        "browser" => browser_tool(w, step, &args).await,
        "load_tool" => super::selection::load(w, &text("name")).await,
        n if n.starts_with("mcp__") => {
            let Some(hit) = w.selection.direct.get(n) else {
                return ToolOut::fail("Эта схема недоступна. Запроси актуальную через load_tool.");
            };
            mcp_call_tool(w, step, &json!({"server_id":hit.server_id(),"tool_name":hit.tool().name,"arguments":args}), Some(hit.signature())).await
        }
        "mcp_list" => mcp_list_tool(w, &args).await,
        "mcp_inspect" => mcp_inspect_tool(w, &args).await,
        "mcp_call" => mcp_call_tool(w, step, &args, None).await,
        "timer_set" => match crate::timers::tool_set(&w.st.db, &w.chat.id, w.chat.project_id.clone(), &w.req.model, &args) {
            Ok(text) => ToolOut::ok("Таймер поставлен".into(), text),
            Err(e) => ToolOut::fail(e.to_string()),
        },
        "timer_list" => match crate::timers::tool_list(&w.st.db, &w.chat.id, &args) {
            Ok(text) => ToolOut::ok("Список таймеров".into(), text),
            Err(e) => ToolOut::fail(e.to_string()),
        },
        "timer_cancel" => match crate::timers::tool_cancel(&w.st.db, &args) {
            Ok(text) => ToolOut::ok("Таймер отменён".into(), text),
            Err(e) => ToolOut::fail(e.to_string()),
        },
        other => ToolOut::fail(format!("Инструмента {other} нет")),
    }
}

/// Stops the engine when the run is dropped (cancelled) while a picture is being made.
struct StopOnDrop(Arc<crate::generation::Job>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if self.0.snapshot().status == "run" {
            self.0.cancel();
        }
    }
}

/// Makes a picture or a video and mirrors every stage of the work into the run, so each device that watches the
/// chat draws the same placeholder card with the same progress.
async fn generate_media(w: &Worker, step: u32, args: &Value) -> ToolOut {
    let text = |key: &str| args[key].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let req = crate::generation::Request {
        chat_id: w.chat.id.clone(),
        kind: text("kind").unwrap_or_default(),
        prompt: text("prompt").unwrap_or_default(),
        negative: text("negative").unwrap_or_default(),
        model: text("model"),
        aspect: text("aspect"),
        seconds: args["seconds"].as_f64().map(|v| v as f32),
        steps: args["steps"].as_u64().map(|v| v as u32),
        seed: args["seed"].as_u64(),
    };
    let video = req.kind == "video";
    let protected = crate::trust::is_protected_mode_active(&w.st.db);
    if protected {
        let scope = trust_project_scope(w);
        let risk = crate::trust::classify_operation("generate_media", &req.kind, None, false, false);
        let params_canonical = format!(
            "kind={};model={};aspect={}",
            req.kind,
            req.model.as_deref().unwrap_or("auto"),
            req.aspect.as_deref().unwrap_or("default")
        );
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "generate_media".into(),
            action: if video { "video" } else { "image" }.into(),
            argv: vec![],
            cwd: w.space.root.to_string_lossy().into_owned(),
            target_path: "".into(),
            destination: req.model.clone().unwrap_or_else(|| "local".into()),
            params_canonical,
            content_sha256: trust_sha256(req.prompt.as_bytes()),
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let reason = match risk {
            crate::trust::OperationRisk::Critical(r) => r,
            crate::trust::OperationRisk::Safe => "Генерация медиа требует подтверждения".into(),
        };
        let challenge = match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, &reason) {
            Ok(c) => c,
            Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
        };
        w.run.update(step, |s| s.title = "Генерация медиа ждёт подтверждения".into());
        let mut card = json!({
            "type": "approval",
            "kind": "command",
            "title": if video { "Запустить генерацию видео?" } else { "Запустить генерацию изображения?" },
            "detail": super::context::clip(&super::guards::redact(&req.prompt), 280),
        });
        if let Some(ch) = challenge {
            card["trust_challenge"] = ch;
        }
        let answer = w.run.ask(card).await;
        if answer["decision"] != "approve" {
            return ToolOut::refused("Генерация медиа отклонена".into(), &answer);
        }
        if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer) {
            return ToolOut::fail(format!("Генерация медиа заблокирована: {e}"));
        }
    }
    let job = match crate::generation::start(&w.st, req).await {
        Ok(job) => job,
        Err(e) => return ToolOut::fail(format!("{e:#}")),
    };
    let _stop = StopOnDrop(job.clone());
    let first = job.snapshot();
    let id = first.id.clone();
    w.run.update(step, |s| s.title = if video { "Создаю видео".into() } else { "Создаю изображение".into() });
    w.run.change(|r| r.gens.push(first));
    let mut rx = job.watch();
    let last = loop {
        let now = rx.borrow_and_update().clone();
        w.run.change(|r| {
            if let Some(g) = r.gens.iter_mut().find(|g| g.id == id) {
                *g = now.clone();
            }
        });
        if now.status != "run" || rx.changed().await.is_err() {
            break job.snapshot();
        }
    };
    if !job.unloaded.lock().unwrap().is_empty() && !w.req.model.starts_with("api:") {
        let back = w.run.step("engine", "Возвращаю модель в память");
        crate::generation::restore(&w.st, &job, &w.req.model).await;
        w.run.update(back, |s| s.status = "ok".into());
    }
    match last.status.as_str() {
        "done" => {
            let what = if video { "Видео" } else { "Изображение" };
            let size = format!("{}×{}", last.width, last.height);
            ToolOut::ok(
                format!("{what} готово · {size}"),
                format!(
                    "{what} создано моделью {} за {} с: {}, seed {}. Пользователь уже видит результат в чате, ссылку не вставляй и картинку подробно не описывай: скажи одной-двумя фразами, что получилось, и предложи, что можно изменить. Чтобы изменить результат, вызови generate_media ещё раз с тем же seed и поправленным описанием.",
                    last.model, last.ms / 1000, size, last.seed
                ),
            )
        }
        "cancelled" => ToolOut::fail("Генерацию остановили. Не запускай её заново без просьбы пользователя."),
        _ => ToolOut::fail(last.error.unwrap_or_else(|| "Генерация не удалась".into())),
    }
}

fn read_file(w: &Worker, args: &Value) -> ToolOut {
    let (full, rel) = match w.space.file(args["path"].as_str().unwrap_or_default()) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
    let int = |key: &str| args[key].as_u64().or_else(|| args[key].as_str().and_then(|s| s.parse().ok())).map(|n| n as usize);
    let explicit_range = int("start_line").is_some() || int("end_line").is_some();
    let is_pdf = rel.to_ascii_lowercase().ends_with(".pdf");

    // Stage 10 Zero-LLM Context Virtualization: compare size against available context budget on
    // full-file reads (and PDFs) and automatically build a local DocumentMap instead of dumping megabytes!
    if !explicit_range {
        if let Ok(meta) = std::fs::metadata(&full) {
            let ctx_budget_bytes = ((w.ctx as usize) / 2).clamp(
                crate::inference::context_map::SMALL_FILE_DIRECT_THRESHOLD_BYTES,
                32 * 1024,
            );
            if meta.is_file() && (is_pdf || (meta.len() as usize) > ctx_budget_bytes) {
                let scope = trust_project_scope(w);
                if let Ok(map) = w.st.inference.virtualizer.build_or_get_map(&scope, &w.space.root, &rel) {
                    let body = serde_json::to_string_pretty(&map).unwrap_or_default();
                    return ToolOut {
                        path: Some(rel.clone()),
                        ..ToolOut::ok(
                            format!("Карта {} ({}@{})", rel, map.source_id, map.revision),
                            format!(
                                "[Крупный источник ({} байт): построена локальная карта контекста {}@{}. \
                                 Читай нужные фрагменты через peek(id=\"{}@{}\", range=...) или правь через splice_edit.]\n{}",
                                map.size_bytes, map.source_id, map.revision, map.source_id, map.revision, body
                            ),
                        )
                    };
                }
            }
        }
    }

    let bytes = match std::fs::metadata(&full) {
        Ok(m) if m.len() > MAX_FILE as u64 => return ToolOut::fail(format!("Файл {rel} больше 2 МБ")),
        Ok(m) if m.is_file() => std::fs::read(&full).unwrap_or_default(),
        _ => return ToolOut::fail(format!("Файла {rel} нет. Посмотри список через list_files")),
    };
    let Ok(body) = String::from_utf8(bytes) else { return ToolOut::fail(format!("{rel} не текстовый файл")) };
    let total = body.lines().count();
    let (from, to) = (int("start_line").unwrap_or(1).max(1), int("end_line").unwrap_or(total).min(total));
    let partial = from > 1 || to < total;
    let text = if partial { body.lines().skip(from - 1).take((to + 1).saturating_sub(from)).collect::<Vec<_>>().join("\n") } else { body };
    ToolOut {
        path: Some(rel.clone()),
        ..ToolOut::ok(
            if partial { format!("Прочитан {rel}, строки {from}–{to}") } else { format!("Прочитан {rel}") },
            if text.is_empty() { "Файл пуст".into() } else if partial { format!("Строки {from}–{to} из {total}:\n{text}") } else { text },
        )
    }
}

fn search_files(w: &Worker, query: &str) -> ToolOut {
    if query.is_empty() {
        return ToolOut::fail("Пустой запрос");
    }
    let needle = query.to_lowercase();
    let mut hits = Vec::new();
    for f in w.space.listing().into_iter().filter(|f| f.size < MAX_FILE as u64) {
        let Ok(body) = std::fs::read_to_string(w.space.root.join(&f.path)) else { continue };
        hits.extend(file_hits(&body, &needle).into_iter().map(|(line, part)| format!("{}:{line}: {part}", f.path)));
        if hits.len() >= 60 { break }
    }
    hits.truncate(60);
    ToolOut::ok(format!("Поиск «{query}»: совпадений {}", hits.len()), if hits.is_empty() { "Совпадений нет".into() } else { hits.join("\n") })
}

/// Secrets go before anything is cut out of a file: a piece that starts inside a key has lost the prefix the
/// filter knows it by. Line numbers stay those of the file.
fn hide_secrets(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for found in crate::trust::sanitize::scan_text(body, 0, &[]) {
        if found.start < at { continue }
        out.push_str(&body[at..found.start]);
        out.push_str(&format!("{{{{SECRET:{}}}}}", found.suggested_var));
        out.extend(body[found.start..found.end].matches('\n'));
        at = found.end;
    }
    out.push_str(&body[at..]);
    out
}

/// Numbered matches of one file. They are looked for in the cleaned text, so a query cannot probe a hidden value.
fn file_hits(body: &str, needle: &str) -> Vec<(usize, String)> {
    // Cleaning costs more than looking, so only a file that can match is cleaned.
    if !body.to_lowercase().contains(needle) {
        return Vec::new();
    }
    hide_secrets(body).lines().enumerate()
        .flat_map(|(i, line)| line_hits(line, needle).into_iter().map(move |part| (i + 1, part)))
        .take(60)
        .collect()
}

/// The pieces of a line around its matches. An export or a minified file is often one huge line, where the
/// start of the line says nothing about the match. `needle` is lower case.
fn line_hits(line: &str, needle: &str) -> Vec<String> {
    let low = line.to_lowercase();
    let mut out = Vec::new();
    let (mut bytes, mut chars, mut shown) = (0, 0, 0);
    for (at, _) in low.match_indices(needle) {
        chars += low[bytes..at].chars().count();
        bytes = at;
        if chars < shown { continue }
        let from = chars.saturating_sub(80);
        out.push(line.chars().skip(from).take(240).collect::<String>().trim().to_string());
        shown = from + 240;
        if out.len() >= 8 { break }
    }
    out
}

/// npm puts `node_modules/.bin` before everything else, so a file there would run under the name of a known tool.
/// Packages get there only through npm or a command the user has confirmed.
fn in_packages(full: &Path) -> bool {
    let named = |p: &Path| p.components().any(|c| c.as_os_str().to_string_lossy().trim_end_matches(['.', ' ']).eq_ignore_ascii_case("node_modules"));
    named(full) || full.ancestors().find(|p| p.exists()).and_then(|p| p.canonicalize().ok()).is_some_and(|p| named(&p))
}

fn trust_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn trust_project_scope(w: &Worker) -> String {
    w.chat.project_id.clone().unwrap_or_else(|| w.chat.id.clone())
}

async fn apply(w: &Worker, step: u32, full: PathBuf, rel: String, next: String, whole: bool) -> ToolOut {
    apply_with_splice(w, step, full, rel, next, whole, None).await
}

async fn apply_with_splice(
    w: &Worker,
    step: u32,
    full: PathBuf,
    rel: String,
    next: String,
    whole: bool,
    splice_plan: Option<&crate::workspaces::splice::SplicePlan>,
) -> ToolOut {
    if in_packages(&full) {
        return ToolOut::fail("В node_modules писать нельзя: пакеты ставит npm. Добавь зависимость в package.json");
    }
    if next.len() > MAX_FILE {
        return ToolOut::fail("Файл больше 2 МБ");
    }
    let old_bytes = std::fs::read(&full).ok();
    let old = old_bytes.as_ref().map(|b| String::from_utf8_lossy(b).into_owned());
    let mut diff = unified_diff(old.as_deref().unwrap_or_default(), &next);
    if let Some(plan) = splice_plan {
        if !plan.duplicate_range_warnings.is_empty() {
            diff = format!(
                "# Заметки структуры splice_edit: {}\n{}",
                plan.duplicate_range_warnings.join("; "),
                diff
            );
        }
    }
    if old.as_deref() == Some(next.as_str()) {
        return ToolOut::ok(format!("{rel} без изменений"), "Содержимое уже такое".into());
    }
    let (plus, minus) = diff_stat(&diff);
    let sec_warnings = super::guards::scan_written_code(&rel, &next);
    let sec_note = super::guards::format_security_warnings(&sec_warnings);
    let splice_note = splice_plan
        .filter(|p| !p.duplicate_range_warnings.is_empty())
        .map(|p| format!(" · {}", p.duplicate_range_warnings.join("; ")))
        .unwrap_or_default();
    let diff = super::guards::redact(&diff);

    let protected = crate::trust::is_protected_mode_active(&w.st.db);
    let tool_name = if splice_plan.is_some() {
        "splice_edit"
    } else if whole {
        "write_file"
    } else {
        "edit_file"
    };
    let action_name = if whole { "write" } else { "edit" };
    let risk = crate::trust::classify_operation(tool_name, action_name, None, false, false);
    let scope = trust_project_scope(w);
    let mut op = crate::trust::protocol::HitlOperationPayload {
        policy_version: 1,
        tool_id: tool_name.into(),
        action: action_name.into(),
        argv: vec![],
        cwd: w.space.root.to_string_lossy().into_owned(),
        target_path: rel.clone(),
        destination: "".into(),
        params_canonical: format!("path={rel};whole={whole}"),
        content_sha256: trust_sha256(next.as_bytes()),
        file_snapshot_sha256: old_bytes.as_deref().map(trust_sha256).unwrap_or_default(),
        amount_display: "".into(),
        secret_names: vec![],
    };

    let needs_card = protected
        || !sec_warnings.is_empty()
        || old.is_some()
            && (w.space.project || w.before.contains_key(&rel))
            && !w.space.trusted.lock().unwrap().contains(&rel);
    let mut approval_answer = Value::Null;
    if needs_card {
        let challenge = match risk {
            crate::trust::OperationRisk::Critical(ref r) => {
                match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, r) {
                    Ok(c) => c,
                    Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
                }
            }
            crate::trust::OperationRisk::Safe => None,
        };
        w.run.update(step, |s| s.title = format!("Правка {rel} ждёт подтверждения"));
        let mut card = json!({
            "type": "approval", "kind": "edit", "title": format!("Изменить {rel}?"),
            "detail": format!("+{plus} −{minus}{splice_note}{sec_note}"), "path": rel, "diff": diff,
            "always": (!protected && sec_warnings.is_empty()).then_some("Принимать правки этого файла до конца задачи"),
        });
        if let Some(ch) = challenge {
            card["trust_challenge"] = ch;
        }
        let answer = w.run.ask(card).await;
        if answer["decision"] != "approve" {
            return ToolOut { diff: Some(diff), path: Some(rel.clone()), ..ToolOut::refused(format!("Правка {rel} отклонена"), &answer) };
        }
        if !protected && answer["always"] == true {
            w.space.trusted.lock().unwrap().insert(rel.clone());
        }
        approval_answer = answer;
    }
    let _turn = folder_turn(w, step, format!("Правка {rel} ждёт, пока другой запуск закончит работу в папке")).await;
    // The card, or another run, may have changed the file while this one waited.
    let current_bytes = std::fs::read(&full).ok();
    if current_bytes.as_ref().map(|b| String::from_utf8_lossy(b).into_owned()) != old {
        return ToolOut::fail(format!("Файл {rel} изменился, пока правка ждала. Прочитай его заново и повтори правку"));
    }
    op.file_snapshot_sha256 = current_bytes.as_deref().map(trust_sha256).unwrap_or_default();
    if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &approval_answer) {
        return ToolOut::fail(format!("Правка {rel} заблокирована: {e}"));
    }
    let written = if let Some(plan) = splice_plan {
        // Re-verify ALL referenced source file hashes AND target hash atomically under folder lock!
        crate::workspaces::splice::commit_splice(&w.space.root, plan)
    } else {
        full.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&full, &next))
            .map_err(anyhow::Error::from)
    };
    if let Err(e) = written {
        return ToolOut::fail(format!("Не удалось записать {rel}: {e}"));
    }
    let title = if old.is_none() { format!("Создан {rel} · {}", size_text(next.len())) } else { format!("Изменён {rel} · +{plus} −{minus}") };
    let msg = format!(
        "Файл {rel} {}, {} байт{splice_note}{sec_note}",
        if whole { "записан" } else { "изменён" },
        next.len()
    );
    ToolOut {
        path: Some(rel.clone()),
        diff: old.is_some().then_some(diff),
        ..ToolOut::ok(title, msg)
    }
}

/// The folder for one change or command. When another chat of the project holds it, the card says so and the
/// wait is not counted as the tool's own time.
async fn folder_turn(w: &Worker, step: u32, title: String) -> tokio::sync::OwnedMutexGuard<()> {
    if let Some(turn) = super::folder::try_hold(&w.space.root) {
        return turn;
    }
    w.run.update(step, |s| s.title = title);
    let since = std::time::Instant::now();
    let turn = super::folder::hold(&w.space.root).await;
    *w.run.waited.lock().unwrap() += since.elapsed();
    turn
}

/// Kills the whole process tree when a run is cancelled or a command times out.
struct Tree(Option<u32>);

impl Drop for Tree {
    fn drop(&mut self) {
        let Some(pid) = self.0.take() else { return };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(0x08000000).output();
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("kill").args(["-9", &format!("-{pid}")]).output();
        }
    }
}

/// Keys of the host process are none of a generated command's business.
pub fn without_secrets(command: &mut tokio::process::Command) {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_uppercase();
        if ["TOKEN", "SECRET", "PASSWORD", "API_KEY", "APIKEY", "CREDENTIAL", "PRIVATE_KEY"].iter().any(|w| name.contains(w)) {
            command.env_remove(&key);
        }
    }
}

pub fn shell(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut c = tokio::process::Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"]);
        c.arg(format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; $env:PYTHONIOENCODING='utf-8'; {command}\nif ($null -ne $LASTEXITCODE) {{ exit $LASTEXITCODE }}"));
        c.creation_flags(0x08000000);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(command).process_group(0);
        c
    }
}

async fn run_command(w: &Worker, step: u32, args: &Value) -> ToolOut {
    let command = args["command"].as_str().unwrap_or_default().trim().to_string();
    if command.is_empty() {
        return ToolOut::fail("Пустая команда");
    }
    let short: String = command.lines().next().unwrap_or_default().chars().take(90).collect();
    let scope = trust_project_scope(w);
    let risk = crate::trust::classify_operation("run_command", "exec", Some(&command), false, false);
    let op = crate::trust::protocol::HitlOperationPayload {
        policy_version: 1,
        tool_id: "run_command".into(),
        action: "exec".into(),
        argv: vec![command.clone()],
        cwd: w.space.root.to_string_lossy().into_owned(),
        target_path: "".into(),
        destination: "".into(),
        params_canonical: format!("timeout={}", args["timeout_seconds"].as_u64().unwrap_or(120).clamp(5, 900)),
        content_sha256: trust_sha256(command.as_bytes()),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    };
    let challenge = match risk {
        crate::trust::OperationRisk::Critical(ref r) => {
            match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, r) {
                Ok(c) => c,
                Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
            }
        }
        crate::trust::OperationRisk::Safe => None,
    };
    w.run.update(step, |s| s.title = format!("Команда ждёт подтверждения: {short}"));
    let mut card = json!({
        "type": "approval", "kind": "command", "title": "Выполнить команду?", "command": command,
        "detail": args["reason"].as_str().unwrap_or_default(), "cwd": w.space.root.to_string_lossy(),
        "warning": "Команда выполняется с правами вашего пользователя и может выйти за пределы рабочей папки.",
    });
    if let Some(ch) = challenge {
        card["trust_challenge"] = ch;
    }
    let answer = w.run.ask(card).await;
    if answer["decision"] != "approve" {
        return ToolOut::refused(format!("Команда отклонена: {short}"), &answer);
    }
    if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer) {
        return ToolOut::fail(format!("Команда заблокирована: {e}"));
    }
    // Builds and tests of two chats must not write to the same output folder at once.
    let _turn = folder_turn(w, step, format!("Команда ждёт, пока другой запуск закончит работу в папке: {short}")).await;
    w.run.update(step, |s| s.title = format!("Выполняю: {short}"));
    let limit = args["timeout_seconds"].as_u64().unwrap_or(120).clamp(5, 900);
    let mut cmd = shell(&command);
    without_secrets(&mut cmd);
    cmd.current_dir(&w.space.root).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    let child = match cmd.spawn() { Ok(c) => c, Err(e) => return ToolOut::fail(format!("Не удалось запустить оболочку: {e}")) };
    let mut tree = Tree(child.id());
    let out = match tokio::time::timeout(Duration::from_secs(limit), child.wait_with_output()).await {
        Ok(Ok(out)) => { tree.0 = None; out }
        Ok(Err(e)) => return ToolOut::fail(e.to_string()),
        Err(_) => return ToolOut::fail(format!("Команда не завершилась за {limit} с и остановлена")),
    };
    let mut text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        text.push_str(&format!("\n[stderr]\n{}", err.trim_end()));
    }
    let code = out.status.code().unwrap_or(-1);
    let text = super::guards::redact(&text);
    let comp = super::guards::compress_command_output(text.trim(), 6000);
    let mut model_body = if comp.text.trim().is_empty() {
        "(вывода нет)".to_string()
    } else {
        comp.text.clone()
    };
    if comp.compressed {
        let log_rel = format!(".vetro-logs/cmd-{}-{step}.log", uuid::Uuid::new_v4());
        if let Ok((log_path,_)) = w.space.resolve(&log_rel) {
        if log_path.parent().map_or(Ok(()), std::fs::create_dir_all).is_ok()
            && std::fs::write(&log_path, text.as_bytes()).is_ok()
        {
            model_body.push_str(&format!(
                "\n[Вывод сжат: {} -> {} симв.; полный лог сохранён в {}]",
                comp.raw_chars, comp.out_chars, log_rel
            ));
        }
        }
    }
    let shown = super::context::clip(comp.text.trim(), 3000);
    ToolOut {
        status: if out.status.success() { "ok" } else { "fail" },
        title: Some(format!("{}: {short}", if out.status.success() { "Выполнено" } else { "Ошибка" })),
        detail: if shown.is_empty() { format!("Код {code}, вывода нет") } else { shown },
        text: format!("Код завершения: {code}\n{model_body}"),
        ..Default::default()
    }
}

/// Brings whatever a model sends as questions to one form the card can draw.
pub fn normalize_questions(args: &Value) -> Vec<Value> {
    let parsed;
    let list = match &args["questions"] {
        Value::Array(a) => a.clone(),
        Value::String(s) => { parsed = serde_json::from_str::<Value>(s).unwrap_or_default(); parsed.as_array().cloned().unwrap_or_default() }
        Value::Object(_) => vec![args["questions"].clone()],
        _ => vec![],
    };
    let list = if list.is_empty() && (args["question"].is_string() || args["options"].is_array()) { vec![args.clone()] } else { list };
    let number = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()));
    list.iter().take(8).enumerate().filter_map(|(i, q)| {
        let label = q.as_str().or_else(|| ["question", "label", "text", "title"].iter().find_map(|k| q[*k].as_str()))?.trim().to_string();
        if label.is_empty() { return None }
        let options: Vec<String> = q["options"].as_array().into_iter().flatten()
            .filter_map(|o| o.as_str().or_else(|| ["label", "text", "title", "value"].iter().find_map(|k| o[*k].as_str())).map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty()).take(12).collect();
        let (min, max) = (number(&q["min"]), number(&q["max"]));
        let kind = match q["type"].as_str().unwrap_or_default() {
            "slider" | "number" | "range" if min.zip(max).is_some_and(|(a, b)| a < b) => "slider",
            "multiple" | "multi" | "checkbox" if !options.is_empty() => "multiple",
            _ if !options.is_empty() => "single",
            _ => "text",
        };
        Some(json!({ "id": format!("q{}", i + 1), "label": label, "kind": kind, "options": options, "min": min, "max": max,
            "step": number(&q["step"]).filter(|s| *s > 0.0), "unit": q["unit"].as_str().unwrap_or_default() }))
    }).collect()
}

/// Whether two questions ask for the same thing in other words: "Какой адрес?" and "Какой адрес у вашей кофейни?".
fn same_question(a: &str, b: &str) -> bool {
    let words = |s: &str| -> std::collections::BTreeSet<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3)
            .map(|w| w.chars().take(4).collect::<String>()).filter(|w| !matches!(w.as_str(), "како" | "каки" | "кака" | "ваше" | "ваша" | "ваши" | "вашу" | "what" | "whic" | "your")).collect()
    };
    let (a, b) = (words(a), words(b));
    let least = a.len().min(b.len());
    least > 0 && a.intersection(&b).count() * 4 >= least * 3
}

async fn ask_user(w: &Worker, step: u32, args: &Value) -> ToolOut {
    let mut questions = normalize_questions(args);
    if questions.is_empty() {
        return ToolOut::fail("Нет вопросов. Передай questions: [{question, type, options}]");
    }
    let title = args["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or("Нужно уточнение").to_string();
    let label = |q: &Value| q["label"].as_str().unwrap_or_default().to_string();
    {
        let declined = w.run.declined.lock().unwrap();
        questions.retain(|q| !declined.iter().any(|old| same_question(old, &label(q))));
    }
    if questions.is_empty() {
        return ToolOut {
            text: "Пользователь уже оставил эти вопросы на твоё усмотрение. Реши сам и продолжай работу, вопросов больше не задавай.".into(),
            status: "skip", title: Some("Решено без уточнений".into()), ..Default::default()
        };
    }
    w.run.update(step, |s| s.title = "Жду ответа в карточке".into());
    let question_id = format!("q-{}-{step}", w.run.live.lock().unwrap().state.id);
    if let Some(ref proj_id) = w.chat.project_id {
        let now = chrono::Utc::now().timestamp_millis();
        let run_id = w.run.live.lock().unwrap().state.id.clone();
        let _ = crate::workspaces::fork::register_waiting_question(&w.st.db, &question_id, &run_id, proj_id, now);
    }
    let answer = w.run.ask(json!({ "type": "ask", "question_id": question_id, "title": title, "questions": questions })).await;
    if w.chat.project_id.is_some() {
        let now = chrono::Utc::now().timestamp_millis();
        let choice_summary = if answer["skipped"] == true {
            "skipped".to_owned()
        } else {
            answer["values"].to_string()
        };
        let _ = crate::workspaces::fork::claim_early_user_answer(&w.st.db, &question_id, &choice_summary, now);
    }
    if answer["skipped"] == true {
        w.run.declined.lock().unwrap().extend(questions.iter().map(label));
        return ToolOut {
            text: "Пользователь оставил эти вопросы на твоё усмотрение. Реши сам, больше об этом не спрашивай и укажи свои решения в отчёте.".into(),
            status: "skip", title: Some(format!("Вопросы пропущены: {title}")), ..Default::default()
        };
    }
    let lines: Vec<String> = questions.iter().map(|q| {
        let value = match &answer["values"][q["id"].as_str().unwrap_or_default()] {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            Value::String(s) => s.trim().to_string(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        format!("{}: {}", q["label"].as_str().unwrap_or_default().trim_end_matches([':', '?']), if value.is_empty() { w.run.declined.lock().unwrap().push(label(q)); "на твоё усмотрение, больше не спрашивай" } else { &value })
    }).collect();
    ToolOut { detail: lines.join("\n").replace("на твоё усмотрение, больше не спрашивай", "на усмотрение модели"), ..ToolOut::ok(format!("Получены ответы: {title}"), format!("Ответы пользователя:\n{}", lines.join("\n"))) }
}

async fn web(w: &Worker, name: &str, args: &Value) -> ToolOut {
    let settings = w.st.db.load_settings().unwrap_or_default();
    if !settings.module_web_search_enabled {
        return ToolOut::fail("Поиск в интернете выключен в настройках");
    }
    if name == "web_fetch" {
        let url = args["url"].as_str().unwrap_or_default();
        return match crate::webfetch::fetch_page(&w.st.http, url, false).await {
            Ok(p) => ToolOut { detail: p.url.clone(), ..ToolOut::ok(format!("Прочитана страница «{}»", p.title), format!("{}\n{}\n\n{}", p.title, p.url, p.text)) },
            Err(e) => ToolOut::fail(e.to_string()),
        };
    }
    let query = args["query"].as_str().unwrap_or_default();
    let searx = Some(settings.searxng_url.as_str()).filter(|s| !s.trim().is_empty());
    match crate::webfetch::web_search(&w.st.http, query, searx, 6).await {
        Ok(r) => {
            let text = serde_json::to_string_pretty(&r.results).unwrap_or_default();
            ToolOut::ok(format!("Поиск в сети «{query}»: {}", r.results.len()), text)
        }
        Err(e) => ToolOut::fail(e.to_string()),
    }
}

fn load_skill_tool(w: &Worker, args: &Value) -> ToolOut {
    let id = args["id"].as_str().unwrap_or_default().trim();
    if id.is_empty() {
        return ToolOut::fail("Укажи id роли или скилла");
    }
    match crate::skills::load_skill(id, Some(&w.space.root), Some(&w.st.paths.data_dir)) {
        Some(doc) => ToolOut {
            detail: format!("{} ({})", doc.summary.name, doc.summary.source),
            ..ToolOut::ok(
                format!("Загружен скилл «{}»", doc.summary.name),
                format!("# {} ({})\n\n{}", doc.summary.name, doc.summary.id, doc.content),
            )
        },
        None => ToolOut::fail(format!("Скилл или роль «{id}» не найдены")),
    }
}

async fn mcp_list_tool(w: &Worker, args: &Value) -> ToolOut {
    let filter = args["server_id"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let servers = match filter {
        Some(id) => resolve_mcp_server(w, id).map(|srv| vec![srv]),
        None => super::selection::servers(w),
    };
    let servers = match servers {
        Ok(list) if !list.is_empty() => list,
        Ok(_) => return ToolOut::fail("Нет включённых MCP-серверов"),
        Err(e) => return ToolOut::fail(e),
    };
    let mut lines = vec![];
    let mut catalogs = vec![];
    let mut count = 0;
    for srv in &servers {
        if filter.is_some() && w.st.mcp.cached_catalog(srv).await.is_none() {
            if let Err(e) = w.st.mcp.discover_tools(&w.st.http, srv).await {
                return ToolOut::fail(format!("Ошибка опроса MCP «{}»: {e}", srv.name));
            }
        }
        if let Some(index) = w.st.mcp.cached_catalog(srv).await {
            count += index.tools.len();
            let names = index.tools.iter().map(|t| format!("{}{}", t.name, if t.dangerous {"[!]"} else {""})).collect::<Vec<_>>();
            lines.push(format!("{} (id={}): {}",srv.name, srv.id, names.join(", ")));
            catalogs.push(index);
        } else {
            lines.push(format!("{} (id={}) — загрузить через mcp_list(server_id)",srv.name,srv.id));
        }
    }
    let best = w.selection.rank(&catalogs);
    if !best.is_empty() {
        lines.insert(0,format!("Кандидаты: {}",best.iter().map(|h|h.full_name()).collect::<Vec<_>>().join(", ")));
    }
    ToolOut::ok(format!("Индекс MCP: {count} инстр."), format!("[!] — подтверждение. Для схемы вызови load_tool(server_id/tool_name).\n{}",lines.join("\n")))
}

fn resolve_mcp_server(w: &Worker, key: &str) -> Result<crate::mcp::McpServerRecord, String> {
    let servers = super::selection::servers(w)?;
    if let Some(srv) = servers.iter().find(|s| s.id == key) { return Ok(srv.clone()) }
    let mut matching = servers.into_iter().filter(|s| s.name.eq_ignore_ascii_case(key));
    let srv = matching.next().ok_or_else(|| format!("Включённый MCP-сервер «{key}» не найден. Проверь через mcp_list"))?;
    if matching.next().is_some() { return Err("Имя сервера неоднозначно. Укажи server_id.".into()) }
    Ok(srv)
}

pub(super) async fn mcp_inspect_tool(w: &Worker, args: &Value) -> ToolOut {
    let srv_key = args["server_id"].as_str().unwrap_or_default().trim();
    let tool_name = args["tool_name"].as_str().unwrap_or_default().trim();
    if srv_key.is_empty() || tool_name.is_empty() {
        return ToolOut::fail("Укажи server_id и tool_name");
    }
    let srv = match resolve_mcp_server(w, srv_key) {
        Ok(s) => s,
        Err(e) => return ToolOut::fail(e),
    };
    let tools = match w.st.mcp.cached_or_discover_tools(&w.st.http, &srv).await {
        Ok(t) => t,
        Err(e) => return ToolOut::fail(format!("Ошибка опроса MCP «{}»: {e}", srv.name)),
    };
    let Some(t) = tools.into_iter().find(|t| t.name == tool_name) else {
        return ToolOut::fail(format!("Инструмент «{tool_name}» не найден на сервере «{}»", srv.name));
    };
    super::selection::pin(w, &srv.id, tool_name);
    let schema = serde_json::to_string(&t.input_schema).unwrap_or_default();
    let body = format!(
        "Сервер: {} (id={})\nИнструмент: {}\nОпасный: {}\nОписание: {}\nСхема аргументов:\n{}",
        srv.name,
        srv.id,
        t.name,
        if t.dangerous { "да (покажет карточку подтверждения)" } else { "нет" },
        super::context::clip(&t.description, 300),
        super::context::clip(&schema, 4000)
    );
    ToolOut::ok(format!("Схема MCP: {}", t.name), body)
}

async fn mcp_call_tool(w: &Worker, step: u32, args: &Value, expected: Option<&str>) -> ToolOut {
    let srv_key = args["server_id"].as_str().unwrap_or_default().trim();
    let tool_name = args["tool_name"].as_str().unwrap_or_default().trim();
    if srv_key.is_empty() || tool_name.is_empty() {
        return ToolOut::fail("Укажи server_id и tool_name");
    }
    let srv = match resolve_mcp_server(w, srv_key) {
        Ok(s) => s,
        Err(e) => return ToolOut::fail(e),
    };
    let call_args = match args.get("arguments") {
        Some(obj) if obj.is_object() => obj.clone(),
        None => json!({}),
        _ => return ToolOut::fail("Аргументы MCP должны быть JSON-объектом"),
    };
    if expected.is_none() && w.st.mcp.cached_catalog(&srv).await.is_none() {
        if let Err(e) = w.st.mcp.discover_tools(&w.st.http,&srv).await {
            return ToolOut::fail(format!("Не удалось получить каталог MCP: {e}"));
        }
    }
    let Some(hit) = w.st.mcp.cached_catalog(&srv).await.and_then(|c| c.exact(tool_name)) else {
        return ToolOut::fail("Инструмент недоступен. Проверь актуальный каталог MCP.");
    };
    if expected.is_some_and(|sig| sig != hit.signature()) {
        return ToolOut::fail("Схема MCP изменилась. Обнови её через load_tool.");
    }
    let protected = crate::trust::is_protected_mode_active(&w.st.db);
    let low_tool = tool_name.to_ascii_lowercase();
    if protected && low_tool.contains("freefall") && !low_tool.contains("observe") {
        return ToolOut::fail(
            "Freefall Drive заблокирован в защищённом режиме при отсутствии пошагового подтверждения.",
        );
    }
    let meta = hit.tool();
    let (dangerous, reason) = (meta.dangerous, meta.danger_reason.clone());
    let trust_key = format!("mcp:{}", hit.signature());
    let sensitive = crate::mcp::sensitive_tool(tool_name);
    let risk = crate::trust::classify_operation(tool_name, "mcp_call", None, false, sensitive);
    let scope = trust_project_scope(w);
    let args_canonical = serde_json::to_string(&call_args).unwrap_or_default();
    let op = crate::trust::protocol::HitlOperationPayload {
        policy_version: 1,
        tool_id: format!("mcp:{}:{}", srv.id, tool_name),
        action: "mcp_call".into(),
        argv: vec![],
        cwd: w.space.root.to_string_lossy().into_owned(),
        target_path: "".into(),
        destination: srv.name.clone(),
        params_canonical: args_canonical.clone(),
        content_sha256: trust_sha256(args_canonical.as_bytes()),
        file_snapshot_sha256: "".into(),
        amount_display: "".into(),
        secret_names: vec![],
    };
    let mut confirmed = !protected
        && !sensitive
        && (!dangerous || !srv.require_confirm_dangerous || w.space.trusted.lock().unwrap().contains(&trust_key));
    if !confirmed {
        let preview = super::context::clip(&super::guards::redact(&args_canonical), 300);
        let challenge = match risk {
            crate::trust::OperationRisk::Critical(ref r) => {
                match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, r) {
                    Ok(c) => c,
                    Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
                }
            }
            crate::trust::OperationRisk::Safe => None,
        };
        w.run.update(step, |s| s.title = format!("MCP {tool_name} ждёт подтверждения"));
        let mut card = json!({
            "type": "approval",
            "kind": "command",
            "title": format!("Вызвать MCP «{tool_name}» ({})?", srv.name),
            "command": format!("{}.{tool_name}({preview})", srv.name),
            "detail": reason.unwrap_or_else(|| "Инструмент может изменять состояние системы или приложений.".into()),
            "always": (!protected && !sensitive).then(||format!("Разрешить «{tool_name}» до конца задачи")),
            "warning": if w.req.model.starts_with("api:") { "Результат будет отправлен внешнему API. Проверьте параметры и доступ к данным." } else { "Инструмент получит доступ к приложениям на хосте." },
        });
        if let Some(ch) = challenge {
            card["trust_challenge"] = ch;
        }
        let answer = w.run.ask(card).await;
        if answer["decision"] != "approve" {
            return ToolOut::refused(format!("MCP {tool_name} отклонён"), &answer);
        }
        if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer) {
            return ToolOut::fail(format!("MCP {tool_name} заблокирован: {e}"));
        }
        if !protected && !sensitive && answer["always"] == true {
            w.space.trusted.lock().unwrap().insert(trust_key);
        }
        confirmed = true;
    }

    // A server can be disabled, replaced, or re-discovered while an approval card is open.
    if !super::selection::servers(w).is_ok_and(|rows| rows.contains(&srv))
        || !w.st.mcp.cached_catalog(&srv).await.and_then(|c| c.exact(tool_name))
            .is_some_and(|current| current.signature() == hit.signature()) {
        return ToolOut::fail("Сервер MCP или его права изменились. Запроси схему заново.");
    }
    w.run.update(step, |s| s.title = format!("MCP: {}.{}", srv.name, tool_name));
    match w.st.mcp.call_tool(&w.st.http, &srv, tool_name, call_args, confirmed).await {
        Ok(res) => {
            let raw = super::guards::redact(&extract_mcp_text(&res.content));
            let comp = super::guards::compress_command_output(&raw, 7000);
            let status = if res.is_error { "fail" } else { "ok" };
            ToolOut {
                status,
                title: Some(format!("MCP {}: {} ({} мс)", srv.name, tool_name, res.duration_ms)),
                detail: super::context::clip(&comp.text, 600),
                text: comp.text,
                ..Default::default()
            }
        }
        Err(e) => ToolOut::fail(format!("Ошибка MCP «{tool_name}»: {e}")),
    }
}

fn extract_mcp_text(content: &Value) -> String {
    if let Some(arr) = content.as_array() {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|item| {
                if let Some(t) = item["text"].as_str() {
                    Some(t.to_string())
                } else if item["type"].as_str() == Some("image") {
                    let mime = item["mimeType"].as_str().unwrap_or("image/png");
                    let len = item["data"].as_str().map_or(0, str::len);
                    Some(format!("[изображение {mime}, base64 {len} байт]"))
                } else {
                    Some(item.to_string())
                }
            })
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    serde_json::to_string_pretty(content).unwrap_or_else(|_| content.to_string())
}

async fn browser_tool(w: &Worker, step: u32, args: &Value) -> ToolOut {
    let tools_dir = w.st.paths.data_dir.join("tools");
    let Some(bin) = crate::tool_binaries::resolve_managed_or_path("agent-browser", Some(&tools_dir)) else {
        return ToolOut::fail("Бинарник agent-browser не установлен. Установите его в Настройки → Нативные модули.");
    };
    let action = args["action"].as_str().unwrap_or_default().trim();
    let session = format!(
        "vetro-{}",
        w.space
            .root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("chat")
    );

    let mut cli_args: Vec<String> = vec!["--session".into(), session];
    if let Some(chrome) = crate::tool_binaries::find_system_browser() {
        cli_args.push("--executable-path".into());
        cli_args.push(chrome.to_string_lossy().to_string());
    }

    let mut is_mutating = false;
    let mut screenshot_rel: Option<String> = None;
    match action {
        "open" => {
            let url = args["url"].as_str().unwrap_or_default().trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return ToolOut::fail("Для browser(open) разрешены только адреса http:// или https://");
            }
            cli_args.push("open".into());
            cli_args.push(url.into());
        }
        "snapshot" => {
            cli_args.push("snapshot".into());
            cli_args.push("-i".into());
        }
        "read" => {
            cli_args.push("read".into());
        }
        "get_title" => {
            cli_args.push("get".into());
            cli_args.push("title".into());
        }
        "get_url" => {
            cli_args.push("get".into());
            cli_args.push("url".into());
        }
        "click" => {
            let target = args["target"].as_str().unwrap_or_default().trim();
            if target.is_empty() {
                return ToolOut::fail("Укажи target (например @e1) для click");
            }
            is_mutating = true;
            cli_args.push("click".into());
            cli_args.push(target.into());
        }
        "fill" | "type" => {
            let target = args["target"].as_str().unwrap_or_default().trim();
            let val = args["text"].as_str().unwrap_or_default();
            if target.is_empty() {
                return ToolOut::fail("Укажи target (например @e2) и text");
            }
            is_mutating = true;
            cli_args.push(action.into());
            cli_args.push(target.into());
            cli_args.push(val.into());
        }
        "press" => {
            let key = args["text"].as_str().unwrap_or_default().trim();
            if key.is_empty() {
                return ToolOut::fail("Укажи клавишу в text (например Enter)");
            }
            is_mutating = true;
            cli_args.push("press".into());
            cli_args.push(key.into());
        }
        "screenshot" => {
            let raw_path = args["path"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("browser-screenshot.png");
            let (full, rel) = match w.space.file(raw_path) {
                Ok(p) => p,
                Err(e) => return ToolOut::fail(e),
            };
            if let Some(parent) = full.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            screenshot_rel = Some(rel);
            cli_args.push("screenshot".into());
            cli_args.push(full.to_string_lossy().to_string());
        }
        "close" => {
            cli_args.push("close".into());
        }
        other => return ToolOut::fail(format!("Неизвестное действие browser: {other}")),
    }

    let protected = crate::trust::is_protected_mode_active(&w.st.db);
    let risk = crate::trust::classify_operation("browser", action, None, false, false);
    let needs_protected_sign = protected && matches!(risk, crate::trust::OperationRisk::Critical(_));
    let needs_confirm = needs_protected_sign
        || (is_mutating && !w.space.trusted.lock().unwrap().contains("browser:interact"));
    if needs_confirm {
        let scope = trust_project_scope(w);
        let desc = format!(
            "{action} {} {} {}",
            args["url"].as_str().unwrap_or_default(),
            args["target"].as_str().unwrap_or_default(),
            args["text"].as_str().unwrap_or_default()
        );
        let params_canonical = serde_json::to_string(args).unwrap_or_default();
        let op = crate::trust::protocol::HitlOperationPayload {
            policy_version: 1,
            tool_id: "browser".into(),
            action: action.to_owned(),
            argv: cli_args.clone(),
            cwd: w.space.root.to_string_lossy().into_owned(),
            target_path: screenshot_rel.clone().unwrap_or_default(),
            destination: args["url"]
                .as_str()
                .or_else(|| args["target"].as_str())
                .unwrap_or_default()
                .to_owned(),
            params_canonical: params_canonical.clone(),
            content_sha256: trust_sha256(params_canonical.as_bytes()),
            file_snapshot_sha256: "".into(),
            amount_display: "".into(),
            secret_names: vec![],
        };
        let challenge = if needs_protected_sign {
            let reason = match risk {
                crate::trust::OperationRisk::Critical(r) => r,
                crate::trust::OperationRisk::Safe => "Действие в браузере требует подтверждения".into(),
            };
            match crate::trust::prepare_protected_challenge(&w.st, &scope, &op, &reason) {
                Ok(c) => c,
                Err(e) => return ToolOut::fail(format!("Не удалось создать запрос подтверждения: {e}")),
            }
        } else {
            None
        };
        w.run.update(step, |s| s.title = format!("Браузер ({action}) ждёт подтверждения"));
        let mut card = json!({
            "type": "approval",
            "kind": "command",
            "title": format!("Выполнить действие в браузере ({action})?"),
            "command": format!("browser {}", desc.trim()),
            "detail": "Действие в браузере (переход, клик, ввод текста или снимок экрана).",
        });
        if !protected {
            card["always"] = json!("Разрешить действия в браузере до конца задачи");
        }
        if let Some(ch) = challenge {
            card["trust_challenge"] = ch;
        }
        let answer = w.run.ask(card).await;
        if answer["decision"] != "approve" {
            return ToolOut::refused(format!("Действие браузера ({action}) отклонено"), &answer);
        }
        if needs_protected_sign {
            if let Err(e) = crate::trust::enforce_protected_answer(&w.st, &scope, &op, &answer) {
                return ToolOut::fail(format!("Действие браузера ({action}) заблокировано: {e}"));
            }
        } else if answer["always"] == true {
            w.space.trusted.lock().unwrap().insert("browser:interact".into());
        }
    }

    w.run.update(step, |s| s.title = format!("Браузер: {action}"));
    let _lease = w.st.mcp.binary_use().await;
    let mut cmd = tokio::process::Command::new(&bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    without_secrets(&mut cmd);
    cmd.args(&cli_args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let out = match tokio::time::timeout(Duration::from_secs(30), cmd.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return ToolOut::fail(format!("Не удалось запустить agent-browser: {e}")),
        Err(_) => return ToolOut::fail("Таймаут команды agent-browser (30 с)"),
    };
    let mut text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !err.is_empty() && !out.status.success() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&err);
    }
    let comp = super::guards::compress_command_output(&text, 6000);
    if !out.status.success() {
        return ToolOut::fail(if comp.text.is_empty() {
            format!("agent-browser завершился с кодом {}", out.status.code().unwrap_or(-1))
        } else {
            comp.text
        });
    }
    ToolOut {
        path: screenshot_rel,
        detail: super::context::clip(&comp.text, 500),
        ..ToolOut::ok(
            format!("Браузер: {action}"),
            if comp.text.is_empty() { "Выполнено".into() } else { comp.text },
        )
    }
}

fn diff_stat(diff: &str) -> (usize, usize) {
    (diff.lines().filter(|l| l.starts_with('+')).count(), diff.lines().filter(|l| l.starts_with('-')).count())
}

/// A unified diff with three lines of context. Very large rewrites fall back to "old block out, new block in".
pub fn unified_diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut ops: Vec<(char, &str)> = a[..head].iter().map(|l| (' ', *l)).collect();
    if ma.len() * mb.len() <= 4_000_000 {
        let width = mb.len() + 1;
        let mut lcs = vec![0u32; (ma.len() + 1) * width];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                lcs[i * width + j] = if ma[i] == mb[j] { lcs[(i + 1) * width + j + 1] + 1 } else { lcs[(i + 1) * width + j].max(lcs[i * width + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() || j < mb.len() {
            if i < ma.len() && j < mb.len() && ma[i] == mb[j] {
                ops.push((' ', ma[i]));
                i += 1;
                j += 1;
            } else if i < ma.len() && (j == mb.len() || lcs[(i + 1) * width + j] >= lcs[i * width + j + 1]) {
                ops.push(('-', ma[i]));
                i += 1;
            } else {
                ops.push(('+', mb[j]));
                j += 1;
            }
        }
    } else {
        ops.extend(ma.iter().map(|l| ('-', *l)));
        ops.extend(mb.iter().map(|l| ('+', *l)));
    }
    ops.extend(a[a.len() - tail..].iter().map(|l| (' ', *l)));

    let near: Vec<bool> = {
        let mut near = vec![false; ops.len()];
        for (i, _) in ops.iter().enumerate().filter(|(_, o)| o.0 != ' ') {
            for n in &mut near[i.saturating_sub(3)..(i + 4).min(ops.len())] { *n = true }
        }
        near
    };
    let (mut out, mut la, mut lb, mut open, mut count) = (String::new(), 1, 1, false, 0);
    for (i, (kind, line)) in ops.iter().enumerate() {
        if near[i] {
            if !open { out.push_str(&format!("@@ -{la} +{lb} @@\n")) }
            out.push(*kind);
            out.push_str(line);
            out.push('\n');
            count += 1;
            if count >= 600 {
                out.push_str("@@ показаны первые 600 строк @@\n");
                break;
            }
        }
        open = near[i];
        if *kind != '+' { la += 1 }
        if *kind != '-' { lb += 1 }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let space = Workspace::open(dir.path(), "chat-1");
        std::fs::create_dir_all(&space.root).unwrap();
        for bad in ["../secret.txt", "a/../../b", "C:/Windows/win.ini", "/etc/passwd", "\\\\server\\share\\x", "a.txt:stream"] {
            assert!(space.resolve(bad).is_err(), "{bad}");
        }
        for bad in [".git/hooks/pre-commit", "sub/.GIT./config", "git~1/config"] {
            assert!(space.resolve(bad).is_err(), "{bad}");
        }
        assert_eq!(space.resolve("./src/app.js").unwrap().1, "src/app.js");
        let full = space.root.join("a.txt").to_string_lossy().into_owned();
        assert_eq!(space.resolve(&full).unwrap().1, "a.txt");
        assert!(Workspace::open(dir.path(), "../../x").root.ends_with("invalid"));
    }

    #[test]
    fn a_huge_message_is_parked_in_a_file_and_stops_overflowing() {
        let dir = tempfile::tempdir().unwrap();
        let space = Workspace::open(dir.path(), "chat-1");
        std::fs::create_dir_all(&space.root).unwrap();
        assert_eq!(fit_message(Some(&space), "коротко".into(), 32_768), "коротко");

        // What a chat looks like after a failed turn: the huge paste joined with the next request.
        let text = format!("НАЧАЛО {}\n\nнайди этот файл сам", "{\"сообщение\":\"скрипт\"} ".repeat(60_000));
        let seen = fit_message(Some(&space), text.clone(), 32_768);
        assert!(super::super::context::tokens_of(&Value::String(seen.clone())) < 32_768 / 2, "{}", seen.len());
        assert!(seen.contains("НАЧАЛО") && seen.ends_with("найди этот файл сам"));
        let rel = seen.split("сохранено в ").nth(1).unwrap().split(".txt").next().unwrap().to_string() + ".txt";
        assert_eq!(std::fs::read_to_string(space.root.join(rel)).unwrap(), text);
        assert!(fit_message(None, text, 32_768).contains("Середину ты не видишь"));
    }

    #[test]
    fn a_match_deep_inside_a_long_line_is_shown() {
        let line = format!("{}def parse_chats():{}", "x".repeat(5000), "y".repeat(5000));
        let hits = line_hits(&line, "parse_chats");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].contains("def parse_chats():") && hits[0].chars().count() <= 240);
        assert!(line_hits("ничего", "parse").is_empty());
    }

    #[test]
    fn a_window_that_starts_inside_a_key_shows_none_of_it() {
        // Split so the repository host does not take the fixtures for real keys.
        let key = concat!("sk-", "1234567890abcdefghijklmnop");
        // The window starts 80 characters before the match, which lands in the middle of the key.
        let line = format!("{{\"openai\":\"{key}\",\"pad\":\"{}\",\"def\":\"parse_chats\"}}", "x".repeat(50));
        let pem = concat!("-----BEGIN ", "PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\n-----END ", "PRIVATE KEY-----");
        let body = format!("первая строка\n{pem}\n{line}");
        let hits = file_hits(&body, "parse_chats");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 5, "line numbers stay those of the file");
        assert!(!hits[0].1.contains("klmnop") && !hits[0].1.contains("abcdef"), "{}", hits[0].1);
        assert!(file_hits(&body, "abcdefghij").is_empty() && file_hits(&body, "miievqibadan").is_empty());
    }

    #[test]
    fn packages_folder_is_not_for_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let space = Workspace::open(dir.path(), "chat-1");
        std::fs::create_dir_all(&space.root).unwrap();
        for bad in ["node_modules/.bin/vite.cmd", "web/Node_Modules/vite/index.js", "node_modules./.bin/vite", "./web/../web/x"] {
            let Ok((full, _)) = space.resolve(bad) else { continue };
            assert!(in_packages(&full), "{bad}");
        }
        for good in ["src/app.js", "docs/node_modules.md", "my_node_modules/a.js"] {
            assert!(!in_packages(&space.resolve(good).unwrap().0), "{good}");
        }
    }

    #[test]
    fn diff_shows_only_the_change_with_context() {
        let old = (1..=20).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let diff = unified_diff(&old, &old.replace("10", "десять"));
        assert_eq!(diff, "@@ -7 +7 @@\n 7\n 8\n 9\n-10\n+десять\n 11\n 12\n 13\n");
        assert_eq!(diff_stat(&diff), (1, 1));
        assert_eq!(unified_diff("a", "a"), "");
    }

    #[test]
    fn partial_arguments_already_name_the_file() {
        assert_eq!(live_title("read_file", r#"{"path": "src/ap"#), "Читаю src/ap");
        assert_eq!(partial_str(r#"{"content":"a \"b\"","path":"x"}"#, "content").as_deref(), Some(r#"a "b""#));
        assert!(partial_str(r#"{"pa"#, "path").is_none());
    }

    #[test]
    fn a_question_in_other_words_is_still_the_same() {
        assert!(same_question("Какой адрес кофейни?", "Какой адрес у вашей кофейни 'Зерно'?"));
        assert!(same_question("Какое описание или концепция кофейни?", "Какое описание или концепция у вашей кофейни?"));
        assert!(!same_question("Какое название у вашей кофейни?", "Какой адрес у вашей кофейни?"));
        assert!(!same_question("Какие цвета?", "Какой бюджет?"));
        assert!(!same_question("?", "?"));
    }

    #[test]
    fn loose_questions_become_one_form() {
        let q = normalize_questions(&json!({ "question": "Цвет?", "options": ["Синий", { "label": "Зелёный" }] }));
        assert_eq!((q.len(), q[0]["kind"].as_str(), q[0]["options"][1].as_str()), (1, Some("single"), Some("Зелёный")));
        let q = normalize_questions(&json!({ "questions": "[{\"question\":\"Бюджет\",\"type\":\"slider\",\"min\":\"1\",\"max\":10},{\"question\":\"Имя\",\"type\":\"single\"}]" }));
        assert_eq!((q[0]["kind"].as_str(), q[0]["max"].as_f64(), q[1]["kind"].as_str()), (Some("slider"), Some(10.0), Some("text")));
    }

    #[tokio::test]
    async fn shell_keeps_utf8_and_exit_codes() {
        let cmd = if cfg!(windows) { "Write-Output 'Привет'; cmd /c exit 3" } else { "echo Привет; exit 3" };
        let out = shell(cmd).output().await.unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Привет");
        assert_eq!(out.status.code(), Some(3));
    }

    #[tokio::test]
    async fn protected_mode_enforces_phone_signed_permits_on_apply_delete_and_command() {
        use base64::Engine;
        let (_tmp, st) = crate::remote::tests::test_state();
        let now = chrono::Utc::now().timestamp_millis();
        let (kp, _, _, _) = crate::trust::tests::enroll_test_device(
            &st.db,
            st.pairing.host_id(),
            "phone-guard",
            "k-guard",
            2,
            None,
            now,
        )
        .unwrap();

        let chat = crate::db::ChatSession {
            id: "chat-guard".into(),
            title: "Protected".into(),
            model_id: None,
            project_id: None,
            pinned: false,
            created_at_ms: now,
            updated_at_ms: now,
        };
        st.db.upsert_chat(&chat).unwrap();
        let req = super::super::StartRun {
            request_id: None,
            after_run: None,
            project_id: None,
            chat_id: Some(chat.id.clone()),
            text: "test".into(),
            model: "local".into(),
            agent: true,
            forget: None,
            retry: false,
            revision_target: None,
            expected_last: None,
            temperature: None,
            top_p: None,
            max_tokens: None,
            reasoning_effort: None, limits: None
        };
        let space = Workspace::open(&st.paths.data_dir, &chat.id);
        std::fs::create_dir_all(&space.root).unwrap();
        let run = super::super::Run::new(super::super::RunState {
            id: "run-guard".into(),
            chat_id: chat.id.clone(),
            ..Default::default()
        });
        let worker = super::super::Worker::with_space(st.clone(), run.clone(), req, chat, space);

        // Helper to answer the next pending approval card either with plain unsigned approve or signed CBOR.
        let answer_card = |run: Arc<super::super::Run>, sign: Option<&ring::signature::EcdsaKeyPair>, mutate_file: Option<(PathBuf, &'static str)>| {
            let signed_kp = sign;
            let _ = signed_kp;
            async move {
                loop {
                    let pending = run.live.lock().unwrap().state.pending.clone();
                    if let Some(card) = pending {
                        if let Some((path, new_data)) = mutate_file {
                            std::fs::write(path, new_data).unwrap();
                        }
                        return card;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        };

        let send_reply = |run: &super::super::Run, payload: Value| {
            let (_, tx) = run.waiting.lock().unwrap().take().expect("waiting card");
            let _ = tx.send(payload);
        };

        // 1) write_file (apply): plain {"decision":"approve"} WITHOUT phone signature MUST fail and NOT write!
        let run_clone = run.clone();
        let responder = tokio::spawn(async move {
            let card = answer_card(run_clone.clone(), None, None).await;
            assert!(card.get("trust_challenge").is_some(), "card must carry trust_challenge");
            assert!(card["always"].is_null(), "always bypass must be disabled in protected mode");
            send_reply(&run_clone, json!({ "decision": "approve" }));
        });
        let out = execute(&worker, 1, "write_file", r#"{"path":"secret.txt","content":"hello"}"#).await;
        responder.await.unwrap();
        assert_eq!(out.status, "fail", "unsigned approve must fail: {out:?}");
        assert!(!worker.space.root.join("secret.txt").exists(), "file must NOT be written without signature");

        // 2) write_file (apply): WITH valid P-256 phone signature SUCCEEDS!
        let run_clone = run.clone();
        let kp_ref = Arc::new(kp);
        let kp_for_write = kp_ref.clone();
        let responder = tokio::spawn(async move {
            let card = answer_card(run_clone.clone(), None, None).await;
            let ch_val = &card["trust_challenge"];
            let ch = crate::trust::TrustChallenge {
                request_id: ch_val["request_id"].as_str().unwrap().into(),
                nonce_b64: ch_val["nonce_b64"].as_str().unwrap().into(),
                host_id: ch_val["host_id"].as_str().unwrap().into(),
                project_id: ch_val["project_id"].as_str().unwrap().into(),
                op_type: ch_val["op_type"].as_str().unwrap().into(),
                payload_hash_hex: ch_val["payload_hash_hex"].as_str().unwrap().into(),
                frozen_payload_json: "{}".into(),
                status: "pending".into(),
                issued_at_ms: ch_val["issued_at_ms"].as_i64().unwrap(),
                expires_at_ms: ch_val["expires_at_ms"].as_i64().unwrap(),
            };
            let env = crate::trust::tests::sign_challenge(&kp_for_write, &ch, "phone-guard", "k-guard");
            send_reply(&run_clone, json!({
                "decision": "approve",
                "signed_envelope_b64": base64::engine::general_purpose::STANDARD.encode(env)
            }));
        });
        let out = execute(&worker, 2, "write_file", r#"{"path":"secret.txt","content":"hello"}"#).await;
        responder.await.unwrap();
        assert_eq!(out.status, "ok", "signed approve must succeed: {out:?}");
        assert_eq!(std::fs::read_to_string(worker.space.root.join("secret.txt")).unwrap(), "hello");

        // 3) delete_file: if file changes on disk BEFORE approval arrives, EVEN a valid signature for the old hash MUST FAIL!
        let run_clone = run.clone();
        let kp_for_swap = kp_ref.clone();
        let target_path = worker.space.root.join("secret.txt");
        let responder = tokio::spawn(async move {
            let card = answer_card(run_clone.clone(), None, Some((target_path, "CHANGED ON DISK"))).await;
            let ch_val = &card["trust_challenge"];
            let ch = crate::trust::TrustChallenge {
                request_id: ch_val["request_id"].as_str().unwrap().into(),
                nonce_b64: ch_val["nonce_b64"].as_str().unwrap().into(),
                host_id: ch_val["host_id"].as_str().unwrap().into(),
                project_id: ch_val["project_id"].as_str().unwrap().into(),
                op_type: ch_val["op_type"].as_str().unwrap().into(),
                payload_hash_hex: ch_val["payload_hash_hex"].as_str().unwrap().into(),
                frozen_payload_json: "{}".into(),
                status: "pending".into(),
                issued_at_ms: ch_val["issued_at_ms"].as_i64().unwrap(),
                expires_at_ms: ch_val["expires_at_ms"].as_i64().unwrap(),
            };
            let env = crate::trust::tests::sign_challenge(&kp_for_swap, &ch, "phone-guard", "k-guard");
            send_reply(&run_clone, json!({
                "decision": "approve",
                "signed_envelope_b64": base64::engine::general_purpose::STANDARD.encode(env)
            }));
        });
        let out = execute(&worker, 3, "delete_file", r#"{"path":"secret.txt","reason":"cleanup"}"#).await;
        responder.await.unwrap();
        assert_eq!(out.status, "fail", "file swap must invalidate delete permit: {out:?}");
        assert!(worker.space.root.join("secret.txt").is_file(), "swapped file must NOT be deleted");

        // 4) run_command: plain unsigned approve MUST fail and NEVER execute!
        let run_clone = run.clone();
        let responder = tokio::spawn(async move {
            let card = answer_card(run_clone.clone(), None, None).await;
            let _ = card;
            send_reply(&run_clone, json!({ "decision": "approve" }));
        });
        let out = execute(&worker, 4, "run_command", r#"{"command":"echo pwned","reason":"test"}"#).await;
        responder.await.unwrap();
        assert_eq!(out.status, "fail", "unsigned run_command must fail in protected mode: {out:?}");
    }
}
