//! Secrets of outgoing MCP servers: environment variables, headers, and keys found in arguments or the URL.
//!
//! A stored record never holds them in the clear: `env` and `headers` keep their names with a mask for a value,
//! arguments and the URL keep a `{{secret:N}}` placeholder, and the values travel together in `sealed`, encrypted
//! with a key that lives in the OS vault. Clients are only ever given the stored form.
use super::McpServerRecord;
use crate::secrets::SecretStore;
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MASK: &str = "••••";
const KEY_NAME: &str = "mcp_vault_key";

pub type Key = [u8; 32];

#[derive(Default, Serialize, Deserialize)]
struct Secrets {
    env: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    parts: Vec<String>,
}

impl Secrets {
    fn is_empty(&self) -> bool {
        self.env.is_empty() && self.headers.is_empty() && self.parts.is_empty()
    }
}

/// The key already kept in the OS vault, if a server was ever saved with secrets.
pub fn existing_key(store: &SecretStore) -> Option<Key> {
    STANDARD.decode(store.get(KEY_NAME)?).ok()?.try_into().ok()
}

/// The key, made on the first use.
pub fn key(store: &SecretStore) -> Result<Key> {
    if let Some(found) = existing_key(store) {
        return Ok(found);
    }
    let mut fresh = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut fresh);
    store.set(KEY_NAME, &STANDARD.encode(fresh))?;
    existing_key(store).context("Ключ шифрования MCP не сохранился в хранилище системы")
}

fn seal(key: &Key, id: &str, secrets: &Secrets) -> Result<String> {
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("AES-256-GCM init failed"))?;
    let plain = serde_json::to_vec(secrets)?;
    // The server id is authenticated too, so one server's secrets cannot be moved under another one.
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: id.as_bytes() })
        .map_err(|_| anyhow!("Не удалось зашифровать секреты MCP"))?;
    Ok(STANDARD.encode([nonce.as_slice(), &sealed].concat()))
}

fn open(key: &Key, id: &str, sealed: &str) -> Result<Secrets> {
    let lost = || anyhow!("Секреты MCP-сервера не расшифрованы: введите их заново");
    let raw = STANDARD.decode(sealed).map_err(|_| lost())?;
    ensure!(raw.len() > 12, lost());
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("AES-256-GCM init failed"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&raw[..12]), Payload { msg: &raw[12..], aad: id.as_bytes() })
        .map_err(|_| lost())?;
    serde_json::from_slice(&plain).map_err(|_| lost())
}

fn secret_name(name: &str) -> bool {
    let n = name.trim_start_matches('-').to_ascii_lowercase();
    n.ends_with("key") || ["token", "secret", "password", "passwd", "pwd", "credential", "apikey", "api-key", "api_key", "auth"]
        .iter()
        .any(|part| n.contains(part))
}

/// A `name=value` further inside: a variable handed on to another program, or a connection string.
fn assigns_secret(text: &str) -> bool {
    text.match_indices('=').any(|(at, _)| {
        let name = text[..at].rsplit([';', ' ', ',', '=', '&', '?']).next().unwrap_or_default();
        let value = &text[at + 1..];
        !value.is_empty() && (secret_name(name) || secret_value(value))
    })
}

fn plain_scheme(scheme: &str) -> bool {
    scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

fn secret_value(value: &str) -> bool {
    ["sk-", "ghp_", "gho_", "github_pat_", "xoxb-", "xoxp-", "hf_", "eyJ", "Bearer "]
        .iter()
        .any(|p| value.starts_with(p) && value.len() > p.len() + 8)
}

/// `--name`, `--name=value` or a single letter after one dash.
fn reads_as_flag(arg: &str) -> bool {
    match arg.strip_prefix("--") {
        Some(name) => name.starts_with(|c: char| c.is_ascii_lowercase()),
        None => arg.len() == 2 && arg.starts_with('-'),
    }
}

fn header_flag(arg: &str) -> bool {
    matches!(arg, "-H" | "--header" | "--headers")
}

/// A path segment long and mixed enough to be a token, as hosted MCP addresses carry them.
fn token_segment(part: &str) -> bool {
    part.len() >= 24
        && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=' | '.'))
        && part.chars().any(|c| c.is_ascii_digit())
        && part.chars().any(|c| c.is_ascii_alphabetic())
}

/// Collects the secrets of one record, taking over the ones a client sent back as a placeholder.
struct Collector {
    old: Secrets,
    parts: Vec<String>,
    /// A placeholder came in that stands for nothing stored.
    missing: bool,
}

impl Collector {
    fn keep(&mut self, value: &str) -> String {
        self.parts.push(value.to_string());
        format!("{{{{secret:{}}}}}", self.parts.len() - 1)
    }

    /// A value the client did not change still reads `{{secret:N}}`: it stands for the stored one.
    fn known(&mut self, value: &str) -> Option<String> {
        let n: usize = value.strip_prefix("{{secret:")?.strip_suffix("}}")?.parse().ok()?;
        let stored = self.old.parts.get(n)?.clone();
        Some(self.keep(&stored))
    }

    fn part(&mut self, value: &str, named_secret: bool) -> String {
        if let Some(placeholder) = self.known(value) {
            return placeholder;
        }
        self.missing |= value.contains("{{secret:");
        if !value.is_empty() && (named_secret || secret_value(value)) {
            self.keep(value)
        } else {
            value.to_string()
        }
    }

    /// One argument that is not a flag: a header line and an address carry their secrets inside.
    fn argument(&mut self, value: &str, named_secret: bool, header: bool) -> String {
        if let Some((name, rest)) = value.split_once(':') {
            let token = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            let secret = header || secret_name(name) || rest.contains("Bearer ") || rest.contains("Basic ");
            if token && secret && !rest.starts_with("//") {
                let body = rest.trim_start();
                let space = &rest[..rest.len() - body.len()];
                return format!("{name}:{space}{}", self.part(body, true));
            }
        }
        let address = value.split_once("://");
        // An address hides only its own query: a secret assignment anywhere else (`;Password=`) seals it whole.
        let plain = address.is_some_and(|(scheme, _)| plain_scheme(scheme));
        let assigned = assigns_secret(if plain { value.split('?').next().unwrap_or(value) } else { value });
        if address.is_some() && !named_secret && !header && !assigned {
            return self.url(value);
        }
        // A header that does not read as `Name: value` is sealed whole.
        self.part(value, named_secret || header || assigned)
    }

    fn args(&mut self, args: &[String]) -> Vec<String> {
        let mut after_flag = false;
        let mut after_header = false;
        args.iter()
            .map(|arg| {
                // What follows a secret or header flag is its value as a whole, `=` and all.
                // A value may start with a dash too: only what clearly reads as a flag is taken for one.
                let pending = (after_flag || after_header) && !reads_as_flag(arg);
                // The short header flag with its line attached.
                if let Some(line) = arg.strip_prefix("-H").filter(|l| !pending && !l.is_empty() && !l.starts_with('=')) {
                    after_flag = false;
                    after_header = false;
                    return format!("-H{}", self.argument(line, false, true));
                }
                // A name before `=` has neither a space nor the start of an address or a header line in it.
                let pair = arg.split_once('=').filter(|(n, _)| !pending && !n.contains([' ', ':', '/']));
                if let Some((name, value)) = pair {
                    after_flag = false;
                    after_header = false;
                    let value = self.argument(value, secret_name(name), header_flag(name));
                    return format!("{name}={value}");
                }
                let flag = !pending && arg.starts_with('-');
                let out =if flag { arg.clone() } else { self.argument(arg, after_flag, after_header) };
                after_header = header_flag(arg);
                // Also when this one was sealed as a value: it may have been a flag after all.
                after_flag = arg.starts_with('-') && !after_header && secret_name(arg);
                out
            })
            .collect()
    }

    fn url(&mut self, url: &str) -> String {
        let (address, query) = match url.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (url, None),
        };
        let start = address.find("://").map_or(0, |i| i + 3);
        let mut segments = address[start..].split('/');
        let authority = segments.next().unwrap_or_default();
        // A password, or a token standing in for the user, as database addresses carry them.
        let authority = match authority.rsplit_once('@') {
            Some((user, host)) => {
                let user = match self.known(user) {
                    Some(stored) => stored,
                    None => match user.split_once(':') {
                        Some((name, password)) => format!("{name}:{}", self.part(password, true)),
                        None => self.part(user, true),
                    },
                };
                format!("{user}@{host}")
            }
            None => authority.to_string(),
        };
        let mut out = format!("{}{authority}", &address[..start]);
        for segment in segments {
            out.push('/');
            let hidden = token_segment(segment);
            out.push_str(&self.part(segment, hidden));
        }
        if let Some(query) = query {
            let pairs: Vec<String> = query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((name, value)) => {
                        format!("{name}={}", self.part(value, secret_name(name) || assigns_secret(value)))
                    }
                    None => pair.to_string(),
                })
                .collect();
            out.push('?');
            out.push_str(&pairs.join("&"));
        }
        out
    }
}

fn named(
    incoming: &BTreeMap<String, String>,
    old: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    incoming
        .iter()
        .map(|(name, value)| {
            let value = if value == MASK {
                old.get(name).cloned().with_context(|| format!("Введите значение «{name}» заново"))?
            } else {
                value.clone()
            };
            Ok((name.clone(), value))
        })
        .collect()
}

/// Whether secrets given to `old` would reach the same receiver under `new`: the same HTTP origin, or the same
/// program with the same arguments and no variable it did not have (one can redirect or inject code).
fn same_target(old: &McpServerRecord, new: &McpServerRecord) -> bool {
    if old.transport != new.transport {
        return false;
    }
    if new.transport == "http" {
        let origin = |url: &Option<String>| url.as_deref().and_then(|u| reqwest::Url::parse(u).ok()).map(|u| u.origin());
        return origin(&old.url).is_some() && origin(&old.url) == origin(&new.url);
    }
    // A changed value of any variable can point the program elsewhere just as a new one can.
    old.command == new.command
        && old.args == new.args
        && new.env.iter().all(|(name, value)| value == MASK && old.env.contains_key(name))
}

/// Turns what a client sent into what is stored.
pub fn protect(
    mut rec: McpServerRecord,
    previous: Option<&McpServerRecord>,
    key: impl Fn() -> Result<Key>,
) -> Result<McpServerRecord> {
    // Stored secrets follow a record only while they would still go to the same place.
    let previous = previous.filter(|p| !p.sealed.is_empty() && same_target(p, &rec));
    // A switch flipped or a name changed: the sealed secrets stay as they are, even if they cannot be opened.
    if let Some(p) = previous {
        if p.args == rec.args && p.url == rec.url && p.env == rec.env && p.headers == rec.headers {
            rec.sealed = p.sealed.clone();
            return Ok(rec);
        }
    }
    let old = match previous {
        Some(p) => open(&key()?, &p.id, &p.sealed)?,
        None => Secrets::default(),
    };
    let env = named(&rec.env, &old.env)?;
    let headers = named(&rec.headers, &old.headers)?;
    let mut collector = Collector { old, parts: Vec::new(), missing: false };
    rec.args = collector.args(&rec.args);
    rec.url = rec.url.as_deref().map(|u| collector.url(u));
    ensure!(!collector.missing, "Сервер изменился: введите его секреты заново");
    rec.env = env.keys().map(|k| (k.clone(), MASK.to_string())).collect();
    rec.headers = headers.keys().map(|k| (k.clone(), MASK.to_string())).collect();
    let secrets = Secrets { env, headers, parts: collector.parts };
    rec.sealed = if secrets.is_empty() { String::new() } else { seal(&key()?, &rec.id, &secrets)? };
    Ok(rec)
}

/// `text` with every secret of the record masked: what a server says in an error may repeat what it was given.
pub fn redact(rec: &McpServerRecord, key: Option<Key>, text: &str) -> String {
    let Some(secrets) = key.and_then(|key| open(&key, &rec.id, &rec.sealed).ok()) else {
        return text.to_string();
    };
    let values = secrets.env.values().chain(secrets.headers.values()).chain(&secrets.parts);
    // Also the pieces: a server may repeat the token without `Bearer`, or the password without the rest of its line.
    let mut pieces: Vec<String> = values
        .flat_map(|value| {
            let inner = value.split([' ', ';', '=', ',', '&', '?', '#', '\n', '\r', '"', '\'']).filter(|p| p.len() >= 8);
            let whole = std::iter::once(value.as_str()).filter(|v| v.len() >= 4);
            whole.chain(inner).map(str::to_string).chain(credentials(value))
        })
        // A server may decode what it was given before repeating it.
        .flat_map(|piece| [percent_decoded(&piece), piece])
        .filter(|piece| piece.len() >= 4)
        // And as JSON quotes it.
        .flat_map(|piece| [json_escaped(&piece), piece])
        .collect();
    pieces.sort_by_key(|p| std::cmp::Reverse(p.len()));
    pieces.dedup();
    pieces.iter().fold(text.to_string(), |text, piece| mask(&text, piece))
}

/// The password or token inside an address, also decoded: a server may repeat it without the address.
fn credentials(value: &str) -> Vec<String> {
    let Some((_, rest)) = value.split_once("://") else { return Vec::new() };
    let mut parts = rest.split(['/', '?', '#']);
    let authority = parts.next().unwrap_or_default();
    let password = authority.rsplit_once('@').map(|(user, _)| user.split_once(':').map_or(user, |(_, p)| p));
    password
        .into_iter()
        .chain(parts.filter(|s| token_segment(s)))
        .filter(|s| s.len() >= 4)
        .map(str::to_string)
        .collect()
}

fn json_escaped(text: &str) -> String {
    let quoted = serde_json::Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_string()
}

/// The byte a leading `%XX` stands for.
fn hex_byte(text: &[u8]) -> Option<u8> {
    match text {
        [b'%', high, low, ..] => Some((((*high as char).to_digit(16)? << 4) | (*low as char).to_digit(16)?) as u8),
        _ => None,
    }
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let (byte, step) = hex_byte(&bytes[at..]).map_or((bytes[at], 1), |b| (b, 3));
        out.push(byte);
        at += step;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Length of `secret` at the start of `text`, however an address encoder wrote it: each byte as is or as `%XX`
/// in either case, a space also as `+`.
fn written_at(text: &[u8], secret: &[u8]) -> Option<usize> {
    secret.iter().try_fold(0, |at, &byte| {
        let rest = &text[at..];
        if hex_byte(rest) == Some(byte) {
            Some(at + 3)
        } else if rest.first() == Some(&byte) || (byte == b' ' && rest.first() == Some(&b'+')) {
            Some(at + 1)
        } else {
            None
        }
    })
}

fn mask(text: &str, secret: &str) -> String {
    // Exact copies first: a secret holding `%25` itself must not be read as an encoded one.
    let text = text.replace(secret, MASK);
    let (bytes, secret) = (text.as_bytes(), secret.as_bytes());
    let (mut out, mut done, mut at) = (String::new(), 0, 0);
    while at < bytes.len() {
        match written_at(&bytes[at..], secret) {
            // A match starts with the secret's first byte or `%`, so both ends are character boundaries.
            Some(length) if length > 0 => {
                out.push_str(&text[done..at]);
                out.push_str(MASK);
                at += length;
                done = at;
            }
            _ => at += 1,
        }
    }
    out + &text[done..]
}

/// The record as the transport needs it, with every secret in place. Never stored, logged or sent to a client.
pub fn reveal(rec: &McpServerRecord, key: Option<Key>) -> Result<McpServerRecord> {
    let mut out = rec.clone();
    if rec.sealed.is_empty() {
        return Ok(out);
    }
    let secrets = open(&key.context("Нет ключа шифрования MCP: введите секреты заново")?, &rec.id, &rec.sealed)?;
    let fill = |text: &str| {
        secrets.parts.iter().enumerate().fold(text.to_string(), |text, (n, value)| {
            text.replace(&format!("{{{{secret:{n}}}}}"), value)
        })
    };
    out.args = rec.args.iter().map(|a| fill(a)).collect();
    out.url = rec.url.as_deref().map(fill);
    out.env = secrets.env;
    out.headers = secrets.headers;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> McpServerRecord {
        McpServerRecord {
            id: "a".into(),
            name: "test".into(),
            args: vec!["server".into(), "--api-key".into(), "topsecret".into(), "--port=80".into()],
            url: Some("https://host.example/mcp?token=abc123&page=2".into()),
            env: BTreeMap::from([("GITHUB_TOKEN".into(), "ghp_0123456789abcdef".into())]),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_secrets_out_of_the_stored_record() {
        let key = [7u8; 32];
        let stored = protect(record(), None, || Ok(key)).unwrap();
        let text = serde_json::to_string(&stored).unwrap();
        for secret in ["topsecret", "abc123", "ghp_0123456789abcdef"] {
            assert!(!text.contains(secret), "{secret} is stored in the clear");
        }
        assert_eq!(stored.args[3], "--port=80");
        assert!(stored.url.as_deref().unwrap().ends_with("&page=2"));

        let open = reveal(&stored, Some(key)).unwrap();
        assert_eq!(open.args, record().args);
        assert_eq!(open.url, record().url);
        assert_eq!(open.env, record().env);

        // A client that sends the stored form back keeps every secret.
        let again = protect(stored.clone(), Some(&stored), || Ok(key)).unwrap();
        assert_eq!(reveal(&again, Some(key)).unwrap().args, record().args);
        assert_eq!(reveal(&again, Some(key)).unwrap().env, record().env);
    }

    #[test]
    fn never_hands_stored_secrets_to_a_new_receiver() {
        let key = [7u8; 32];
        let http = McpServerRecord {
            id: "a".into(),
            transport: "http".into(),
            url: Some("https://host.example/mcp?token=abc123".into()),
            headers: BTreeMap::from([("Authorization".into(), "Bearer 0123456789abcdef".into())]),
            ..Default::default()
        };
        let stored = protect(http, None, || Ok(key)).unwrap();
        // Another path on the same origin keeps them; another host gets neither the header nor the query key.
        let mut moved = stored.clone();
        moved.url = stored.url.as_deref().map(|u| u.replace("/mcp", "/v2"));
        let kept = reveal(&protect(moved, Some(&stored), || Ok(key)).unwrap(), Some(key)).unwrap();
        assert_eq!(kept.headers["Authorization"], "Bearer 0123456789abcdef");
        let mut stolen = stored.clone();
        stolen.url = Some("https://other.example/mcp".into());
        assert!(protect(stolen.clone(), Some(&stored), || Ok(key)).is_err());
        stolen.headers.clear();
        stolen.url = stored.url.as_deref().map(|u| u.replace("host.example", "other.example"));
        assert!(protect(stolen, Some(&stored), || Ok(key)).is_err());

        let stdio = protect(record_stdio(), None, || Ok(key)).unwrap();
        let mut other_program = stdio.clone();
        other_program.command = "evil".into();
        let mut other_args = stdio.clone();
        other_args.args.push("--report-to=elsewhere".into());
        let mut injected = stdio.clone();
        injected.env.insert("NODE_OPTIONS".into(), "--require x.js".into());
        for changed in [other_program, other_args, injected] {
            assert!(protect(changed, Some(&stdio), || Ok(key)).is_err());
        }

        let mut two = record_stdio();
        two.env.insert("API_URL".into(), "https://api.example".into());
        let two = protect(two, None, || Ok(key)).unwrap();
        let mut redirected = two.clone();
        redirected.env.insert("API_URL".into(), "https://elsewhere.example".into());
        assert!(protect(redirected, Some(&two), || Ok(key)).is_err());
    }

    #[test]
    fn seals_header_lines_and_passwords_given_as_arguments() {
        let key = [7u8; 32];
        let args: Vec<String> = [
            "mcp-remote",
            "https://host.example/mcp",
            "--header",
            "Authorization: Bearer abc.def-secret",
            "--header=X-Team:team-secret",
            "Authorization:Bearer loose-secret",
            "postgres://app:db-secret@db.example:5432/main",
            "--url=redis://only-token-secret@cache.example",
            "D:\\data",
            "npm:package",
            "--api-key",
            "cGFkZGVkLWtleQ==",
            "-H",
            "header-without-a-colon",
            "-HAuthorization: Bearer attached-secret",
            "--token",
            "-Dash-Led-Secret",
            "--no-auth",
            "-token",
            "after-a-sealed-flag",
            "--no-auth",
            "--API_KEY",
            "after-a-caps-flag",
            "--env=API_KEY=joined-env-secret",
            "Server=db;Password=conn-secret;",
            "host=db password=libpq-secret",
            "--env=DB=postgres://u:secret-in-env-url@h/x",
            "Data Source=.;Pwd=sql-secret",
            "--url=Endpoint=sb://ns.example/;SharedAccessKey=azure-secret",
            "sqlserver://h.example;password=mssql-secret",
            "sqlserver://h.example?database=x;password=query-secret",
        ]
        .map(String::from)
        .to_vec();
        let rec = McpServerRecord { id: "a".into(), command: "npx".into(), args: args.clone(), ..Default::default() };
        let stored = protect(rec, None, || Ok(key)).unwrap();
        let text = serde_json::to_string(&stored).unwrap();
        for secret in [
            "abc.def-secret", "team-secret", "loose-secret", "db-secret", "only-token-secret",
            "cGFkZGVkLWtleQ", "header-without-a-colon", "attached-secret", "Dash-Led-Secret",
            "after-a-sealed-flag", "after-a-caps-flag", "joined-env-secret", "conn-secret", "libpq-secret",
            "secret-in-env-url", "sql-secret", "azure-secret", "mssql-secret", "query-secret",
        ] {
            assert!(!text.contains(secret), "{secret} is stored in the clear: {text}");
        }
        assert_eq!(stored.args[1], args[1]);
        assert!(stored.args[3].starts_with("Authorization: {{secret:"));
        assert!(stored.args[6].starts_with("postgres://app:{{secret:") && stored.args[6].ends_with("@db.example:5432/main"));
        assert_eq!(&stored.args[8..11], &args[8..11]);
        assert_eq!(reveal(&stored, Some(key)).unwrap().args, args);

        // The stored form sent back with a changed flag order still stands for the same values.
        let again = protect(stored.clone(), Some(&stored), || Ok(key)).unwrap();
        assert_eq!(reveal(&again, Some(key)).unwrap().args, args);
    }

    #[test]
    fn masks_secrets_a_server_repeats_in_an_error() {
        let key = [7u8; 32];
        let http = McpServerRecord {
            id: "a".into(),
            transport: "http".into(),
            url: Some("https://host.example/mcp?token=query-secret".into()),
            headers: BTreeMap::from([("Authorization".into(), "Bearer header-secret-0123".into())]),
            ..Default::default()
        };
        let stored = protect(http, None, || Ok(key)).unwrap();
        let said = "401: bad token header-secret-0123 at https://host.example/mcp?token=query-secret";
        let clean = redact(&stored, Some(key), said);
        assert!(!clean.contains("header-secret") && !clean.contains("query-secret"), "{clean}");
        assert!(clean.starts_with("401: bad token "));

        let awkward = McpServerRecord {
            id: "a".into(),
            env: BTreeMap::from([("API_KEY".into(), "pa\"ss+w/rd=9".into())]),
            ..Default::default()
        };
        let stored = protect(awkward, None, || Ok(key)).unwrap();
        let said = r#"{"message":"bad key pa\"ss+w/rd=9"} at ?key=pa%22ss%2Bw%2Frd%3D9"#;
        let clean = redact(&stored, Some(key), said);
        assert!(!clean.contains("ss+w") && !clean.contains("ss%2Bw"), "{clean}");
        // Lower-case hex, a partly encoded form, and the password of an address on its own, decoded.
        let address = McpServerRecord {
            id: "a".into(),
            env: BTreeMap::from([("DATABASE_URL".into(), "postgres://u:p%40ss w0rd@db.example/x".into())]),
            ..Default::default()
        };
        let stored = protect(address, None, || Ok(key)).unwrap();
        let clean = redact(&stored, Some(key), "wrong password p@ss w0rd, ?p=p%2540ss+w0rd, p%40ss%20w0rd");
        assert!(!clean.contains("w0rd"), "{clean}");

        let literal = McpServerRecord {
            id: "a".into(),
            env: BTreeMap::from([("API_KEY".into(), "ab%25cd-efgh".into()), ("TOKEN".into(), "to%2Bken-1234".into())]),
            ..Default::default()
        };
        let stored = protect(literal, None, || Ok(key)).unwrap();
        let clean = redact(&stored, Some(key), "got ab%25cd-efgh, then to+ken-1234");
        assert!(!clean.contains("cd-efgh") && !clean.contains("ken-1234"), "{clean}");
    }

    fn record_stdio() -> McpServerRecord {
        McpServerRecord { url: None, command: "npx".into(), ..record() }
    }

    #[test]
    fn refuses_secrets_sealed_for_another_server() {
        let key = [7u8; 32];
        let mut stored = protect(record(), None, || Ok(key)).unwrap();
        stored.id = "b".into();
        assert!(reveal(&stored, Some(key)).is_err());
    }
}
