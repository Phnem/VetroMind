//! Tools of the agent and the folder they work in. Every chat owns one folder; file tools cannot leave it.
//! A command could, so commands and deletions always wait for the user's decision on a card, and so does a
//! change to a file that was there before this run.

use super::Worker;
use crate::api::AppState;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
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
    /// Files whose further edits the user accepted for the rest of this run.
    trusted: Mutex<HashSet<String>>,
}

pub fn valid_space(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Workspace {
    pub fn open(data_dir: &Path, chat_id: &str) -> Self {
        let id = if valid_space(chat_id) { chat_id } else { "invalid" };
        Self { root: data_dir.join("workspaces").join(id), trusted: Mutex::default() }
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
                Component::Normal(p) => clean.push(p),
                _ => return Err(refuse()),
            }
        }
        let full = self.root.join(&clean);
        // A link inside the folder must not lead out of it.
        let existing = full.ancestors().find(|p| p.exists());
        if let (Some(existing), Ok(root)) = (existing, self.root.canonicalize()) {
            if existing.starts_with(&self.root) && !existing.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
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
        walk(&self.root, &self.root, &mut out);
        out
    }

    /// Files that really appeared or changed on disk since `before`, whatever the model claims it did.
    pub fn changed(&self, before: &std::collections::HashMap<String, (u64, u128)>) -> Vec<FileInfo> {
        self.listing().into_iter().filter(|f| before.get(&f.path) != Some(&(f.size, f.modified))).take(60).collect()
    }

    pub fn drop_if_empty(&self) {
        // Removes only an empty directory.
        let _ = std::fs::remove_dir(&self.root);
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
                let target = space.root.join("uploads").join(&name);
                let copied = target.exists() || std::fs::create_dir_all(space.root.join("uploads")).is_ok()
                    && crate::media::data_path(id).is_ok_and(|from| std::fs::copy(from, &target).is_ok());
                out.push_str(&if copied { format!("[приложен файл uploads/{name}]") } else { format!("[вложение {name} недоступно]") });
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

    fn ok(title: String, text: String) -> Self {
        Self { text, status: "ok", title: Some(title), ..Default::default() }
    }

    fn refused(title: String, answer: &Value) -> Self {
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

pub fn definitions(st: &AppState, agent: bool) -> Vec<Value> {
    if !agent {
        return vec![];
    }
    let path = json!({ "type": "string", "description": "Путь относительно рабочей папки" });
    let mut out = vec![
        tool("list_files", "Показать файлы рабочей папки.", json!({ "path": path }), &[]),
        tool("read_file", "Прочитать текстовый файл целиком или по строкам.", json!({ "path": path, "start_line": { "type": "integer" }, "end_line": { "type": "integer" } }), &["path"]),
        tool("write_file", "Создать файл или полностью заменить его содержимое.", json!({ "path": path, "content": { "type": "string", "description": "Полное содержимое файла" } }), &["path", "content"]),
        tool("edit_file", "Заменить фрагмент файла. old_text должен встречаться ровно один раз.", json!({ "path": path, "old_text": { "type": "string" }, "new_text": { "type": "string" } }), &["path", "old_text", "new_text"]),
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
    ];
    if st.db.load_settings().is_ok_and(|s| s.module_web_search_enabled) {
        out.push(tool("web_search", "Найти страницы в интернете.", json!({ "query": { "type": "string" } }), &["query"]));
        out.push(tool("web_fetch", "Прочитать страницу по адресу.", json!({ "url": { "type": "string" } }), &["url"]));
    }
    out
}

pub fn kind_of(name: &str) -> &'static str {
    match name {
        "read_file" => "read",
        "list_files" => "list",
        "search_files" => "search",
        "write_file" => "write",
        "edit_file" => "edit",
        "delete_file" => "delete",
        "run_command" => "command",
        "ask_user" => "ask",
        "web_search" | "web_fetch" => "web",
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
        "read_file" => format!("Читаю {path}"),
        "delete_file" => format!("Удаление {path}"),
        "list_files" => "Смотрю файлы".into(),
        "search_files" => format!("Ищу «{}»", partial_str(args, "query").unwrap_or_default()),
        "run_command" => format!("Команда: {}", partial_str(args, "command").unwrap_or_default()),
        "ask_user" => "Готовлю вопросы".into(),
        "web_search" => format!("Ищу в сети «{}»", partial_str(args, "query").unwrap_or_default()),
        "web_fetch" => format!("Открываю {}", partial_str(args, "url").unwrap_or_default()),
        other => other.to_string(),
    }
}

pub async fn execute(w: &Worker, step: u32, name: &str, raw_args: &str) -> ToolOut {
    let args: Value = match serde_json::from_str(if raw_args.trim().is_empty() { "{}" } else { raw_args }) {
        Ok(v @ Value::Object(_)) => v,
        _ => return ToolOut::fail("Аргументы инструмента не являются корректным JSON-объектом. Повтори вызов."),
    };
    let text = |key: &str| args[key].as_str().unwrap_or_default().to_string();
    if let Err(e) = std::fs::create_dir_all(&w.space.root) {
        return ToolOut::fail(format!("Не удалось создать рабочую папку: {e}"));
    }
    match name {
        "list_files" => {
            let (_, prefix) = match w.space.resolve(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            let files: Vec<_> = w.space.listing().into_iter().filter(|f| prefix.is_empty() || f.path == prefix || f.path.starts_with(&format!("{prefix}/"))).collect();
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
        "delete_file" => {
            let (full, rel) = match w.space.file(&text("path")) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
            if !full.is_file() {
                return ToolOut::fail(format!("Файла {rel} нет"));
            }
            w.run.update(step, |s| s.title = format!("Удаление {rel} ждёт подтверждения"));
            let answer = w.run.ask(json!({ "type": "approval", "kind": "delete", "title": format!("Удалить {rel}?"), "detail": text("reason"), "path": rel, "warning": "Файл будет удалён без возможности восстановления." })).await;
            if answer["decision"] != "approve" {
                return ToolOut::refused(format!("Удаление {rel} отклонено"), &answer);
            }
            match std::fs::remove_file(&full) {
                Ok(()) => ToolOut { path: Some(rel.clone()), ..ToolOut::ok(format!("Удалён {rel}"), "Файл удалён".into()) },
                Err(e) => ToolOut::fail(format!("Не удалось удалить {rel}: {e}")),
            }
        }
        "run_command" => run_command(w, step, &args).await,
        "ask_user" => ask_user(w, step, &args).await,
        "web_search" | "web_fetch" => web(w, name, &args).await,
        other => ToolOut::fail(format!("Инструмента {other} нет")),
    }
}

fn read_file(w: &Worker, args: &Value) -> ToolOut {
    let (full, rel) = match w.space.file(args["path"].as_str().unwrap_or_default()) { Ok(p) => p, Err(e) => return ToolOut::fail(e) };
    let bytes = match std::fs::metadata(&full) {
        Ok(m) if m.len() > MAX_FILE as u64 => return ToolOut::fail(format!("Файл {rel} больше 2 МБ")),
        Ok(m) if m.is_file() => std::fs::read(&full).unwrap_or_default(),
        _ => return ToolOut::fail(format!("Файла {rel} нет. Посмотри список через list_files")),
    };
    let Ok(body) = String::from_utf8(bytes) else { return ToolOut::fail(format!("{rel} не текстовый файл")) };
    let total = body.lines().count();
    let int = |key: &str| args[key].as_u64().or_else(|| args[key].as_str().and_then(|s| s.parse().ok())).map(|n| n as usize);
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
        for (i, line) in body.lines().enumerate().filter(|(_, l)| l.to_lowercase().contains(&needle)) {
            hits.push(format!("{}:{}: {}", f.path, i + 1, line.trim().chars().take(200).collect::<String>()));
            if hits.len() >= 60 { break }
        }
    }
    ToolOut::ok(format!("Поиск «{query}»: совпадений {}", hits.len()), if hits.is_empty() { "Совпадений нет".into() } else { hits.join("\n") })
}

/// npm puts `node_modules/.bin` before everything else, so a file there would run under the name of a known tool.
/// Packages get there only through npm or a command the user has confirmed.
fn in_packages(full: &Path) -> bool {
    let named = |p: &Path| p.components().any(|c| c.as_os_str().to_string_lossy().trim_end_matches(['.', ' ']).eq_ignore_ascii_case("node_modules"));
    named(full) || full.ancestors().find(|p| p.exists()).and_then(|p| p.canonicalize().ok()).is_some_and(|p| named(&p))
}

async fn apply(w: &Worker, step: u32, full: PathBuf, rel: String, next: String, whole: bool) -> ToolOut {
    if in_packages(&full) {
        return ToolOut::fail("В node_modules писать нельзя: пакеты ставит npm. Добавь зависимость в package.json");
    }
    if next.len() > MAX_FILE {
        return ToolOut::fail("Файл больше 2 МБ");
    }
    let old = std::fs::read(&full).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let diff = unified_diff(old.as_deref().unwrap_or_default(), &next);
    if old.as_deref() == Some(next.as_str()) {
        return ToolOut::ok(format!("{rel} без изменений"), "Содержимое уже такое".into());
    }
    let (plus, minus) = diff_stat(&diff);
    // A file that existed before this run belongs to the user: show the change first.
    if old.is_some() && w.before.contains_key(&rel) && !w.space.trusted.lock().unwrap().contains(&rel) {
        w.run.update(step, |s| s.title = format!("Правка {rel} ждёт подтверждения"));
        let answer = w.run.ask(json!({
            "type": "approval", "kind": "edit", "title": format!("Изменить {rel}?"),
            "detail": format!("+{plus} −{minus}"), "path": rel, "diff": diff, "always": "Принимать правки этого файла до конца задачи",
        })).await;
        if answer["decision"] != "approve" {
            return ToolOut { diff: Some(diff), path: Some(rel.clone()), ..ToolOut::refused(format!("Правка {rel} отклонена"), &answer) };
        }
        if answer["always"] == true {
            w.space.trusted.lock().unwrap().insert(rel.clone());
        }
    }
    let written = full.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&full, &next));
    if let Err(e) = written {
        return ToolOut::fail(format!("Не удалось записать {rel}: {e}"));
    }
    let title = if old.is_none() { format!("Создан {rel} · {}", size_text(next.len())) } else { format!("Изменён {rel} · +{plus} −{minus}") };
    ToolOut {
        path: Some(rel.clone()),
        diff: old.is_some().then_some(diff),
        ..ToolOut::ok(title, format!("Файл {rel} {}, {} байт", if whole { "записан" } else { "изменён" }, next.len()))
    }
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
    w.run.update(step, |s| s.title = format!("Команда ждёт подтверждения: {short}"));
    let answer = w.run.ask(json!({
        "type": "approval", "kind": "command", "title": "Выполнить команду?", "command": command,
        "detail": args["reason"].as_str().unwrap_or_default(), "cwd": w.space.root.to_string_lossy(),
        "warning": "Команда выполняется с правами вашего пользователя и может выйти за пределы рабочей папки.",
    })).await;
    if answer["decision"] != "approve" {
        return ToolOut::refused(format!("Команда отклонена: {short}"), &answer);
    }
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
    let shown = super::context::clip(text.trim(), 3000);
    ToolOut {
        status: if out.status.success() { "ok" } else { "fail" },
        title: Some(format!("{}: {short}", if out.status.success() { "Выполнено" } else { "Ошибка" })),
        detail: if shown.is_empty() { format!("Код {code}, вывода нет") } else { shown },
        text: format!("Код завершения: {code}\n{}", if text.trim().is_empty() { "(вывода нет)" } else { text.trim() }),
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
    let answer = w.run.ask(json!({ "type": "ask", "title": title, "questions": questions })).await;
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
        assert_eq!(space.resolve("./src/app.js").unwrap().1, "src/app.js");
        let full = space.root.join("a.txt").to_string_lossy().into_owned();
        assert_eq!(space.resolve(&full).unwrap().1, "a.txt");
        assert!(Workspace::open(dir.path(), "../../x").root.ends_with("invalid"));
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
}
