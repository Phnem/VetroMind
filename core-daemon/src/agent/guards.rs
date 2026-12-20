//! Встроенные локальные защитные и оптимизирующие слои агента (без внешних зависимостей и облака):
//! 1. Детерминированный компрессор вывода терминала и MCP (идея Chisle / RTK):
//!    срезает ANSI-коды, прогресс-бары `\r`, дубли строк и шум успешных тестов, сохраняя ошибки и итоги.
//! 2. Оффлайн-анализатор безопасности кода и утечек секретов (идея Layer 1 из security-guidance):
//!    мгновенно предупреждает агента при `write_file`/`edit_file` об опасных паттернах и живых ключах,
//!    никогда не выводя сами значения секретов.

use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressedOutput {
    pub text: String,
    pub compressed: bool,
    pub raw_chars: usize,
    pub out_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityWarning {
    pub rule: &'static str,
    pub line: usize,
    pub message: &'static str,
    pub is_secret: bool,
}

/// Удаляет ANSI escape-последовательности (CSI/OSC) и кадры перезаписи прогресс-баров `\r`.
pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1B {
            if i + 1 < bytes.len() {
                match bytes[i + 1] {
                    // CSI: ESC [ ... final byte 0x40..=0x7E
                    b'[' => {
                        i += 2;
                        while i < bytes.len() && !(0x40..=0x7E).contains(&bytes[i]) {
                            i += 1;
                        }
                        if i < bytes.len() {
                            i += 1;
                        }
                        continue;
                    }
                    // OSC: ESC ] ... BEL (0x07) or ST (ESC \)
                    b']' => {
                        i += 2;
                        while i < bytes.len() {
                            if bytes[i] == 0x07 {
                                i += 1;
                                break;
                            }
                            if bytes[i] == 0x1B && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                                i += 2;
                                break;
                            }
                            i += 1;
                        }
                        continue;
                    }
                    _ => {
                        i += 2;
                        continue;
                    }
                }
            }
        }
        // Safe UTF-8 char step
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    // Handle bare '\r' progress-bar redraws inside lines (keep only final frame of each line).
    let mut cleaned = String::with_capacity(out.len());
    for (idx, line) in out.split('\n').enumerate() {
        if idx > 0 {
            cleaned.push('\n');
        }
        let line_no_crlf = line.strip_suffix('\r').unwrap_or(line);
        if let Some((_, last_frame)) = line_no_crlf.rsplit_once('\r') {
            cleaned.push_str(last_frame);
        } else {
            cleaned.push_str(line_no_crlf);
        }
    }
    cleaned
}

fn is_low_signal_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return false;
    }
    let low = t.to_ascii_lowercase();
    // Never treat error/failure/warning lines as low-signal.
    if ["error", "fail", "panic", "exception", "traceback", "warn", "denied", "refused", "fatal"]
        .iter()
        .any(|k| low.contains(k))
    {
        return false;
    }
    // Verbose build / test passing noise
    (t.starts_with("test ") && t.ends_with(" ... ok"))
        || t.starts_with("✓ ")
        || t.starts_with("✔ ")
        || t.starts_with("PASS ")
        || t.starts_with("   Compiling ")
        || t.starts_with(" Downloading ")
        || t.starts_with("  Downloaded ")
        || t.starts_with("    Checking ")
        || t.starts_with("      Adding ")
        || t.starts_with("    Updating ")
        || (t.starts_with("> Task :") && t.ends_with("UP-TO-DATE"))
        || (t.starts_with("> Task :") && t.ends_with("FROM-CACHE"))
}

/// Сжимает шумный вывод терминальных команд, сохраняя ошибки, паники и итоги.
pub fn compress_command_output(raw: &str, max_chars: usize) -> CompressedOutput {
    let raw_chars = raw.chars().count();
    let stripped = strip_ansi(raw);

    // 1. Collapse consecutive duplicate lines.
    let mut deduped: Vec<String> = Vec::new();
    let mut prev: Option<&str> = None;
    let mut repeat_count: usize = 0;
    for line in stripped.lines() {
        if prev == Some(line) {
            repeat_count += 1;
        } else {
            if repeat_count > 0 {
                deduped.push(format!("  … (строка повторена ещё {repeat_count} раз)"));
                repeat_count = 0;
            }
            deduped.push(line.to_string());
            prev = Some(line);
        }
    }
    if repeat_count > 0 {
        deduped.push(format!("  … (строка повторена ещё {repeat_count} раз)"));
    }

    let joined = deduped.join("\n");
    let joined_chars = joined.chars().count();
    if joined_chars <= max_chars {
        let compressed = joined_chars + 40 < raw_chars || stripped.len() + 20 < raw.len();
        return CompressedOutput {
            out_chars: joined_chars,
            text: joined,
            compressed,
            raw_chars,
        };
    }

    // 2. Output still exceeds budget: elide verbose passing/compile noise first.
    let mut filtered: Vec<String> = Vec::new();
    let mut skipped_noise: usize = 0;
    for line in &deduped {
        if is_low_signal_line(line) {
            skipped_noise += 1;
        } else {
            if skipped_noise >= 3 {
                filtered.push(format!("… [свёрнуто {skipped_noise} однотипных строк прогресса/успешных тестов] …"));
            }
            skipped_noise = 0;
            filtered.push(line.clone());
        }
    }
    if skipped_noise >= 3 {
        filtered.push(format!("… [свёрнуто {skipped_noise} однотипных строк прогресса/успешных тестов] …"));
    }

    let filtered_text = filtered.join("\n");
    let final_text = if filtered_text.chars().count() <= max_chars {
        filtered_text
    } else {
        // Keep head (1/3) and tail (2/3) since errors and test summaries sit at the end.
        let total = filtered_text.chars().count();
        let head = max_chars / 3;
        let tail = max_chars.saturating_sub(head);
        let a: String = filtered_text.chars().take(head).collect();
        let b: String = filtered_text.chars().skip(total - tail).collect();
        format!("{a}\n… [пропущено {} символов] …\n{b}", total - max_chars)
    };
    let out_chars = final_text.chars().count();
    CompressedOutput {
        text: final_text,
        compressed: true,
        raw_chars,
        out_chars,
    }
}

fn is_code_or_config_file(rel_path: &str) -> bool {
    let low = rel_path.to_ascii_lowercase();
    let name = low.rsplit('/').next().unwrap_or(&low);
    if matches!(name, "dockerfile" | "makefile" | ".htaccess" | "nginx.conf" | "web.config") {
        return true;
    }
    let ext = name.rsplit('.').next().unwrap_or_default();
    matches!(
        ext,
        "rs" | "kt" | "kts" | "java" | "py" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs"
            | "go" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs" | "php" | "rb" | "swift"
            | "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd"
            | "html" | "htm" | "vue" | "svelte" | "sql"
            | "yml" | "yaml" | "json" | "toml" | "env" | "conf" | "cfg" | "ini" | "tf"
    )
}

fn looks_like_placeholder(val: &str) -> bool {
    let low = val.to_ascii_lowercase();
    ["example", "your_", "placeholder", "dummy", "changeme", "replace", "test_key", "fake", "xxxx", "000000", "123456"]
        .iter()
        .any(|p| low.contains(p))
}

/// Сканирует содержимое файла на опасные паттерны и живые ключи (без вывода самих секретов).
pub fn scan_written_code(rel_path: &str, content: &str) -> Vec<SecurityWarning> {
    if !is_code_or_config_file(rel_path) {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    let mut seen_rules: HashSet<&'static str> = HashSet::new();
    let ext = rel_path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();

    let mut push = |rule: &'static str, line: usize, message: &'static str, is_secret: bool| {
        if seen_rules.insert(rule) {
            warnings.push(SecurityWarning {
                rule,
                line,
                message,
                is_secret,
            });
        }
    };

    for (idx, raw_line) in content.lines().enumerate() {
        let ln = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let low = line.to_ascii_lowercase();

        // --- 1. Live secret & private key detection (never echo the value!) ---
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
            push("secret_private_key", ln, "Обнаружен приватный PEM-ключ в файле. Удали его и храни в системном хранилище/переменных окружения.", true);
        }
        if contains_prefixed_token(line, "AKIA", 20, true) {
            push("secret_aws_key", ln, "Похоже на живой AWS Access Key ID (AKIA...). Не храни ключи в коде.", true);
        }
        if contains_prefixed_token(line, "sk-ant-", 24, false) {
            push("secret_anthropic", ln, "Обнаружен API-ключ Anthropic (sk-ant-...). Перенеси его в переменные окружения.", true);
        }
        if contains_prefixed_token(line, "sk-proj-", 24, false) || contains_prefixed_token(line, "sk_live_", 20, false) {
            push("secret_api_live", ln, "Обнаружен живой секретный ключ (OpenAI/Stripe). Удали его из кода.", true);
        }
        if contains_prefixed_token(line, "ghp_", 24, false)
            || contains_prefixed_token(line, "gho_", 24, false)
            || contains_prefixed_token(line, "github_pat_", 24, false)
        {
            push("secret_github", ln, "Обнаружен токен GitHub. Никогда не сохраняй токены в исходниках.", true);
        }
        if contains_prefixed_token(line, "AIza", 35, false) {
            push("secret_google_api", ln, "Похоже на ключ Google API (AIza...). Убери его в окружение/секреты.", true);
        }
        if contains_prefixed_token(line, "xoxb-", 20, false) || contains_prefixed_token(line, "xoxp-", 20, false) {
            push("secret_slack", ln, "Обнаружен токен Slack (xoxb-/xoxp-). Не храни его в коде.", true);
        }
        if contains_prefixed_token(line, "hf_", 24, false) {
            push("secret_hf", ln, "Обнаружен токен Hugging Face (hf_...). Используй системное хранилище.", true);
        }

        // Skip comment lines for code vulnerability rules below.
        if line.starts_with("//") || line.starts_with('#') || line.starts_with("/*") || line.starts_with('*') {
            continue;
        }

        // --- 2. Injection / XSS / Deserialization / TLS bypass rules ---
        if matches!(ext.as_str(), "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "html" | "htm" | "vue" | "svelte") {
            if line.contains(".innerHTML") || line.contains(".outerHTML") || line.contains("document.write(") {
                push("xss_dom_sink", ln, "Использование innerHTML/outerHTML/document.write: риск XSS. Предпочитай textContent или безопасную санитизацию.", false);
            }
            if line.contains("dangerouslySetInnerHTML") {
                push("xss_react_dangerous", ln, "dangerouslySetInnerHTML: убедись, что HTML санитизирован (например DOMPurify), иначе риск XSS.", false);
            }
            if line.contains("eval(") || line.contains("new Function(") {
                push("js_eval", ln, "Динамическое выполнение кода через eval/new Function: риск инъекции.", false);
            }
        }

        if ext == "py" {
            if line.contains("yaml.load(") && !line.contains("SafeLoader") && !line.contains("CSafeLoader") {
                push("py_yaml_load", ln, "yaml.load() без SafeLoader позволяет выполнение произвольного кода. Используй yaml.safe_load().", false);
            }
            if line.contains("pickle.load(") || line.contains("pickle.loads(") {
                push("py_pickle", ln, "pickle.load(s) небезопасен для недоверенных данных (RCE). Используй JSON/MessagePack.", false);
            }
            if line.contains("torch.load(") && low.contains("weights_only=false") {
                push("py_torch_load", ln, "torch.load(..., weights_only=False) выполняет pickle-код. Используй weights_only=True или safetensors.", false);
            }
            if line.contains("shell=True") || line.contains("os.system(") {
                push("py_shell_injection", ln, "Вызов команды через shell=True / os.system: риск инъекции команд. Передавай список аргументов.", false);
            }
            if line.contains("eval(") || line.contains("exec(") {
                push("py_eval_exec", ln, "eval()/exec() в Python: избегай на пользовательском вводе.", false);
            }
        }

        // TLS / SSH verification bypass (any language/script)
        if low.contains("verify=false")
            || low.contains("insecureskipverify")
            || low.contains("danger_accept_invalid_certs(true)")
            || low.contains("rejectunauthorized: false")
            || low.contains("node_tls_reject_unauthorized=0")
            || (low.contains("curl ") && (low.contains(" -k ") || low.contains(" --insecure")))
        {
            push("tls_verify_disabled", ln, "Отключена проверка TLS-сертификата (риск MITM).", false);
        }
        if low.contains("stricthostkeychecking=no") {
            push("ssh_hostkey_disabled", ln, "Отключена проверка ключа SSH-хоста (StrictHostKeyChecking=no).", false);
        }
        if low.contains("chmod 777") || low.contains("chmod -r 777") {
            push("chmod_777", ln, "Права 777 открывают запись всем локальным пользователям; используй минимальные права (например 755/600).", false);
        }
        // SQL string interpolation heuristic
        if (low.contains("select ") || low.contains("delete from ") || low.contains("update ") || low.contains("insert into "))
            && (line.contains("f\"SELECT") || line.contains("f'SELECT") || line.contains("format!(\"SELECT") || line.contains("${"))
        {
            push("sql_interpolation", ln, "Интерполяция строк в SQL-запросе: риск SQL-инъекции. Используй параметризованные запросы (? / $1).", false);
        }
    }

    warnings
}

fn contains_prefixed_token(line: &str, prefix: &str, min_total_len: usize, upper_alnum_only: bool) -> bool {
    let mut rest = line;
    while let Some(pos) = rest.find(prefix) {
        let candidate = &rest[pos..];
        let tok: String = candidate
            .chars()
            .take_while(|c| {
                if upper_alnum_only {
                    c.is_ascii_uppercase() || c.is_ascii_digit()
                } else {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
                }
            })
            .collect();
        if tok.len() >= min_total_len && !looks_like_placeholder(&tok) {
            return true;
        }
        rest = &rest[pos + prefix.len()..];
    }
    false
}

pub fn format_security_warnings(warnings: &[SecurityWarning]) -> String {
    if warnings.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n[Проверка безопасности (локальная)]:\n");
    for w in warnings.iter().take(6) {
        let tag = if w.is_secret { "СЕКРЕТ" } else { "РИСК" };
        out.push_str(&format!("- [{tag}] строка {} ({}): {}\n", w.line, w.rule, w.message));
    }
    out
}

pub(super) fn redact(text: &str) -> String {
    let mut pem = false;
    text.split('\n').map(|line| {
        pem |= line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----");
        let secret = pem || [("AKIA",20),("sk-",24),("sk_live_",20),("ghp_",24),("gho_",24),
            ("github_pat_",24),("AIza",35),("xoxb-",20),("xoxp-",20),("hf_",24)]
            .iter().any(|&(p,n)|contains_prefixed_token(line,p,n,p=="AKIA"));
        if line.contains("-----END ") && line.contains("PRIVATE KEY-----") { pem=false; }
        if secret { "[секрет скрыт]" } else { line }
    }).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_collapses_noisy_command_output() {
        let mut raw = String::from("\x1b[32mCompiling foo v0.1\x1b[0m\n");
        for i in 0..80 {
            raw.push_str(&format!("test suite::case_{i} ... ok\n"));
        }
        raw.push_str("line_dup\nline_dup\nline_dup\n");
        raw.push_str("\x1b[31merror[E0308]: mismatched types\x1b[0m\n");
        let res = compress_command_output(&raw, 600);
        assert!(res.compressed);
        assert!(!res.text.contains("\x1b["));
        assert!(res.text.contains("error[E0308]: mismatched types"));
        assert!(res.text.contains("свёрнуто"));
        assert!(res.out_chars < raw.len() / 2);
    }

    #[test]
    fn detects_code_vulnerabilities_and_secrets_without_leaking_values() {
        let fake_aws = format!("{}{}", "AKIA", "IOSFODNN7REALKEY");
        let fake_gh = format!("{}{}", "ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz987654");
        let code = format!(
            "import yaml, pickle\n\
             data = yaml.load(user_input)\n\
             obj = pickle.loads(blob)\n\
             AWS = \"{fake_aws}\"\n\
             GH = \"{fake_gh}\"\n"
        );
        let warns = scan_written_code("app.py", &code);
        assert!(warns.iter().any(|w| w.rule == "py_yaml_load"));
        assert!(warns.iter().any(|w| w.rule == "py_pickle"));
        assert!(warns.iter().any(|w| w.rule == "secret_aws_key" && w.is_secret));
        assert!(warns.iter().any(|w| w.rule == "secret_github" && w.is_secret));

        let formatted = format_security_warnings(&warns);
        assert!(!formatted.contains(&fake_aws), "must never echo raw AWS secret");
        assert!(!formatted.contains(&fake_gh), "must never echo raw GitHub token");
    }

    #[test]
    fn redact_multiline() {
        let data = redact("ok\n-----BEGIN PRIVATE KEY-----\nhidden\n-----END PRIVATE KEY-----\nhf_abc123abc123abc123abc123abc123\nok");
        assert!(!data.contains("hidden") && !data.contains("abc123") && data.ends_with("ok"));
    }

    #[test]
    fn detects_js_xss_and_tls_bypass() {
        let js = "el.innerHTML = userInput;\nfetch(u); // ok\nprocess.env.NODE_TLS_REJECT_UNAUTHORIZED=0;\n";
        let warns = scan_written_code("ui.ts", js);
        assert!(warns.iter().any(|w| w.rule == "xss_dom_sink"));
        assert!(warns.iter().any(|w| w.rule == "tls_verify_disabled"));
    }
}
