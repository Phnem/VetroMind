//! Secret detection & redaction barrier producing `SanitizedText`.
//!
//! Raw secret values must never reach local or cloud models, KV cache, prewarm, chat history,
//! drafts, search index, reports, workspace snapshots, logs, or telemetry.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretFinding {
    pub start: usize,
    pub end: usize,
    pub suggested_var: String,
    pub kind: String,
    pub confidence: String,
}

/// One-time user exclusion ("This is not a key") bound strictly to `(revision, start, end)`.
/// Never stores the raw secret text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RevisionExclusion {
    pub revision: u64,
    pub start: usize,
    pub end: usize,
}

/// Type-level proof that text has passed through the secret redaction barrier.
/// Inner string is private so unverified raw text cannot be smuggled past consumers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SanitizedText(String);

impl SanitizedText {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    /// Scans `input` and replaces all detected secrets (except active revision exclusions)
    /// with `{{SECRET:VAR_NAME}}`.
    pub fn redact(input: &str, revision: u64, exclusions: &[RevisionExclusion]) -> (Self, Vec<SecretFinding>) {
        let findings = scan_text(input, revision, exclusions);
        if findings.is_empty() {
            return (Self(input.to_owned()), findings);
        }
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        for f in &findings {
            if f.start >= cursor && f.end <= input.len() {
                out.push_str(&input[cursor..f.start]);
                out.push_str(&format!("{{{{SECRET:{}}}}}", f.suggested_var));
                cursor = f.end;
            }
        }
        out.push_str(&input[cursor..]);
        (Self(out), findings)
    }

    /// Convenience redaction for logs, history, MCP output, and model messages with zero exclusions.
    pub fn from_untrusted(input: &str) -> (Self, Vec<SecretFinding>) {
        Self::redact(input, 0, &[])
    }
}

pub fn shannon_entropy(s: &str) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0u32; 256];
    let bytes = s.as_bytes();
    for &b in bytes {
        counts[b as usize] += 1;
    }
    let len = bytes.len() as f64;
    let mut h = 0.0f64;
    for &c in &counts {
        if c > 0 {
            let p = f64::from(c) / len;
            h -= p * p.log2();
        }
    }
    h
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b[8] == b'-'
        && b[13] == b'-'
        && b[18] == b'-'
        && b[23] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
}

fn is_pure_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=')
}

fn is_placeholder(s: &str) -> bool {
    s.starts_with("{{SECRET:") && s.ends_with("}}")
}

fn sanitize_var_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .map(|c| c.to_ascii_uppercase())
        .take(48)
        .collect();
    if cleaned.is_empty() || cleaned.as_bytes()[0].is_ascii_digit() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn infer_var_from_context(prefix_window: &str, default_name: &str) -> String {
    let low = prefix_window.to_ascii_lowercase();
    if low.contains("cloudflare") {
        return "CLOUDFLARE_API_TOKEN".into();
    }
    if low.contains("openai") {
        return "OPENAI_API_KEY".into();
    }
    if low.contains("anthropic") || low.contains("claude") {
        return "ANTHROPIC_API_KEY".into();
    }
    if low.contains("github") {
        return "GITHUB_TOKEN".into();
    }
    if low.contains("openrouter") {
        return "OPENROUTER_API_KEY".into();
    }
    if low.contains("stripe") {
        return "STRIPE_API_KEY".into();
    }
    default_name.to_owned()
}

fn has_secret_keyword(window: &str) -> bool {
    let low = window.to_ascii_lowercase();
    ["api", "token", "key", "secret", "pass", "auth", "bearer", "credential", "private"]
        .iter()
        .any(|kw| low.contains(kw))
}

/// Scans `input` (supporting large documents via chunked boundary-safe scanning) and returns
/// non-overlapping sorted findings.
pub fn scan_text(input: &str, revision: u64, exclusions: &[RevisionExclusion]) -> Vec<SecretFinding> {
    if input.is_empty() {
        return Vec::new();
    }
    // For huge inputs (> 512 KiB), scan in overlapping 256 KiB windows to bound latency/memory.
    const CHUNK: usize = 256 * 1024;
    const OVERLAP: usize = 4096;
    if input.len() > CHUNK * 2 {
        let mut all = Vec::new();
        let mut offset = 0usize;
        while offset < input.len() {
            let mut end = (offset + CHUNK).min(input.len());
            while end < input.len() && !input.is_char_boundary(end) {
                end += 1;
            }
            let slice = &input[offset..end];
            for mut f in scan_slice(slice) {
                f.start += offset;
                f.end += offset;
                all.push(f);
            }
            if end == input.len() {
                break;
            }
            let mut next = end.saturating_sub(OVERLAP);
            while next < end && !input.is_char_boundary(next) {
                next += 1;
            }
            offset = next;
        }
        return merge_and_filter(all, revision, exclusions);
    }

    let raw = scan_slice(input);
    merge_and_filter(raw, revision, exclusions)
}

fn scan_slice(input: &str) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    let bytes = input.as_bytes();

    // 1. PEM private keys (multi-line or partial paste starting with -----BEGIN ... PRIVATE KEY-----)
    let mut search_from = 0usize;
    while let Some(rel) = input[search_from..].find("-----BEGIN ") {
        let start = search_from + rel;
        let rest = &input[start..];
        let header_end = rest.find("-----").map(|i| i + 5);
        if let Some(line_end) = rest.find('\n').or(header_end) {
            let header = &rest[..line_end];
            if header.contains("PRIVATE KEY-----") {
                let end = if let Some(close) = rest.find("-----END ") {
                    let after_close = &rest[close..];
                    if let Some(tail) = after_close.find("PRIVATE KEY-----") {
                        start + close + tail + "PRIVATE KEY-----".len()
                    } else {
                        input.len()
                    }
                } else {
                    // Partial PEM paste: mask through end of contiguous base64/text block.
                    input.len()
                };
                findings.push(SecretFinding {
                    start,
                    end,
                    suggested_var: "PRIVATE_KEY_PEM".into(),
                    kind: "pem_private_key".into(),
                    confidence: "high".into(),
                });
                search_from = end;
                continue;
            }
        }
        search_from = start + 11;
    }

    // 2. URL credentials: scheme://user:password@host
    let mut u_from = 0usize;
    while let Some(rel) = input[u_from..].find("://") {
        let scheme_pos = u_from + rel;
        let after = scheme_pos + 3;
        let rest = &input[after..];
        let limit = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')'))
            .unwrap_or(rest.len());
        let authority_and_path = &rest[..limit];
        let authority = authority_and_path.split('/').next().unwrap_or("");
        if let Some(at) = authority.rfind('@') {
            let userinfo = &authority[..at];
            if let Some(colon) = userinfo.find(':') {
                let pass = &userinfo[colon + 1..];
                if !pass.is_empty() && !is_placeholder(pass) {
                    let pass_start = after + colon + 1;
                    let pass_end = after + at;
                    findings.push(SecretFinding {
                        start: pass_start,
                        end: pass_end,
                        suggested_var: "URL_PASSWORD".into(),
                        kind: "url_password".into(),
                        confidence: "high".into(),
                    });
                }
            }
        }
        u_from = after;
    }

    // 3. KEY=value or "KEY": "value" assignments (including quotes & whitespace)
    for (line_offset, line) in line_offsets(input) {
        if let Some((var_raw, val_start_in_line, val_end_in_line)) = parse_kv_line(line) {
            let val = &line[val_start_in_line..val_end_in_line];
            if val.len() >= 8
                && !is_placeholder(val)
                && !is_uuid(val)
                && has_secret_keyword(var_raw)
                && !val.eq_ignore_ascii_case("true")
                && !val.eq_ignore_ascii_case("false")
                && !val.eq_ignore_ascii_case("none")
                && !val.eq_ignore_ascii_case("null")
                && !val.starts_with("http://")
                && !val.starts_with("https://")
            {
                let ent = shannon_entropy(val);
                let prefixed = match_known_prefix(val).is_some();
                if prefixed || (val.len() >= 12 && ent >= 3.0) {
                    findings.push(SecretFinding {
                        start: line_offset + val_start_in_line,
                        end: line_offset + val_end_in_line,
                        suggested_var: sanitize_var_name(var_raw, "SECRET_VALUE"),
                        kind: "kv_assignment".into(),
                        confidence: if prefixed { "high" } else { "medium" }.into(),
                    });
                }
            }
        }
    }

    // 4. Token-level signatures (sk-, sk-ant-, ghp_, AKIA, AIza, xoxb-, JWT) & Shannon entropy
    let mut i = 0usize;
    while i < bytes.len() {
        if !is_token_char(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_token_char(bytes[i]) {
            i += 1;
        }
        let end = i;
        let mut start = start;
        let mut tok = &input[start..end];
        // Handle inline `key=secret_value` inside logs/URLs (not trailing base64 `==` padding).
        if let Some(eq) = tok.find('=') {
            let rhs = &tok[eq + 1..];
            if !rhs.is_empty() && !rhs.bytes().all(|b| b == b'=') && find_prefixed(&tok[..eq]).is_none() {
                start += eq + 1;
                tok = rhs;
            }
        }
        if tok.len() < 16 || is_placeholder(tok) {
            continue;
        }
        // Check if inside {{SECRET:...}} placeholder
        // `ends_with` and not a slice: nine bytes back can be the middle of a Cyrillic letter.
        if input[..start].ends_with("{{SECRET:") {
            continue;
        }

        let ctx_start = start.saturating_sub(64);
        let mut safe_ctx = ctx_start;
        while safe_ctx < start && !input.is_char_boundary(safe_ctx) {
            safe_ctx += 1;
        }
        let ctx_before = &input[safe_ctx..start];

        if let Some((from, (kind, default_var))) = find_prefixed(tok) {
            // Everything after a key goes with it: a second key or its secret half may follow a `/`.
            let to = tok.trim_end_matches(['.', '/', '+', '=']).len();
            // So does a long run before it, when the text says this is a secret.
            let from = if from >= 20 && has_secret_keyword(ctx_before) { 0 } else { from };
            findings.push(SecretFinding {
                start: start + from,
                end: start + to,
                suggested_var: infer_var_from_context(ctx_before, default_var),
                kind: kind.into(),
                confidence: "high".into(),
            });
            continue;
        }

        // JWT: header.payload.signature starting with eyJ
        let trimmed = tok.trim_end_matches(['.', '/', '+', '=']);
        if is_jwt(trimmed) {
            findings.push(SecretFinding {
                start,
                end: start + trimmed.len(),
                suggested_var: "JWT_TOKEN".into(),
                kind: "jwt".into(),
                confidence: "high".into(),
            });
            continue;
        }

        // High-entropy token (20+ chars) near a secret keyword, excluding UUIDs and bare hex hashes
        // unless explicitly adjacent to a secret keyword and not a git/sha digest context.
        if tok.len() >= 20 && !is_uuid(tok) && has_secret_keyword(ctx_before) {
            let ent = shannon_entropy(tok);
            let threshold = if tok.len() >= 32 { 3.8 } else { 3.6 };
            let pure_hex_ok = !is_pure_hex(tok) || (tok.len() != 40 && tok.len() != 64);
            if ent >= threshold && pure_hex_ok {
                findings.push(SecretFinding {
                    start,
                    end,
                    suggested_var: infer_var_from_context(ctx_before, "API_SECRET"),
                    kind: "high_entropy".into(),
                    confidence: "medium".into(),
                });
            }
        }
    }

    findings
}

/// Where the first known key starts on a boundary inside `tok` (`…/sk-…`, `host.ghp_…`). The key
/// is matched without what follows it, so a sentence's full stop does not hide it.
fn find_prefixed(tok: &str) -> Option<(usize, (&'static str, &'static str))> {
    let bytes = tok.as_bytes();
    (0..bytes.len())
        .filter(|&i| i == 0 || matches!(bytes[i - 1], b'/' | b'.' | b'+' | b'='))
        .find_map(|i| {
            let len = bytes[i..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                .count();
            match_known_prefix(&tok[i..i + len])
                .or_else(|| match_known_prefix(&tok[i..]))
                .map(|hit| (i, hit))
        })
}

fn match_known_prefix(tok: &str) -> Option<(&'static str, &'static str)> {
    if tok.starts_with("sk-ant-") && tok.len() >= 20 {
        return Some(("anthropic_key", "ANTHROPIC_API_KEY"));
    }
    if tok.starts_with("sk-or-") && tok.len() >= 20 {
        return Some(("openrouter_key", "OPENROUTER_API_KEY"));
    }
    if (tok.starts_with("sk-proj-") || tok.starts_with("sk-svcacct-") || tok.starts_with("sk-"))
        && tok.len() >= 20
        && tok[3..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Some(("openai_key", "OPENAI_API_KEY"));
    }
    if (tok.starts_with("ghp_")
        || tok.starts_with("gho_")
        || tok.starts_with("ghu_")
        || tok.starts_with("ghs_")
        || tok.starts_with("github_pat_"))
        && tok.len() >= 20
    {
        return Some(("github_token", "GITHUB_TOKEN"));
    }
    if tok.starts_with("AKIA")
        && tok.len() == 20
        && tok[4..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Some(("aws_access_key", "AWS_ACCESS_KEY_ID"));
    }
    if tok.starts_with("AIza") && tok.len() >= 30 {
        return Some(("google_api_key", "GOOGLE_API_KEY"));
    }
    if (tok.starts_with("xoxb-")
        || tok.starts_with("xoxp-")
        || tok.starts_with("xoxa-")
        || tok.starts_with("xoxr-")
        || tok.starts_with("xoxs-"))
        && tok.len() >= 20
    {
        return Some(("slack_token", "SLACK_BOT_TOKEN"));
    }
    None
}

fn is_jwt(tok: &str) -> bool {
    let mut parts = tok.split('.');
    let (Some(h), Some(p), Some(s), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    h.starts_with("eyJ")
        && h.len() >= 10
        && p.starts_with("eyJ")
        && p.len() >= 10
        && s.len() >= 10
        && [h, p, s]
            .iter()
            .all(|seg| seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

fn line_offsets(input: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    for line in input.split('\n') {
        let trimmed = line.strip_suffix('\r').unwrap_or(line);
        out.push((pos, trimmed));
        pos += line.len() + 1;
    }
    out
}

fn parse_kv_line(line: &str) -> Option<(&str, usize, usize)> {
    let bytes = line.as_bytes();
    let sep = bytes.iter().position(|&b| b == b'=' || b == b':')?;
    let lhs = line[..sep].trim().trim_start_matches("export ").trim();
    let lhs = lhs.trim_matches(['"', '\'', '`']);
    if lhs.is_empty()
        || lhs.len() > 64
        || !lhs
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let mut val_start = sep + 1;
    while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
        val_start += 1;
    }
    if val_start >= bytes.len() {
        return None;
    }
    let quote = match bytes[val_start] {
        b'"' | b'\'' | b'`' => {
            let q = bytes[val_start];
            val_start += 1;
            Some(q)
        }
        _ => None,
    };
    let val_end = if let Some(q) = quote {
        line[val_start..]
            .as_bytes()
            .iter()
            .position(|&b| b == q)
            .map(|p| val_start + p)
            .unwrap_or(bytes.len())
    } else {
        line[val_start..]
            .as_bytes()
            .iter()
            .position(|&b| b.is_ascii_whitespace() || matches!(b, b',' | b';' | b')' | b'}' | b'#'))
            .map(|p| val_start + p)
            .unwrap_or(bytes.len())
    };
    (val_end > val_start).then_some((lhs, val_start, val_end))
}

fn merge_and_filter(
    mut findings: Vec<SecretFinding>,
    revision: u64,
    exclusions: &[RevisionExclusion],
) -> Vec<SecretFinding> {
    // Filter out revision-matched exclusions first.
    findings.retain(|f| {
        !exclusions
            .iter()
            .any(|ex| ex.revision == revision && ex.start == f.start && ex.end == f.end)
    });
    // Sort by start ascending, longer spans first (so PEM / full matches win over inner substrings).
    findings.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut merged: Vec<SecretFinding> = Vec::with_capacity(findings.len());
    let mut seen_ranges = HashSet::new();
    for f in findings {
        if !seen_ranges.insert((f.start, f.end)) {
            continue;
        }
        if let Some(last) = merged.last() {
            if f.start < last.end {
                continue;
            }
        }
        merged.push(f);
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_all_required_signatures_and_redacts_cleanly() {
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        // Joined at compile time so repository secret scanners do not take the fixture for a real token.
        let slack = concat!("xox", "b-123456789012-123456789012-abcdefghijklmnop");
        let sample = format!(
            "openai: sk-1234567890abcdefghijklmnop\n\
             anthropic: sk-ant-api03-abcdefghijklmnopqrstuvwxyz\n\
             gh: ghp_1234567890abcdefghijklmnopqrstuvwxyz\n\
             aws: AKIAIOSFODNN7EXAMPLE\n\
             google: AIzaSyD-1234567890abcdefghijklmno\n\
             slack: {slack}\n\
             jwt: {jwt}\n\
             url: https://admin:s3cr3tP4ss!@db.example.com/app\n\
             CLOUDFLARE_API_TOKEN=\"cf_live_8K9mP2xQ7vL4nR1tW6zB3yC5\"\n\
             -----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\n-----END PRIVATE KEY-----"
        );
        let (sanitized, findings) = SanitizedText::from_untrusted(&sample);
        assert!(findings.len() >= 10, "findings={findings:?}");
        let out = sanitized.as_str();
        for beacon in [
            "sk-1234567890abcdefghijklmnop",
            "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "ghp_1234567890abcdefghijklmnopqrstuvwxyz",
            "AKIAIOSFODNN7EXAMPLE",
            "AIzaSyD-1234567890abcdefghijklmno",
            slack,
            jwt,
            "s3cr3tP4ss!",
            "cf_live_8K9mP2xQ7vL4nR1tW6zB3yC5",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw",
        ] {
            assert!(!out.contains(beacon), "beacon leaked: {beacon}");
        }
        assert!(out.contains("{{SECRET:OPENAI_API_KEY}}"));
        assert!(out.contains("{{SECRET:CLOUDFLARE_API_TOKEN}}"));
        assert!(out.contains("{{SECRET:PRIVATE_KEY_PEM}}"));
    }

    #[test]
    fn entropy_filter_avoids_uuids_and_git_hashes_and_exclusions_expire_on_edit() {
        let benign = "request_id=550e8400-e29b-41d4-a716-446655440000 commit=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let (clean, findings) = SanitizedText::from_untrusted(benign);
        assert!(findings.is_empty(), "false positives: {findings:?}");
        assert_eq!(clean.as_str(), benign);

        // One-time exclusion applies only to the exact revision and range, never stores raw secret.
        let text = "key=sk-1234567890abcdefghijklmnop";
        let (_, f1) = SanitizedText::redact(text, 1, &[]);
        assert_eq!(f1.len(), 1);
        let ex = vec![RevisionExclusion {
            revision: 1,
            start: f1[0].start,
            end: f1[0].end,
        }];
        let (allowed, f_same) = SanitizedText::redact(text, 1, &ex);
        assert!(f_same.is_empty());
        assert_eq!(allowed.as_str(), text);
        // Editing bumps revision -> exclusion automatically expires!
        let (blocked_again, f_next) = SanitizedText::redact(text, 2, &ex);
        assert_eq!(f_next.len(), 1);
        assert!(!blocked_again.as_str().contains("sk-1234567890"));
    }

    #[test]
    fn normal_input_scan_meets_latency_budget() {
        let msg = "Please inspect src/main.rs and explain how the router authenticates clients without leaking tokens.";
        let t0 = std::time::Instant::now();
        for _ in 0..100 {
            let _ = SanitizedText::from_untrusted(msg);
        }
        let per_call_us = t0.elapsed().as_micros() / 100;
        assert!(per_call_us < 5_000, "scan took {per_call_us} us (> 5 ms target)");
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn keys_are_found_next_to_cyrillic_punctuation_and_paths() {
        // Two spaces put "nine bytes before the key" in the middle of a Cyrillic letter.
        for text in [
            "ааааа  sk-1234567890abcdefghijklmnop",
            "Вот ключ: sk-1234567890abcdefghijklmnop.",
            "см. AKIAIOSFODNN7EXAMPLE.",
            "path/ghp_1234567890abcdefghijklmnopqrstuvwxyz",
        ] {
            let (clean, findings) = SanitizedText::from_untrusted(text);
            assert!(!findings.is_empty(), "{text}");
            for leaked in ["1234567890abcdef", "IOSFODNN7"] {
                assert!(!clean.as_str().contains(leaked), "{text} -> {}", clean.as_str());
            }
        }
        let (clean, _) = SanitizedText::from_untrusted("Ключ sk-1234567890abcdefghijklmnop.");
        assert!(clean.as_str().ends_with('.'));
    }

    #[test]
    fn nothing_after_a_key_stays_in_the_clear() {
        for text in [
            "sk-aaaaaaaaaaaaaaaaaaaaaaaa/sk-bbbbbbbbbbbbbbbbbbbbbbbb",
            "AKIAIOSFODNN7EXAMPLE/bbbbbbbbbbbbbbbbbbbbbbbb",
            "AKIAIOSFODNN7EXAMPLE=bbbbbbbbbbbbbbbbbbbbbbbb",
            "sk-aaaaaaaaaaaaaaaaaaaaaaaa.bbbbbbbbbbbbbbbbbbbbbbbb",
        ] {
            let (clean, _) = SanitizedText::from_untrusted(text);
            assert!(!clean.as_str().contains("bbbbbbbb"), "{text} -> {}", clean.as_str());
        }
    }
}
