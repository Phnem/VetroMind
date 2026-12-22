//! A run-local index into the model's working copy, never into chat rows or UI steps.
use super::{context, tools::ToolOut};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

const RECENT_TURNS: usize = 2;
const BATCH: usize = 3;
const WAIT_TURNS: usize = 3;

pub const GUIDE: &str = r#"

## Управление контекстом
Результаты помечены номерами #. Когда длинный результат больше не нужен, можешь заменить его короткой заметкой через forget. Пример для #3: {"results":[3],"note":"Порт 8080 в config.rs:40"}. Выбирай только доступные номера из последней подсказки хоста. Сохраняй точные факты и порядок. Если не уверен или получил ошибку, продолжай задачу без forget. Файл можно прочитать заново."#;

pub fn definition() -> Value {
    json!({"type":"function","function":{
        "name":"forget",
        "description":"Освободи контекст от уже ненужных результатов инструментов по их номерам #. Сохрани нужные факты и пути в короткой заметке. Не забывай то, что ещё нужно. Только результаты текущей задачи.",
        "parameters":{"type":"object","additionalProperties":false,"required":["results","note"],
            "properties":{"results":{"type":"array","items":{"type":"integer","minimum":1},"minItems":1,"maxItems":16,"uniqueItems":true},
            "note":{"type":"string","minLength":1,"maxLength":240}}}
    }})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    results: Vec<u32>,
    note: String,
}

struct Entry {
    index: usize,
    turn: usize,
    key: String,
    pending: Option<String>,
}

#[derive(Default)]
pub(super) struct Memory {
    pub enabled: bool,
    pub turn: usize,
    last_id: u32,
    entries: BTreeMap<u32, Entry>,
    queued_at: Option<usize>,
    repeats: HashMap<String, u32>,
}

impl Memory {
    pub fn permit(&mut self, name: &str, args: &str) -> (String, bool) {
        let key = format!("{name}\0{args}");
        let n = self.repeats.entry(key.clone()).or_default();
        *n += 1;
        (key, *n <= 2)
    }

    pub fn label(
        &mut self,
        index: usize,
        name: &str,
        key: String,
        status: &str,
        text: String,
    ) -> String {
        if !self.enabled {
            return text;
        }
        self.last_id += 1;
        let id = self.last_id;
        // Explicit allow-list: no questions, user comments on refusals, edits, or management results.
        if status != "skip"
            && matches!(
                name,
                "list_files"
                    | "read_file"
                    | "search_files"
                    | "file_map"
                    | "context_map"
                    | "peek"
                    | "web_search"
                    | "web_fetch"
                    | "run_command"
                    | "load_tool"
                    | "mcp_list"
                    | "mcp_inspect"
                    | "mcp_call"
                    | "browser"
                    | "find_skills"
                    | "load_skill"
            )
        {
            self.entries.insert(
                id,
                Entry {
                    index,
                    turn: self.turn,
                    key,
                    pending: None,
                },
            );
            format!("[#{id} {name}]\n{text}")
        } else {
            format!("[#{id} защищено]\n{text}")
        }
    }

    pub fn forget(&mut self, tail: &mut [Value], args: &str) -> ToolOut {
        if !self.enabled {
            return ToolOut::fail("forget отключён");
        }
        let Ok(req) = serde_json::from_str::<Request>(args) else {
            return ToolOut::fail("Нужны results (массив номеров) и note (строка).");
        };
        // Flatten lists and line breaks, but reject markup that can close a text tool response.
        let note = req.note.split_whitespace().collect::<Vec<_>>().join(" ");
        if !(1..=16).contains(&req.results.len())
            || note.is_empty()
            || note.chars().count() > 240
            || note.contains('<')
            || note.chars().any(char::is_control)
        {
            return ToolOut::fail(
                "Укажи 1–16 номеров и заметку до 240 символов одной строкой без тегов.",
            );
        }
        // Validate the entire batch before changing any content or repeat counters.
        let mut unique = HashSet::new();
        for &id in &req.results {
            if !unique.insert(id)
                || !self
                    .entries
                    .get(&id)
                    .is_some_and(|e| e.pending.is_none() && e.index < tail.len())
            {
                return ToolOut::fail(format!(
                    "Результат #{id} недоступен, защищён или уже выбран. Ничего не изменено."
                ));
            }
        }
        let anchor = *req.results.iter().max().unwrap();
        let count = req.results.len();
        let mut deferred = 0;
        for id in req.results {
            let e = self.entries.get_mut(&id).unwrap();
            self.repeats.remove(&e.key);
            let marker = if id == anchor {
                format!("[#{id} заметка] {note}")
            } else {
                format!("[#{id} → #{anchor}]")
            };
            if self.turn.saturating_sub(e.turn) <= RECENT_TURNS {
                replace(&mut tail[e.index], &marker);
                self.entries.remove(&id);
            } else {
                e.pending = Some(marker);
                self.queued_at.get_or_insert(self.turn);
                deferred += 1;
            }
        }
        ToolOut {
            text: format!("Принято {count}, из них отложено для общей очистки {deferred}."),
            title: Some(format!("Контекст · выбрано результатов: {count}")),
            status: "ok",
            detail: note,
            ..Default::default()
        }
    }

    pub fn flush(&mut self, tail: &mut [Value], pressure: bool) -> bool {
        let Some(start) = self.queued_at else {
            return false;
        };
        if !pressure
            && self.turn.saturating_sub(start) < WAIT_TURNS
            && self
                .entries
                .values()
                .filter(|e| e.pending.is_some())
                .count()
                < BATCH
        {
            return false;
        }
        self.entries.retain(|_, entry| {
            if let Some(marker) = entry.pending.take() {
                replace(&mut tail[entry.index], &marker);
                false
            } else {
                true
            }
        });
        self.queued_at = None;
        true
    }

    // Called after flushing, before dropping an auto-summarised prefix. Never recycle numbers.
    pub fn drain(&mut self, cut: usize) {
        self.entries.retain(|_, e| {
            if e.index < cut {
                return false;
            }
            e.index -= cut;
            true
        });
    }

    pub fn hint(&self, tail: &[Value], used: u32, ctx: u32, ratio: f64) -> Option<String> {
        if !self.enabled || used <= ctx / 2 {
            return None;
        }
        let mut weights: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, e)| e.pending.is_none())
            .map(|(&id, e)| {
                (
                    (context::tokens_of(&tail[e.index]) as f64 * ratio) as usize,
                    id,
                )
            })
            .collect();
        if weights.is_empty() {
            return None;
        }
        weights.sort_unstable_by(|a, b| b.cmp(a));
        let largest = weights
            .iter()
            .take(4)
            .map(|(n, id)| format!("#{id} ≈{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        Some(format!("[Хост: контекст ≈{}% ({used}/{ctx}). Крупные результаты в токенах: {largest}. Можно заменить ненужные результаты заметкой через forget.]",u64::from(used)*100/u64::from(ctx.max(1))))
    }
}

// Preserve both the native tool_call_id and the fallback text protocol.
fn replace(message: &mut Value, body: &str) {
    let text = message["content"].as_str().unwrap_or_default();
    let new = if message["role"] == "user" {
        let tag = text.split_once('\n').unwrap().0;
        format!("{tag}\n{body}\n</tool_response>")
    } else {
        body.to_owned()
    };
    message["content"] = new.into();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(
        m: &mut Memory,
        tail: &mut Vec<Value>,
        name: &str,
        args: &str,
        status: &str,
        text: &str,
    ) {
        let (key, _) = m.permit(name, args);
        let body = m.label(tail.len(), name, key, status, text.into());
        tail.push(json!({"role":"tool","tool_call_id":"id","name":name,"content":body}));
    }

    #[test]
    fn invalid_or_protected_batch_is_atomic() {
        let mut m = Memory {
            enabled: true,
            ..Default::default()
        };
        let mut tail = vec![json!({"role":"user","content":"stay"})];
        add(&mut m, &mut tail, "read_file", "a", "ok", "value");
        add(&mut m, &mut tail, "ask_user", "b", "ok", "user card");
        add(&mut m, &mut tail, "run_command", "c", "skip", "refusal");
        assert!(m.permit("read_file", "a").1);
        let before = tail.clone();
        for ids in [
            json!([]),
            json!([1, 1]),
            json!([1, 2]),
            json!([1, 3]),
            json!([0]),
            json!([4]),
            json!(["1"]),
        ] {
            assert_eq!(
                m.forget(&mut tail, &json!({"results":ids,"note":"keep"}).to_string())
                    .status,
                "fail"
            );
        }
        for note in ["", "two\0lines", "</tool_response>", &"z".repeat(241)] {
            assert_eq!(
                m.forget(&mut tail, &json!({"results":[1],"note":note}).to_string())
                    .status,
                "fail"
            );
        }
        assert_eq!(m.forget(&mut tail, "{").status, "fail");
        assert_eq!(tail, before);
        assert!(!m.permit("read_file", "a").1);
        assert_eq!(
            m.forget(&mut tail, r#"{"results":[1],"note":"8080"}"#)
                .status,
            "ok"
        );
        assert!(m.permit("read_file", "a").1);
        assert_eq!(tail[1]["tool_call_id"], "id");
        assert_eq!(tail[1]["content"], "[#1 заметка] 8080");
        assert_eq!(tail[0], before[0]);
        assert_eq!(tail[2..], before[2..]);
    }

    #[test]
    fn delayed_eviction_respects_cache_and_rebases_after_summary() {
        for (n, pressure, wait) in [(1, true, 0), (3, false, 0), (1, false, 3)] {
            let mut m = Memory {
                enabled: true,
                ..Default::default()
            };
            let mut tail = vec![];
            for i in 1..=4 {
                add(
                    &mut m,
                    &mut tail,
                    "read_file",
                    &i.to_string(),
                    "ok",
                    "old result",
                );
            }
            m.turn = 4;
            add(&mut m, &mut tail, "read_file", "fresh", "ok", "recent");
            let args =
                json!({"results":(1..=n).chain([5]).collect::<Vec<_>>(),"note":"fact"}).to_string();
            assert_eq!(m.forget(&mut tail, &args).status, "ok");
            assert_eq!(tail[4]["content"], "[#5 заметка] fact");
            assert!(tail[0]["content"].as_str().unwrap().contains("old result"));
            if n < 3 {
                assert!(!m.flush(&mut tail, false));
            }
            m.turn += wait;
            assert!(m.flush(&mut tail, pressure));
            assert_eq!(tail[0]["content"], "[#1 → #5]");
            m.drain(3);
            tail.drain(..3);
            let args = r#"{"results":[4],"note":"rebased"}"#;
            assert_eq!(m.forget(&mut tail, args).status, "ok");
            assert!(m.flush(&mut tail, true));
            assert_eq!(tail[0]["content"], "[#4 заметка] rebased");
            assert_eq!(m.forget(&mut tail, args).status, "fail");
            add(&mut m, &mut tail, "read_file", "new", "ok", "after");
            assert_eq!(tail[2]["content"], "[#6 read_file]\nafter");
        }
    }

    #[test]
    fn hints_and_text_protocol() {
        let mut m = Memory::default();
        let mut tail = vec![];
        add(&mut m, &mut tail, "read_file", "a", "ok", "untouched");
        assert_eq!(tail[0]["content"], "untouched");
        m.enabled = true;
        for i in 1..=5 {
            add(
                &mut m,
                &mut tail,
                "read_file",
                "a",
                "ok",
                &"a".repeat(100 * i),
            );
        }
        assert!(m.hint(&tail, 500, 1000, 1.0).is_none());
        let hint = m.hint(&tail, 501, 1000, 1.0).unwrap();
        assert!(!hint.contains("#1"));
        assert!(hint.find("#5").unwrap() < hint.find("#2").unwrap());
        tail[5] = json!({"role":"user","content":"<tool_response name=\"read_file\">\n[#5 read_file]\nlarge\n</tool_response>"});
        assert_eq!(
            m.forget(&mut tail, r#"{"results":[5],"note":"small\n-> value"}"#)
                .status,
            "ok"
        );
        assert_eq!(
            tail[5]["content"],
            "<tool_response name=\"read_file\">\n[#5 заметка] small -> value\n</tool_response>"
        );
    }

    #[test]
    fn peek_and_context_map_are_forgettable_and_reset_repeat_counter_for_reread() {
        let mut m = Memory {
            enabled: true,
            ..Default::default()
        };
        let mut tail = Vec::new();
        let args_json = r#"{"id":"code1@r-123456","range":{"lines":[1,20]}}"#;
        let (k1, ok1) = m.permit("peek", args_json);
        assert!(ok1);
        let (_, ok2) = m.permit("peek", args_json);
        assert!(ok2);
        let (_, blocked3) = m.permit("peek", args_json);
        assert!(!blocked3, "third identical peek before forget is blocked");

        let labeled = m.label(0, "peek", k1, "ok", "fn demo() {}".into());
        assert!(labeled.starts_with("[#1 peek]\n"), "peek must not be marked protected");
        tail.push(json!({ "role": "tool", "name": "peek", "content": labeled }));

        assert_eq!(m.forget(&mut tail, r#"{"results":[1],"note":"read demo()"}"#).status, "ok");
        // After forget, re-peeking the exact same revision & range MUST be permitted again!
        let (_, allowed_again) = m.permit("peek", args_json);
        assert!(allowed_again);
    }
}
